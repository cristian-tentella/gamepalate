use std::{collections::BTreeSet, sync::Arc};

use crate::{
    catalog::Catalog,
    config::{Config, SignalsConfig},
    corrections::{Ban, Corrections},
    effective_hours::played_hours,
    families::Families,
    game::{Game, GameTag, Price},
    ids::{AppId, TagId},
    playtime::{PlaytimeBand, Playtimes, playtime_band},
    search::{NEW_DAYS, NEW_MIN_REVIEWS},
    signals::Signals,
    timestamp::{Timestamp, utc_year},
    votes::{VoteKind, Votes, standing},
};

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct FilterOptions {
    pub min_reviews: Option<u32>,
    pub max_reviews: Option<u32>,
    pub min_positive_percent: Option<u8>,
    pub without_voted: bool,
    pub without_early_access: Option<bool>,
    pub release_from_year: Option<i32>,
    pub release_to_year: Option<i32>,
    // Only the games out in the last days, from the menu of Released
    pub released_within_days: Option<u32>,
    // The bands of typical playtime to keep, in order and each once; none is no limit
    #[cfg_attr(
        feature = "serde",
        serde(
            skip_serializing_if = "Vec::is_empty",
            serialize_with = "bands::write",
            deserialize_with = "bands::read"
        )
    )]
    pub playtime: Vec<PlaytimeBand>,
    pub min_price_cents: Option<u32>,
    pub max_price_cents: Option<u32>,
    pub only_discounted: bool,
    pub min_discount_percent: Option<u8>,
    pub tags: Vec<String>,
    pub without_tags: Vec<String>,
}

#[cfg(feature = "serde")]
mod bands {
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de::IgnoredAny};

    use super::{PlaytimeBand, normalized};

    pub fn write<S: Serializer>(bands: &[PlaytimeBand], serializer: S) -> Result<S::Ok, S::Error> {
        let keys: Vec<&str> = bands.iter().map(|band| band.key()).collect();
        keys.serialize(serializer)
    }

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Bands(Vec<lenient::Key>),
        Other(IgnoredAny),
    }

    // A band this build doesn't know is left out, and the others stay. What is not a list is no
    // band, and not an error: one would lose the whole file.
    pub fn read<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<PlaytimeBand>, D::Error> {
        let keys = match Saved::deserialize(deserializer)? {
            Saved::Bands(keys) => keys,
            Saved::Other(_) => Vec::new(),
        };
        let bands = keys
            .iter()
            .filter_map(|key| key.0.as_deref().and_then(PlaytimeBand::from_key));
        Ok(normalized(bands))
    }

    mod lenient {
        use serde::{Deserialize, Deserializer};

        pub struct Key(pub Option<String>);

        impl<'de> Deserialize<'de> for Key {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Key, D::Error> {
                Ok(Key(String::deserialize(deserializer).ok()))
            }
        }
    }
}

/// The bands in order and each once.
pub fn normalized(bands: impl IntoIterator<Item = PlaytimeBand>) -> Vec<PlaytimeBand> {
    let mut bands: Vec<PlaytimeBand> = bands.into_iter().collect();
    bands.sort_unstable();
    bands.dedup();
    bands
}

/// The two lists of Refine: the games you own and haven't really played, and the ones you would
/// buy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RefineMode {
    #[default]
    Play,
    Buy,
}

const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    Owned,
    WishedOrFollowed,
    FamilyGames,
    Hidden,
    NotForMe,
    BannedTags,
    MinReviews(u32),
    MaxReviews(u32),
    MinPositivePercent(u8),
    Voted,
    EarlyAccess,
    ReleaseYears {
        from: Option<i32>,
        to: Option<i32>,
    },
    ReleasedWithin(u32),
    /// The games whose typical playtime is in one of the bands; a game that isn't in the table
    /// doesn't pass.
    Playtime {
        bands: Vec<PlaytimeBand>,
        table: Arc<Playtimes>,
    },
    MinPrice(u32),
    MaxPrice(u32),
    OnlyDiscounted,
    MinDiscount(u8),
    RequiredTags(Vec<TagId>),
    ExcludedTags(Vec<TagId>),
}

impl Filter {
    pub fn name(&self) -> &'static str {
        match self {
            Filter::Owned => "owned games",
            Filter::WishedOrFollowed => "wishlist and followed games",
            Filter::FamilyGames => "family games",
            Filter::Hidden => "hidden games",
            Filter::NotForMe => "not for me games",
            Filter::BannedTags => "banned tags",
            Filter::MinReviews(_) => "min reviews",
            Filter::MaxReviews(_) => "max reviews",
            Filter::MinPositivePercent(_) => "min positive percent",
            Filter::Voted => "voted games",
            Filter::EarlyAccess => "early access",
            Filter::ReleaseYears { .. } => "release years",
            Filter::ReleasedWithin(_) => "release date",
            Filter::Playtime { .. } => "playtime",
            Filter::MinPrice(_) => "min price",
            Filter::MaxPrice(_) => "max price",
            Filter::OnlyDiscounted => "only discounted",
            Filter::MinDiscount(_) => "min discount",
            Filter::RequiredTags(_) => "required tags",
            Filter::ExcludedTags(_) => "excluded tags",
        }
    }

    pub fn is_blamable(&self) -> bool {
        !matches!(
            self,
            Filter::Owned | Filter::WishedOrFollowed | Filter::FamilyGames
        )
    }

    pub fn passes(
        &self,
        game: &Game,
        price: Price,
        context: &FilterContext,
        now: Timestamp,
    ) -> bool {
        match self {
            Filter::Owned => !context.owned.contains(&game.id),
            Filter::WishedOrFollowed => !context.wished_or_followed.contains(&game.id),
            Filter::FamilyGames => !context.family_games.contains(&game.id),
            Filter::Hidden => !context.hidden(game.id),
            Filter::NotForMe => !context.not_for_me(game.id),
            Filter::BannedTags => !context.banned(game),
            Filter::MinReviews(min) => game.reviews.total >= *min,
            Filter::MaxReviews(max) => game.reviews.total <= *max,
            Filter::MinPositivePercent(min) => {
                game.reviews.total > 0
                    && u64::from(game.reviews.positive) * 100
                        >= u64::from(*min) * u64::from(game.reviews.total)
            }
            Filter::Voted => standing(context.votes, game.id, now).is_none(),
            Filter::EarlyAccess => !game.is_early_access,
            Filter::ReleaseYears { from, to } => game.release_date.is_some_and(|date| {
                let year = utc_year(date);
                from.is_none_or(|from| year >= from) && to.is_none_or(|to| year <= to)
            }),
            Filter::ReleasedWithin(days) => game
                .release_date
                .is_some_and(|date| now.ms_since(date) <= i64::from(*days) * DAY_MS),
            Filter::Playtime { bands, table } => table
                .get(game.id)
                .is_some_and(|minutes| bands.contains(&playtime_band(minutes.median))),
            Filter::MinPrice(min) => price.final_cents() >= *min,
            Filter::MaxPrice(max) => price.final_cents() <= *max,
            Filter::OnlyDiscounted => discount_percent(price) > 0,
            Filter::MinDiscount(min) => {
                let percent = discount_percent(price);
                percent > 0 && percent >= *min
            }
            Filter::RequiredTags(tag_ids) => tag_ids.iter().all(|&id| has_tag(game, id)),
            Filter::ExcludedTags(tag_ids) => !tag_ids.iter().any(|&id| has_tag(game, id)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct FilterContext<'a> {
    pub owned: BTreeSet<AppId>,
    pub wished_or_followed: BTreeSet<AppId>,
    pub family_games: BTreeSet<AppId>,
    pub votes: &'a Votes,
    pub corrections: &'a Corrections,
}

impl<'a> FilterContext<'a> {
    pub fn new(
        signals: &Signals,
        families: &Families,
        votes: &'a Votes,
        corrections: &'a Corrections,
    ) -> FilterContext<'a> {
        let owned = owned_games(signals, corrections);
        let wished_or_followed = signals
            .wishlist
            .iter()
            .chain(&signals.followed)
            .copied()
            .collect();
        let family_games = families
            .families
            .iter()
            .flat_map(|family| family.games.iter().copied())
            .collect();

        FilterContext {
            owned,
            wished_or_followed,
            family_games,
            votes,
            corrections,
        }
    }

    fn vote_kind(&self, id: AppId) -> Option<VoteKind> {
        self.votes.get(&id).map(|vote| vote.kind)
    }

    fn hidden(&self, id: AppId) -> bool {
        self.corrections.hidden_games.contains(&id)
    }

    fn not_for_me(&self, id: AppId) -> bool {
        self.vote_kind(id).is_some_and(VoteKind::is_no)
    }

    fn banned(&self, game: &Game) -> bool {
        self.corrections
            .banned_tags
            .iter()
            .any(|(&tag_id, &ban)| hits_ban(game, tag_id, ban))
    }

    // Hidden, Not for me and banned tags keep a game out of every list. A game out of the
    // Catalog has no tags to ban.
    fn refused(&self, id: AppId, catalog: &Catalog) -> bool {
        self.hidden(id)
            || self.not_for_me(id)
            || catalog.game(id).is_some_and(|game| self.banned(game))
    }
}

/// The games in the library, borrowed, played recently or played elsewhere.
pub fn owned_games(signals: &Signals, corrections: &Corrections) -> BTreeSet<AppId> {
    signals
        .played()
        .chain(signals.recent.iter().map(|game| game.id))
        .chain(corrections.played_elsewhere.iter().copied())
        .collect()
}

/// The games of a mode of Refine, out of the Catalog too.
pub fn refine_games(
    mode: RefineMode,
    wishlist: bool,
    signals: &Signals,
    catalog: &Catalog,
    context: &FilterContext,
    signals_config: &SignalsConfig,
) -> BTreeSet<AppId> {
    match mode {
        RefineMode::Play => play_games(signals, catalog, context, signals_config),
        RefineMode::Buy => buy_games(wishlist, signals, catalog, context),
    }
}

/// The games of the library with fewer hours played for real than `min_hours`: the hours a
/// Would try, a followed game or the wishlist give the taste don't count. Borrowed games and
/// the games of the Families stay out.
pub fn play_games(
    signals: &Signals,
    catalog: &Catalog,
    context: &FilterContext,
    signals_config: &SignalsConfig,
) -> BTreeSet<AppId> {
    let hours = played_hours(
        signals,
        &context.corrections.played_elsewhere,
        signals_config,
    );
    signals
        .library
        .iter()
        .map(|game| game.id)
        .filter(|id| {
            hours
                .get(id)
                .is_some_and(|&hours| hours < signals_config.min_hours)
        })
        .filter(|id| !context.family_games.contains(id) && !context.refused(*id, catalog))
        .collect()
}

/// The Would try games, and the wishlist if `wishlist`, that you don't own. A game still to
/// come out can't be bought yet.
pub fn buy_games(
    wishlist: bool,
    signals: &Signals,
    catalog: &Catalog,
    context: &FilterContext,
) -> BTreeSet<AppId> {
    let would_try = context
        .votes
        .iter()
        .filter(|(_, vote)| vote.kind.is_yes())
        .map(|(&id, _)| id);
    let wished = signals.wishlist.iter().copied().filter(|_| wishlist);
    would_try
        .chain(wished)
        .filter(|id| !context.owned.contains(id) && !context.refused(*id, catalog))
        .filter(|&id| catalog.upcoming_game(id).is_none())
        .collect()
}

#[derive(Debug, Clone)]
pub struct Blame {
    pub filter: &'static str,
    pub discarded: usize,
}

#[derive(Debug, Clone)]
pub struct FilterOutcome {
    pub candidates: BTreeSet<AppId>,
    pub blame: Option<Blame>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagNameError {
    NotFound(String),
    Ambiguous(String),
}

fn has_tag(game: &Game, tag_id: TagId) -> bool {
    game.tags.iter().any(|tag| tag.id == tag_id)
}

fn discount_percent(price: Price) -> u8 {
    price.discount.map_or(0, |discount| discount.percent)
}

pub fn hits_ban(game: &Game, tag_id: TagId, ban: Ban) -> bool {
    tags_hit_ban(&game.tags, tag_id, ban)
}

/// [`hits_ban`] on the tags alone, for a game still to come out.
pub fn tags_hit_ban(tags: &[GameTag], tag_id: TagId, ban: Ban) -> bool {
    let Some(banned) = tags.iter().find(|tag| tag.id == tag_id) else {
        return false;
    };

    match ban {
        Ban::Everywhere => true,
        Ban::TopTags(limit) => {
            let heavier = tags.iter().filter(|tag| tag.weight > banned.weight).count();
            heavier < limit as usize
        }
    }
}

fn normalize_tag_name(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn find_tag(name: &str, catalog: &Catalog) -> Result<TagId, TagNameError> {
    let wanted = normalize_tag_name(name);
    let mut matches = catalog
        .tags
        .iter()
        .filter(|(_, tag)| {
            normalize_tag_name(&tag.english) == wanted || normalize_tag_name(&tag.italian) == wanted
        })
        .map(|(&id, _)| id);

    match (matches.next(), matches.next()) {
        (Some(id), None) => Ok(id),
        (None, _) => Err(TagNameError::NotFound(name.to_string())),
        (Some(_), Some(_)) => Err(TagNameError::Ambiguous(name.to_string())),
    }
}

pub(crate) fn find_tags(names: &[String], catalog: &Catalog) -> Result<Vec<TagId>, TagNameError> {
    names.iter().map(|name| find_tag(name, catalog)).collect()
}

pub fn active_filters(
    options: &FilterOptions,
    config: &Config,
    catalog: &Catalog,
) -> Result<Vec<Filter>, TagNameError> {
    let mut filters = vec![
        Filter::Owned,
        Filter::WishedOrFollowed,
        Filter::FamilyGames,
        Filter::Hidden,
        Filter::NotForMe,
        Filter::BannedTags,
        Filter::MinReviews(options.min_reviews.unwrap_or(config.relevance.min_reviews)),
    ];

    if let Some(max) = options.max_reviews {
        filters.push(Filter::MaxReviews(max));
    }
    let min_positive_percent = options
        .min_positive_percent
        .unwrap_or(config.results.min_positive_percent);
    if min_positive_percent != 0 {
        filters.push(Filter::MinPositivePercent(min_positive_percent));
    }
    if options.without_voted {
        filters.push(Filter::Voted);
    }
    if options
        .without_early_access
        .unwrap_or(!config.results.early_access)
    {
        filters.push(Filter::EarlyAccess);
    }
    filters.extend(release_filters(options, catalog));
    filters.extend(price_filters(options));
    filters.extend(tag_filters(options, catalog)?);

    Ok(filters)
}

/// Whether the options ask for bands of playtime and the table to tell them is there.
fn playtime_is_active(options: &FilterOptions, catalog: &Catalog) -> bool {
    !options.playtime.is_empty() && !catalog.playtimes().is_empty()
}

fn release_filters(options: &FilterOptions, catalog: &Catalog) -> Vec<Filter> {
    let mut filters = Vec::new();
    if options.release_from_year.is_some() || options.release_to_year.is_some() {
        filters.push(Filter::ReleaseYears {
            from: options.release_from_year,
            to: options.release_to_year,
        });
    }
    if let Some(days) = options.released_within_days {
        filters.push(Filter::ReleasedWithin(days));
    }
    if playtime_is_active(options, catalog) {
        filters.push(Filter::Playtime {
            bands: normalized(options.playtime.iter().copied()),
            table: catalog.shared_playtimes(),
        });
    }
    filters
}

fn price_and_tag_filters(
    options: &FilterOptions,
    catalog: &Catalog,
) -> Result<Vec<Filter>, TagNameError> {
    let mut filters = price_filters(options);
    filters.extend(tag_filters(options, catalog)?);
    Ok(filters)
}

fn price_filters(options: &FilterOptions) -> Vec<Filter> {
    let mut filters = Vec::new();
    if let Some(min) = options.min_price_cents {
        filters.push(Filter::MinPrice(min));
    }
    if let Some(max) = options.max_price_cents {
        filters.push(Filter::MaxPrice(max));
    }
    match options.min_discount_percent {
        Some(min) => filters.push(Filter::MinDiscount(min)),
        None if options.only_discounted => filters.push(Filter::OnlyDiscounted),
        None => {}
    }
    filters
}

fn tag_filters(options: &FilterOptions, catalog: &Catalog) -> Result<Vec<Filter>, TagNameError> {
    let mut filters = Vec::new();
    if !options.tags.is_empty() {
        filters.push(Filter::RequiredTags(find_tags(&options.tags, catalog)?));
    }
    if !options.without_tags.is_empty() {
        filters.push(Filter::ExcludedTags(find_tags(
            &options.without_tags,
            catalog,
        )?));
    }
    Ok(filters)
}

/// Only the filters the options ask for: no defaults from the config, and none of the
/// filters on owned, hidden or voted games. An empty option is no limit.
pub fn chosen_filters(
    options: &FilterOptions,
    catalog: &Catalog,
) -> Result<Vec<Filter>, TagNameError> {
    let mut filters = Vec::new();
    if let Some(min) = options.min_reviews {
        filters.push(Filter::MinReviews(min));
    }
    if let Some(max) = options.max_reviews {
        filters.push(Filter::MaxReviews(max));
    }
    if let Some(min) = options.min_positive_percent.filter(|&min| min != 0) {
        filters.push(Filter::MinPositivePercent(min));
    }
    if options.without_early_access == Some(true) {
        filters.push(Filter::EarlyAccess);
    }
    filters.extend(release_filters(options, catalog));
    filters.extend(price_and_tag_filters(options, catalog)?);

    Ok(filters)
}

/// The first filter that leaves the game out, in the order of the filters.
pub fn first_failed<'f>(
    game: &Game,
    filters: &'f [Filter],
    context: &FilterContext,
    now: Timestamp,
) -> Option<&'f Filter> {
    let price = game.price.as_of(now);
    filters
        .iter()
        .find(|filter| !filter.passes(game, price, context, now))
}

pub fn apply_filters(
    catalog: &Catalog,
    filters: &[Filter],
    context: &FilterContext,
    now: Timestamp,
) -> FilterOutcome {
    let mut candidates = BTreeSet::new();
    // (filter index, discarded games), in the order of each filter's first discard
    let mut discards: Vec<(usize, usize)> = Vec::new();

    for game in catalog.games() {
        let price = game.price.as_of(now);
        match filters
            .iter()
            .position(|filter| !filter.passes(game, price, context, now))
        {
            None => {
                candidates.insert(game.id);
            }
            Some(index) if filters[index].is_blamable() => {
                match discards.iter_mut().find(|(seen, _)| *seen == index) {
                    Some((_, count)) => *count += 1,
                    None => discards.push((index, 1)),
                }
            }
            Some(_) => {}
        }
    }

    let mut blamed: Option<(usize, usize)> = None;
    for &(index, count) in &discards {
        if blamed.is_none_or(|(_, best)| count > best) {
            blamed = Some((index, count));
        }
    }

    FilterOutcome {
        candidates,
        blame: blamed.map(|(index, discarded)| Blame {
            filter: filters[index].name(),
            discarded,
        }),
    }
}

/// A way to widen the filters by one step, and the games it brings back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LooseningKind {
    MinReviews(u32),
    MinPositivePercent(u8),
    /// No release years and no window.
    AnyReleaseDate,
    /// The last `NEW_DAYS` days with at least `NEW_MIN_REVIEWS` reviews, no years and no
    /// bands of playtime.
    NewReleases,
    /// No bands of playtime.
    AnyPlaytime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loosening {
    pub kind: LooseningKind,
    pub games: usize,
}

/// The steps that widen the filters, each alone with the others as they are, with the games
/// each brings back over the `candidates` of now: half the minimum reviews, five points less
/// of positive reviews, no release years and no window. The ones that bring nothing are left
/// out; the biggest comes first, and a tie keeps this order. New releases goes in front of
/// them all when there is no window yet: its games are all the ones that pass with its
/// options, not the difference. A tag error can't happen here if the options already made
/// their filters.
pub fn loosenings(
    options: &FilterOptions,
    config: &Config,
    catalog: &Catalog,
    context: &FilterContext,
    candidates: usize,
    now: Timestamp,
) -> Result<Vec<Loosening>, TagNameError> {
    let min_reviews = options.min_reviews.unwrap_or(config.relevance.min_reviews);
    let min_positive = options
        .min_positive_percent
        .unwrap_or(config.results.min_positive_percent);
    let windowed = options.released_within_days.is_some();
    let mut kinds = Vec::new();
    if !windowed {
        kinds.push(LooseningKind::NewReleases);
    }
    if min_reviews >= 2 {
        kinds.push(LooseningKind::MinReviews(min_reviews / 2));
    }
    if min_positive >= 5 {
        kinds.push(LooseningKind::MinPositivePercent(min_positive - 5));
    }
    if options.release_from_year.is_some() || options.release_to_year.is_some() || windowed {
        kinds.push(LooseningKind::AnyReleaseDate);
    }
    if playtime_is_active(options, catalog) {
        kinds.push(LooseningKind::AnyPlaytime);
    }

    let mut found = Vec::new();
    for kind in kinds {
        let mut wider = options.clone();
        match kind {
            LooseningKind::MinReviews(min) => wider.min_reviews = Some(min),
            LooseningKind::MinPositivePercent(min) => wider.min_positive_percent = Some(min),
            LooseningKind::AnyReleaseDate => {
                wider.release_from_year = None;
                wider.release_to_year = None;
                wider.released_within_days = None;
            }
            LooseningKind::AnyPlaytime => wider.playtime.clear(),
            LooseningKind::NewReleases => {
                wider.playtime.clear();
                wider.release_from_year = None;
                wider.release_to_year = None;
                wider.released_within_days = Some(NEW_DAYS);
                wider.min_reviews = Some(NEW_MIN_REVIEWS);
            }
        }
        let filters = active_filters(&wider, config, catalog)?;
        let passing = apply_filters(catalog, &filters, context, now)
            .candidates
            .len();
        let games = if kind == LooseningKind::NewReleases {
            passing
        } else {
            passing.saturating_sub(candidates)
        };
        if games > 0 {
            found.push(Loosening { kind, games });
        }
    }
    found.sort_by_key(|loosening| {
        (
            loosening.kind != LooseningKind::NewReleases,
            std::cmp::Reverse(loosening.games),
        )
    });
    Ok(found)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::signals::{LibraryGame, RecentGame};

    #[test]
    fn owned_games_include_borrowed_and_recent_ones() {
        let game = |id| LibraryGame {
            id: AppId(id),
            total_hours: 3.0,
            last_played: None,
        };
        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![game(1)],
            borrowed: vec![game(2)],
            recent: vec![RecentGame {
                id: AppId(3),
                total_hours: 1.0,
                recent_hours: 1.0,
            }],
            wishlist: vec![AppId(4)],
            followed: vec![],
        };
        let votes = Votes::new();
        let corrections = Corrections::default();

        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);

        assert_eq!(
            context.owned,
            BTreeSet::from([AppId(1), AppId(2), AppId(3)])
        );
    }

    #[test]
    fn a_game_played_elsewhere_is_owned() {
        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![],
            borrowed: vec![],
            recent: vec![],
            wishlist: vec![],
            followed: vec![],
        };
        let votes = Votes::new();
        let corrections = Corrections {
            played_elsewhere: BTreeSet::from([AppId(5)]),
            ..Corrections::default()
        };

        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);

        assert_eq!(context.owned, BTreeSet::from([AppId(5)]));
    }

    fn catalog_with_tags() -> Catalog {
        use crate::{
            catalog::{Freshness, TagName},
            currency::Currency,
            region::Region,
        };
        use std::collections::BTreeMap;

        let tag = |name: &str| TagName {
            english: name.to_string(),
            italian: name.to_string(),
        };
        Catalog::new(
            Vec::new(),
            BTreeMap::from([(TagId(1), tag("Roguelike")), (TagId(2), tag("Horror"))]),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        )
    }

    #[test]
    fn no_chosen_option_is_no_filter() {
        let filters = chosen_filters(&FilterOptions::default(), &catalog_with_tags()).unwrap();

        assert_eq!(filters, Vec::new());
    }

    #[test]
    fn each_chosen_option_makes_its_filter() {
        let options = FilterOptions {
            min_reviews: Some(100),
            max_reviews: Some(5000),
            min_positive_percent: Some(85),
            without_voted: true,
            without_early_access: Some(true),
            release_from_year: Some(2020),
            release_to_year: Some(2024),
            released_within_days: None,
            playtime: vec![],
            min_price_cents: Some(500),
            max_price_cents: Some(2000),
            only_discounted: true,
            min_discount_percent: Some(30),
            tags: vec!["roguelike".to_string()],
            without_tags: vec!["Horror".to_string()],
        };

        let filters = chosen_filters(&options, &catalog_with_tags()).unwrap();

        assert_eq!(
            filters,
            vec![
                Filter::MinReviews(100),
                Filter::MaxReviews(5000),
                Filter::MinPositivePercent(85),
                Filter::EarlyAccess,
                Filter::ReleaseYears {
                    from: Some(2020),
                    to: Some(2024)
                },
                Filter::MinPrice(500),
                Filter::MaxPrice(2000),
                Filter::MinDiscount(30),
                Filter::RequiredTags(vec![TagId(1)]),
                Filter::ExcludedTags(vec![TagId(2)]),
            ]
        );
    }

    #[test]
    fn only_discounted_alone_and_early_access_left_in_or_unset() {
        let only_discounted = FilterOptions {
            only_discounted: true,
            ..FilterOptions::default()
        };
        let catalog = catalog_with_tags();

        assert_eq!(
            chosen_filters(&only_discounted, &catalog).unwrap(),
            vec![Filter::OnlyDiscounted]
        );
        for early_access in [None, Some(false)] {
            let options = FilterOptions {
                without_early_access: early_access,
                ..FilterOptions::default()
            };
            assert_eq!(chosen_filters(&options, &catalog).unwrap(), Vec::new());
        }
    }

    #[test]
    fn a_zero_positive_percent_is_no_filter() {
        let options = FilterOptions {
            min_positive_percent: Some(0),
            ..FilterOptions::default()
        };

        assert_eq!(
            chosen_filters(&options, &catalog_with_tags()).unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn an_unknown_chosen_tag_is_an_error() {
        let options = FilterOptions {
            tags: vec!["Nope".to_string()],
            ..FilterOptions::default()
        };

        assert_eq!(
            chosen_filters(&options, &catalog_with_tags()),
            Err(TagNameError::NotFound("Nope".to_string()))
        );
    }

    #[test]
    fn the_active_filters_keep_their_order() {
        let options = FilterOptions {
            max_reviews: Some(5000),
            without_voted: true,
            min_price_cents: Some(500),
            max_price_cents: Some(2000),
            min_discount_percent: Some(30),
            tags: vec!["Roguelike".to_string()],
            without_tags: vec!["Horror".to_string()],
            ..FilterOptions::default()
        };
        let config = Config::default();

        let filters = active_filters(&options, &config, &catalog_with_tags()).unwrap();

        assert_eq!(
            filters,
            vec![
                Filter::Owned,
                Filter::WishedOrFollowed,
                Filter::FamilyGames,
                Filter::Hidden,
                Filter::NotForMe,
                Filter::BannedTags,
                Filter::MinReviews(config.relevance.min_reviews),
                Filter::MaxReviews(5000),
                Filter::MinPositivePercent(config.results.min_positive_percent),
                Filter::Voted,
                Filter::MinPrice(500),
                Filter::MaxPrice(2000),
                Filter::MinDiscount(30),
                Filter::RequiredTags(vec![TagId(1)]),
                Filter::ExcludedTags(vec![TagId(2)]),
            ]
        );
    }

    fn library_game(id: u32, hours: f64) -> crate::signals::LibraryGame {
        crate::signals::LibraryGame {
            id: AppId(id),
            total_hours: hours,
            last_played: None,
        }
    }

    #[test]
    fn wishlist_and_followed_games_are_known() {
        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![],
            borrowed: vec![],
            recent: vec![],
            wishlist: vec![AppId(1)],
            followed: vec![AppId(2)],
        };
        let votes = Votes::new();
        let corrections = Corrections::default();

        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);

        assert_eq!(
            context.wished_or_followed,
            BTreeSet::from([AppId(1), AppId(2)])
        );
    }

    #[test]
    fn the_first_failed_filter_is_the_first_in_order() {
        let game = Game {
            id: AppId(7),
            name: "game 7".to_string(),
            price: Price {
                original_cents: 999,
                discount: None,
            },
            reviews: crate::game::Reviews {
                total: 40,
                positive: 20,
            },
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        };
        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![],
            borrowed: vec![],
            recent: vec![],
            wishlist: vec![],
            followed: vec![],
        };
        let votes = Votes::new();
        let corrections = Corrections::default();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let filters = [
            Filter::Hidden,
            Filter::MinReviews(50),
            Filter::MinPositivePercent(70),
        ];

        assert_eq!(
            first_failed(&game, &filters, &context, Timestamp(0)),
            Some(&Filter::MinReviews(50))
        );
        assert_eq!(
            first_failed(&game, &filters[..1], &context, Timestamp(0)),
            None
        );
    }

    fn tagged_catalog(banned: u32) -> Catalog {
        use crate::{
            catalog::Freshness,
            currency::Currency,
            game::{GameTag, Reviews},
            region::Region,
        };

        let game = |id: u32, tag: u32| Game {
            id: AppId(id),
            name: format!("game {id}"),
            price: Price {
                original_cents: 999,
                discount: None,
            },
            reviews: Reviews {
                total: 100,
                positive: 90,
            },
            is_early_access: false,
            tags: vec![GameTag {
                id: TagId(tag),
                weight: 1.0,
            }],
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        };
        Catalog::new(
            (1..=20)
                .map(|id| game(id, if id == banned { 2 } else { 1 }))
                .collect(),
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        )
    }

    fn banning_tag_2() -> BTreeMap<TagId, Ban> {
        BTreeMap::from([(TagId(2), Ban::Everywhere)])
    }

    #[test]
    fn play_is_the_library_under_the_minimum_hours_played_for_real() {
        use crate::{families::Family, votes::Vote};

        let signals = Signals {
            read_at: Timestamp(0),
            // 1: 0.5 h with a Would try; 2: 3 h; 3: 0 h but played elsewhere; 4: borrowed;
            // 5: in a Family; 6: hidden; 7: Not for me; 8: banned tag; 9: 1 h, followed and
            // in the wishlist; 30: 0 h, out of the Catalog
            library: vec![
                library_game(1, 0.5),
                library_game(2, 3.0),
                library_game(3, 0.0),
                library_game(5, 0.0),
                library_game(6, 0.0),
                library_game(7, 0.0),
                library_game(8, 0.0),
                library_game(9, 1.0),
                library_game(30, 0.0),
            ],
            borrowed: vec![library_game(4, 0.0)],
            recent: vec![],
            wishlist: vec![AppId(9)],
            followed: vec![AppId(9)],
        };
        let votes = Votes::from([
            (AppId(1), Vote::new(VoteKind::WouldTry, "2026-11-01")),
            (AppId(7), Vote::new(VoteKind::NotForMe, "2026-11-01")),
        ]);
        let corrections = Corrections {
            played_elsewhere: BTreeSet::from([AppId(3)]),
            hidden_games: BTreeSet::from([AppId(6)]),
            banned_tags: banning_tag_2(),
            ..Corrections::default()
        };
        let families = Families {
            families: vec![Family {
                name: "Racing".to_string(),
                games: vec![AppId(5)],
                automatic: None,
            }],
            held_out: vec![],
        };
        let config = SignalsConfig::default();
        let context = FilterContext::new(&signals, &families, &votes, &corrections);

        assert_eq!(
            refine_games(
                RefineMode::Play,
                true,
                &signals,
                &tagged_catalog(8),
                &context,
                &config
            ),
            BTreeSet::from([AppId(1), AppId(9), AppId(30)])
        );
    }

    #[test]
    fn buy_is_would_try_and_wishlist_you_dont_own() {
        use crate::votes::Vote;

        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![library_game(1, 0.0)],
            borrowed: vec![library_game(2, 0.0)],
            recent: vec![],
            // 1: owned; 5: also a Would try; 6: Not for me; 7: hidden; 8: banned tag
            wishlist: vec![AppId(1), AppId(5), AppId(6), AppId(7), AppId(8), AppId(10)],
            followed: vec![AppId(11)],
        };
        let would_try = || Vote::new(VoteKind::WouldTry, "2026-11-01");
        let votes = Votes::from([
            (AppId(1), would_try()),
            (AppId(2), would_try()),
            (AppId(3), would_try()),
            (AppId(4), would_try()),
            (AppId(5), would_try()),
            (AppId(6), Vote::new(VoteKind::NotForMe, "2026-11-01")),
            (AppId(12), Vote::new(VoteKind::Later, "2026-11-01")),
            (AppId(31), would_try()),
        ]);
        let corrections = Corrections {
            played_elsewhere: BTreeSet::from([AppId(3)]),
            hidden_games: BTreeSet::from([AppId(7)]),
            banned_tags: banning_tag_2(),
            ..Corrections::default()
        };
        let config = SignalsConfig::default();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let catalog = tagged_catalog(8);
        let buy = |wishlist| {
            refine_games(
                RefineMode::Buy,
                wishlist,
                &signals,
                &catalog,
                &context,
                &config,
            )
        };

        assert_eq!(
            buy(true),
            BTreeSet::from([AppId(4), AppId(5), AppId(10), AppId(31)])
        );
        assert_eq!(buy(false), BTreeSet::from([AppId(4), AppId(5), AppId(31)]));
    }

    #[test]
    fn an_upcoming_would_try_is_not_in_buy() {
        use crate::{
            game::{ReleasePrecision, UpcomingGame},
            votes::Vote,
        };

        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![],
            borrowed: vec![],
            recent: vec![],
            wishlist: vec![AppId(40)],
            followed: vec![],
        };
        let would_try = || Vote::new(VoteKind::WouldTry, "2026-11-01");
        let votes = Votes::from([(AppId(40), would_try()), (AppId(31), would_try())]);
        let corrections = Corrections::default();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let catalog = tagged_catalog(8).with_upcoming(vec![UpcomingGame {
            id: AppId(40),
            name: "upcoming".to_string(),
            price: None,
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
            release_precision: ReleasePrecision::None,
        }]);

        assert_eq!(
            buy_games(true, &signals, &catalog, &context),
            BTreeSet::from([AppId(31)])
        );
    }

    // 2024-06-15T12:00:00Z
    const NOW: Timestamp = Timestamp(1_718_452_800_000);

    fn dated_catalog(games: &[(u32, u32, u32, Option<Timestamp>)]) -> Catalog {
        use crate::{catalog::Freshness, currency::Currency, game::Reviews, region::Region};

        Catalog::new(
            games
                .iter()
                .map(|&(id, total, positive, release_date)| Game {
                    id: AppId(id),
                    name: format!("game {id}"),
                    price: Price {
                        original_cents: 999,
                        discount: None,
                    },
                    reviews: Reviews { total, positive },
                    is_early_access: false,
                    tags: Vec::new(),
                    developers: Vec::new(),
                    franchises: Vec::new(),
                    release_date,
                })
                .collect(),
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        )
    }

    fn passing(filter: &Filter, release_date: Option<Timestamp>) -> bool {
        let catalog = dated_catalog(&[(1, 100, 90, release_date)]);
        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![],
            borrowed: vec![],
            recent: vec![],
            wishlist: vec![],
            followed: vec![],
        };
        let votes = Votes::new();
        let corrections = Corrections::default();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let game = &catalog.games()[0];
        filter.passes(game, game.price.as_of(NOW), &context, NOW)
    }

    fn year_start(year: i64) -> Timestamp {
        // days from 1970 to the 1st of January, with the leap days in between
        let leap_days = (year - 1) / 4 - (year - 1) / 100 + (year - 1) / 400 - 477;
        Timestamp(((year - 1970) * 365 + leap_days) * DAY_MS)
    }

    #[test]
    fn release_years_include_both_ends() {
        let years = |from, to| Filter::ReleaseYears { from, to };
        let in_2024 = Some(year_start(2024));

        assert!(passing(&years(Some(2024), Some(2024)), in_2024));
        assert!(passing(&years(Some(2023), Some(2025)), in_2024));
        assert!(!passing(&years(Some(2025), None), in_2024));
        assert!(!passing(&years(None, Some(2023)), in_2024));
        assert!(passing(&years(Some(2024), None), in_2024));
        assert!(passing(&years(None, Some(2024)), in_2024));
        assert!(!passing(
            &years(Some(2024), None),
            Some(Timestamp(year_start(2024).0 - 1))
        ));
    }

    #[test]
    fn a_game_without_a_date_fails_both_release_filters() {
        assert!(!passing(
            &Filter::ReleaseYears {
                from: Some(1970),
                to: None
            },
            None
        ));
        assert!(!passing(&Filter::ReleasedWithin(90), None));
    }

    #[test]
    fn the_new_window_ends_at_the_ninetieth_day() {
        let at = |days: i64, extra: i64| Some(Timestamp(NOW.0 - days * DAY_MS - extra));

        assert!(passing(&Filter::ReleasedWithin(90), at(90, 0)));
        assert!(!passing(&Filter::ReleasedWithin(90), at(90, 1)));
        assert!(passing(&Filter::ReleasedWithin(90), at(0, 0)));
        assert!(passing(&Filter::ReleasedWithin(90), at(-1, 0)));
    }

    #[test]
    fn the_release_filters_are_blamable_and_come_after_early_access() {
        let options = FilterOptions {
            without_early_access: Some(true),
            release_from_year: Some(2020),
            released_within_days: Some(90),
            min_price_cents: Some(500),
            ..FilterOptions::default()
        };

        let filters = active_filters(&options, &Config::default(), &catalog_with_tags()).unwrap();

        let position = |wanted: &Filter| filters.iter().position(|f| f == wanted).unwrap();
        let years = Filter::ReleaseYears {
            from: Some(2020),
            to: None,
        };
        assert!(position(&Filter::EarlyAccess) < position(&years));
        assert!(position(&years) < position(&Filter::ReleasedWithin(90)));
        assert!(position(&Filter::ReleasedWithin(90)) < position(&Filter::MinPrice(500)));
        assert!(years.is_blamable());
        assert!(Filter::ReleasedWithin(90).is_blamable());
        assert_eq!(years.name(), "release years");
        assert_eq!(Filter::ReleasedWithin(90).name(), "release date");
    }

    #[test]
    fn no_years_is_no_filter_and_votes_take_the_years_only() {
        let none = active_filters(
            &FilterOptions::default(),
            &Config::default(),
            &catalog_with_tags(),
        )
        .unwrap();
        assert!(
            !none
                .iter()
                .any(|f| matches!(f, Filter::ReleaseYears { .. }))
        );

        let options = FilterOptions {
            release_to_year: Some(2019),
            ..FilterOptions::default()
        };
        assert_eq!(
            chosen_filters(&options, &catalog_with_tags()).unwrap(),
            vec![Filter::ReleaseYears {
                from: None,
                to: Some(2019)
            }]
        );
    }

    fn nothing_known() -> (Signals, Votes, Corrections) {
        let signals = Signals {
            read_at: Timestamp(0),
            library: vec![],
            borrowed: vec![],
            recent: vec![],
            wishlist: vec![],
            followed: vec![],
        };
        (signals, Votes::new(), Corrections::default())
    }

    #[test]
    fn each_loosening_is_counted_with_the_other_filters_as_they_are() {
        let old = Some(year_start(2018));
        let recent = Some(year_start(2024));
        // 1 passes; 2 fails the reviews (150 < 200, half is 100); 3 fails the share (82%, 85
        // asked); 4 fails the years; 5 fails the reviews and the years; 6 fails the reviews, the
        // share and the years
        let catalog = dated_catalog(&[
            (1, 300, 270, recent),
            (2, 150, 135, recent),
            (3, 300, 246, recent),
            (4, 300, 270, old),
            (5, 150, 135, old),
            (6, 150, 120, old),
        ]);
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let options = FilterOptions {
            min_reviews: Some(200),
            min_positive_percent: Some(85),
            release_from_year: Some(2024),
            ..FilterOptions::default()
        };
        let config = Config::default();
        let filters = active_filters(&options, &config, &catalog).unwrap();
        let candidates = apply_filters(&catalog, &filters, &context, NOW)
            .candidates
            .len();
        assert_eq!(candidates, 1);

        let found = loosenings(&options, &config, &catalog, &context, candidates, NOW).unwrap();

        assert_eq!(
            found,
            vec![
                Loosening {
                    kind: LooseningKind::MinReviews(100),
                    games: 1
                },
                Loosening {
                    kind: LooseningKind::MinPositivePercent(80),
                    games: 1
                },
                Loosening {
                    kind: LooseningKind::AnyReleaseDate,
                    games: 1
                },
            ]
        );
    }

    #[test]
    fn the_biggest_loosening_comes_first_and_the_empty_ones_are_left_out() {
        let recent = Some(year_start(2024));
        let old = Some(year_start(2018));
        let catalog = dated_catalog(&[
            (1, 300, 270, recent),
            (2, 300, 270, old),
            (3, 300, 270, old),
            (4, 150, 135, recent),
        ]);
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let options = FilterOptions {
            min_reviews: Some(200),
            min_positive_percent: Some(0),
            release_from_year: Some(2024),
            ..FilterOptions::default()
        };
        let config = Config::default();

        let found = loosenings(&options, &config, &catalog, &context, 1, NOW).unwrap();

        // the share is 0, so there is nothing to widen there
        assert_eq!(
            found,
            vec![
                Loosening {
                    kind: LooseningKind::AnyReleaseDate,
                    games: 2
                },
                Loosening {
                    kind: LooseningKind::MinReviews(100),
                    games: 1
                },
            ]
        );
    }

    #[test]
    fn the_thresholds_in_use_come_from_the_config_when_the_options_have_none() {
        let catalog = dated_catalog(&[(1, 30, 30, None)]);
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let mut config = Config::default();
        config.relevance.min_reviews = 40;
        config.results.min_positive_percent = 100;

        let found = loosenings(
            &FilterOptions::default(),
            &config,
            &catalog,
            &context,
            0,
            NOW,
        )
        .unwrap();

        assert_eq!(
            found,
            vec![Loosening {
                kind: LooseningKind::MinReviews(20),
                games: 1
            }]
        );

        config.relevance.min_reviews = 1;
        config.results.min_positive_percent = 4;
        assert_eq!(
            loosenings(
                &FilterOptions::default(),
                &config,
                &catalog,
                &context,
                1,
                NOW
            )
            .unwrap(),
            vec![]
        );
    }

    fn days_ago(days: i64) -> Option<Timestamp> {
        Some(Timestamp(NOW.0 - days * DAY_MS))
    }

    #[test]
    fn new_releases_counts_every_game_of_its_options_and_goes_first() {
        // 4 passes the filters; 1 and 2 are out in the last 90 days and have 100 reviews;
        // 3 is too old; 5 has too few reviews; 6 and 7 are old and have 200 reviews
        let catalog = dated_catalog(&[
            (1, 300, 270, days_ago(10)),
            (2, 150, 135, days_ago(20)),
            (3, 150, 135, days_ago(200)),
            (4, 500, 450, days_ago(2000)),
            (5, 50, 45, days_ago(5)),
            (6, 250, 230, days_ago(300)),
            (7, 300, 270, days_ago(400)),
        ]);
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let options = FilterOptions {
            min_reviews: Some(400),
            min_positive_percent: Some(85),
            ..FilterOptions::default()
        };
        let config = Config::default();

        let found = loosenings(&options, &config, &catalog, &context, 1, NOW).unwrap();

        assert_eq!(
            found,
            vec![
                Loosening {
                    kind: LooseningKind::NewReleases,
                    games: 2
                },
                Loosening {
                    kind: LooseningKind::MinReviews(200),
                    games: 3
                },
            ]
        );
    }

    #[test]
    fn a_window_takes_new_releases_away_and_any_release_date_removes_it_with_the_years() {
        let catalog = dated_catalog(&[
            (1, 300, 270, days_ago(10)),
            (2, 300, 270, days_ago(60)),
            (3, 300, 270, days_ago(200)),
            (4, 40, 36, days_ago(10)),
            (5, 80, 72, days_ago(10)),
        ]);
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let options = FilterOptions {
            min_reviews: Some(100),
            min_positive_percent: Some(85),
            release_from_year: Some(2024),
            released_within_days: Some(30),
            ..FilterOptions::default()
        };
        let config = Config::default();

        let found = loosenings(&options, &config, &catalog, &context, 1, NOW).unwrap();

        assert_eq!(
            found,
            vec![
                Loosening {
                    kind: LooseningKind::AnyReleaseDate,
                    games: 2
                },
                Loosening {
                    kind: LooseningKind::MinReviews(50),
                    games: 1
                },
            ]
        );
    }

    #[test]
    fn a_window_alone_offers_any_release_date_and_no_new_releases_without_games() {
        let catalog = dated_catalog(&[(1, 300, 270, days_ago(60)), (2, 300, 270, days_ago(500))]);
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let config = Config::default();
        let plain = FilterOptions {
            min_reviews: Some(0),
            min_positive_percent: Some(0),
            ..FilterOptions::default()
        };
        let windowed = FilterOptions {
            released_within_days: Some(7),
            ..plain.clone()
        };

        // New releases has the game of 60 days ago
        let found = loosenings(&plain, &config, &catalog, &context, 2, NOW).unwrap();
        assert_eq!(
            found,
            vec![Loosening {
                kind: LooseningKind::NewReleases,
                games: 1
            }]
        );
        let found = loosenings(&windowed, &config, &catalog, &context, 0, NOW).unwrap();
        assert_eq!(
            found,
            vec![Loosening {
                kind: LooseningKind::AnyReleaseDate,
                games: 2
            }]
        );
        // with no game out in the last 90 days there is no such way
        let old = dated_catalog(&[(1, 300, 270, days_ago(500))]);
        assert_eq!(
            loosenings(&plain, &config, &old, &context, 1, NOW).unwrap(),
            vec![]
        );
    }

    fn with_hours(catalog: Catalog, medians: &[(u32, u32)]) -> Catalog {
        use crate::playtime::TypicalMinutes;

        let ids = medians.iter().map(|&(id, _)| AppId(id)).collect();
        let minutes = medians
            .iter()
            .map(|&(_, median)| TypicalMinutes {
                low: 1,
                median,
                high: median,
            })
            .collect();
        catalog.with_playtimes(Arc::new(Playtimes::new(1, ids, minutes).unwrap()))
    }

    fn banded(bands: &[PlaytimeBand]) -> FilterOptions {
        FilterOptions {
            playtime: bands.to_vec(),
            ..FilterOptions::default()
        }
    }

    fn candidates(catalog: &Catalog, filters: &[Filter]) -> Vec<u32> {
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        apply_filters(catalog, filters, &context, NOW)
            .candidates
            .iter()
            .map(|id| id.0)
            .collect()
    }

    fn hours_catalog() -> Catalog {
        // 1 is 2 h, 2 is 7 h, 3 is 15 h, 4 is 60 h, 5 has no hours
        with_hours(
            dated_catalog(&[
                (1, 100, 90, None),
                (2, 100, 90, None),
                (3, 100, 90, None),
                (4, 100, 90, None),
                (5, 100, 90, None),
            ]),
            &[(1, 120), (2, 420), (3, 900), (4, 3600)],
        )
    }

    #[test]
    fn the_games_in_a_band_pass_and_none_is_no_limit() {
        let catalog = hours_catalog();
        let bands = [PlaytimeBand::From5To10, PlaytimeBand::Over50];

        let filters = chosen_filters(&banded(&bands), &catalog).unwrap();
        assert_eq!(candidates(&catalog, &filters), vec![2, 4]);

        let filters = chosen_filters(&banded(&[]), &catalog).unwrap();
        assert_eq!(filters, Vec::new());
        assert_eq!(candidates(&catalog, &filters), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn a_game_without_hours_never_passes_not_even_with_every_band() {
        let catalog = hours_catalog();

        let filters = chosen_filters(&banded(&PlaytimeBand::ALL), &catalog).unwrap();

        assert_eq!(candidates(&catalog, &filters), vec![1, 2, 3, 4]);
        assert_eq!(filters[0].name(), "playtime");
        assert!(filters[0].is_blamable());
    }

    #[test]
    fn without_the_table_there_is_no_playtime_filter() {
        let bare = dated_catalog(&[(1, 100, 90, None)]);
        let options = banded(&[PlaytimeBand::Under5]);

        assert_eq!(chosen_filters(&options, &bare).unwrap(), Vec::new());
        let active = active_filters(&options, &Config::default(), &bare).unwrap();
        assert!(!active.iter().any(|f| matches!(f, Filter::Playtime { .. })));
        assert_eq!(
            active,
            active_filters(&FilterOptions::default(), &Config::default(), &bare).unwrap()
        );
    }

    #[test]
    fn with_no_band_the_table_changes_nothing() {
        let plain = hours_catalog();
        let bare = dated_catalog(&[
            (1, 100, 90, None),
            (2, 100, 90, None),
            (3, 100, 90, None),
            (4, 100, 90, None),
            (5, 100, 90, None),
        ]);
        let config = Config::default();
        let options = FilterOptions::default();

        let with = active_filters(&options, &config, &plain).unwrap();
        let without = active_filters(&options, &config, &bare).unwrap();

        assert_eq!(with, without);
        assert_eq!(candidates(&plain, &with), candidates(&bare, &without));
    }

    #[test]
    fn bands_are_made_in_order_and_once() {
        let catalog = hours_catalog();
        let options = banded(&[
            PlaytimeBand::Over50,
            PlaytimeBand::Under5,
            PlaytimeBand::Over50,
        ]);

        let filters = chosen_filters(&options, &catalog).unwrap();

        let Filter::Playtime { bands, .. } = &filters[0] else {
            panic!("no playtime filter");
        };
        assert_eq!(bands, &[PlaytimeBand::Under5, PlaytimeBand::Over50]);
    }

    #[test]
    fn the_window_filters_in_the_chosen_filters_too() {
        let options = FilterOptions {
            released_within_days: Some(30),
            ..FilterOptions::default()
        };

        assert_eq!(
            chosen_filters(&options, &catalog_with_tags()).unwrap(),
            vec![Filter::ReleasedWithin(30)]
        );
    }

    #[test]
    fn any_playtime_is_offered_only_with_the_filter_on_and_counts_what_it_brings_back() {
        let catalog = hours_catalog();
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let config = Config::default();
        let plain = FilterOptions {
            min_reviews: Some(0),
            min_positive_percent: Some(0),
            released_within_days: Some(7),
            ..FilterOptions::default()
        };
        let options = FilterOptions {
            released_within_days: None,
            playtime: vec![PlaytimeBand::Under5],
            ..plain.clone()
        };

        let found = loosenings(&options, &config, &catalog, &context, 1, NOW).unwrap();
        assert!(found.contains(&Loosening {
            kind: LooseningKind::AnyPlaytime,
            games: 4
        }));

        let found = loosenings(&plain, &config, &catalog, &context, 5, NOW).unwrap();
        assert!(
            !found
                .iter()
                .any(|step| step.kind == LooseningKind::AnyPlaytime)
        );
        let bare = dated_catalog(&[(1, 100, 90, None)]);
        let found = loosenings(&options, &config, &bare, &context, 1, NOW).unwrap();
        assert!(
            !found
                .iter()
                .any(|step| step.kind == LooseningKind::AnyPlaytime)
        );
    }

    #[test]
    fn new_releases_drops_the_bands_before_it_counts() {
        // 1 and 2 are recent and have no hours; 3 is recent with 60 h
        let catalog = with_hours(
            dated_catalog(&[
                (1, 300, 270, days_ago(10)),
                (2, 300, 270, days_ago(20)),
                (3, 300, 270, days_ago(30)),
            ]),
            &[(3, 3600)],
        );
        let (signals, votes, corrections) = nothing_known();
        let context = FilterContext::new(&signals, &Families::default(), &votes, &corrections);
        let options = FilterOptions {
            min_reviews: Some(0),
            min_positive_percent: Some(0),
            playtime: vec![PlaytimeBand::Under5],
            ..FilterOptions::default()
        };

        let found = loosenings(&options, &Config::default(), &catalog, &context, 0, NOW).unwrap();

        assert_eq!(
            found[0],
            Loosening {
                kind: LooseningKind::NewReleases,
                games: 3
            }
        );
    }
}
