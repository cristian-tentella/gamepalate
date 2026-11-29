use std::collections::BTreeSet;

use crate::{
    catalog::Catalog,
    config::{Config, SignalsConfig},
    corrections::{Ban, Corrections},
    effective_hours::{effective_hours, played_hours},
    families::Families,
    game::{Game, Price},
    ids::{AppId, TagId},
    signals::Signals,
    timestamp::Timestamp,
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
    pub min_price_cents: Option<u32>,
    pub max_price_cents: Option<u32>,
    pub only_discounted: bool,
    pub min_discount_percent: Option<u8>,
    pub tags: Vec<String>,
    pub without_tags: Vec<String>,
}

/// Where the candidates of a search come from: the games you don't know, or the ones you own
/// and haven't played yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscoverMode {
    #[default]
    New,
    Backlog,
}

/// The two lists of Refine: the games you own and haven't really played, and the ones you would
/// buy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RefineMode {
    #[default]
    Play,
    Buy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filter {
    Owned,
    Backlog,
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
            Filter::Backlog => "games outside the backlog",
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
            Filter::Owned | Filter::Backlog | Filter::WishedOrFollowed | Filter::FamilyGames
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
            Filter::Backlog => context.backlog.contains(&game.id),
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
    /// The games of the library played under `min_hours` effective hours.
    pub backlog: BTreeSet<AppId>,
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
        signals_config: &SignalsConfig,
    ) -> FilterContext<'a> {
        let owned = owned_games(signals, corrections);
        let backlog = backlog_games(signals, votes, corrections, signals_config);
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
            backlog,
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

/// The games of the library with fewer effective hours than `min_hours`, so no Signal. Borrowed
/// games are someone else's and stay out.
pub fn backlog_games(
    signals: &Signals,
    votes: &Votes,
    corrections: &Corrections,
    signals_config: &SignalsConfig,
) -> BTreeSet<AppId> {
    let hours = effective_hours(
        signals,
        votes,
        &corrections.played_elsewhere,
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

/// The Would try games, and the wishlist if `wishlist`, that you don't own.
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
    let Some(banned) = game.tags.iter().find(|tag| tag.id == tag_id) else {
        return false;
    };

    match ban {
        Ban::Everywhere => true,
        Ban::TopTags(limit) => {
            let heavier = game
                .tags
                .iter()
                .filter(|tag| tag.weight > banned.weight)
                .count();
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

fn find_tags(names: &[String], catalog: &Catalog) -> Result<Vec<TagId>, TagNameError> {
    names.iter().map(|name| find_tag(name, catalog)).collect()
}

pub fn active_filters(
    options: &FilterOptions,
    config: &Config,
    catalog: &Catalog,
    mode: DiscoverMode,
) -> Result<Vec<Filter>, TagNameError> {
    let backlog = mode == DiscoverMode::Backlog;
    // In the backlog the game is already bought: nothing about price or reviews counts
    let mut filters = if backlog {
        vec![
            Filter::Backlog,
            Filter::FamilyGames,
            Filter::Hidden,
            Filter::NotForMe,
            Filter::BannedTags,
        ]
    } else {
        vec![
            Filter::Owned,
            Filter::WishedOrFollowed,
            Filter::FamilyGames,
            Filter::Hidden,
            Filter::NotForMe,
            Filter::BannedTags,
            Filter::MinReviews(options.min_reviews.unwrap_or(config.relevance.min_reviews)),
        ]
    };

    if let Some(max) = options.max_reviews.filter(|_| !backlog) {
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
    if !backlog {
        filters.extend(price_filters(options));
    }
    filters.extend(tag_filters(options, catalog)?);

    Ok(filters)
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

        let context = FilterContext::new(
            &signals,
            &Families::default(),
            &votes,
            &corrections,
            &SignalsConfig::default(),
        );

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

        let context = FilterContext::new(
            &signals,
            &Families::default(),
            &votes,
            &corrections,
            &SignalsConfig::default(),
        );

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

        let filters =
            active_filters(&options, &config, &catalog_with_tags(), DiscoverMode::New).unwrap();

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

    #[test]
    fn the_backlog_keeps_the_filters_about_what_you_want_to_play() {
        let options = FilterOptions {
            min_reviews: Some(500),
            max_reviews: Some(5000),
            min_positive_percent: Some(80),
            without_voted: true,
            without_early_access: Some(true),
            min_price_cents: Some(500),
            max_price_cents: Some(2000),
            only_discounted: true,
            min_discount_percent: Some(30),
            tags: vec!["Roguelike".to_string()],
            without_tags: vec!["Horror".to_string()],
        };

        let filters = active_filters(
            &options,
            &Config::default(),
            &catalog_with_tags(),
            DiscoverMode::Backlog,
        )
        .unwrap();

        assert_eq!(
            filters,
            vec![
                Filter::Backlog,
                Filter::FamilyGames,
                Filter::Hidden,
                Filter::NotForMe,
                Filter::BannedTags,
                Filter::MinPositivePercent(80),
                Filter::Voted,
                Filter::EarlyAccess,
                Filter::RequiredTags(vec![TagId(1)]),
                Filter::ExcludedTags(vec![TagId(2)]),
            ]
        );
    }

    #[test]
    fn the_backlog_ignores_the_minimum_reviews_of_the_config() {
        let filters = active_filters(
            &FilterOptions::default(),
            &Config::default(),
            &catalog_with_tags(),
            DiscoverMode::Backlog,
        )
        .unwrap();

        assert!(
            !filters
                .iter()
                .any(|filter| matches!(filter, Filter::MinReviews(_)))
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
    fn the_backlog_is_the_library_under_the_minimum_effective_hours() {
        use crate::votes::Vote;

        let signals = Signals {
            read_at: Timestamp(0),
            // 1: untouched; 2: 5 h; 3: 0 h but played elsewhere; 4: 1 h with a Would try;
            // 5: 1 h but followed; 6: borrowed; 7: 1.5 h
            library: vec![
                library_game(1, 0.0),
                library_game(2, 5.0),
                library_game(3, 0.0),
                library_game(4, 1.0),
                library_game(5, 1.0),
                library_game(7, 1.5),
            ],
            borrowed: vec![library_game(6, 0.5)],
            recent: vec![],
            wishlist: vec![],
            followed: vec![AppId(5)],
        };
        let votes = Votes::from([(AppId(4), Vote::new(VoteKind::WouldTry, "2026-11-01"))]);
        let corrections = Corrections {
            played_elsewhere: BTreeSet::from([AppId(3)]),
            ..Corrections::default()
        };

        let context = FilterContext::new(
            &signals,
            &Families::default(),
            &votes,
            &corrections,
            &SignalsConfig::default(),
        );

        assert_eq!(context.backlog, BTreeSet::from([AppId(1), AppId(7)]));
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

        let context = FilterContext::new(
            &signals,
            &Families::default(),
            &votes,
            &corrections,
            &SignalsConfig::default(),
        );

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
        let context = FilterContext::new(
            &signals,
            &Families::default(),
            &votes,
            &corrections,
            &SignalsConfig::default(),
        );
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
        let context = FilterContext::new(&signals, &families, &votes, &corrections, &config);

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
        let context = FilterContext::new(
            &signals,
            &Families::default(),
            &votes,
            &corrections,
            &config,
        );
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
}
