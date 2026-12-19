use std::{collections::BTreeMap, sync::Arc};

use crate::{
    audience::Audience,
    currency::Currency,
    game::{Game, UpcomingGame},
    ids::{AppId, TagId},
    playtime::Playtimes,
    region::Region,
    timestamp::Timestamp,
};

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Catalog {
    games: Vec<Game>,
    upcoming: Vec<UpcomingGame>,
    #[cfg_attr(feature = "serde", serde(skip))]
    audience: Arc<Audience>,
    #[cfg_attr(feature = "serde", serde(skip))]
    playtimes: Arc<Playtimes>,
    pub tags: BTreeMap<TagId, TagName>,
    pub idf: BTreeMap<TagId, f64>,
    pub freshness: Freshness,
    pub currency: Currency,
}

impl Catalog {
    pub fn new(
        mut games: Vec<Game>,
        tags: BTreeMap<TagId, TagName>,
        idf: BTreeMap<TagId, f64>,
        freshness: Freshness,
        currency: Currency,
    ) -> Catalog {
        games.sort_unstable_by_key(|game| game.id);
        Catalog {
            games,
            upcoming: Vec::new(),
            audience: Arc::default(),
            playtimes: Arc::default(),
            tags,
            idf,
            freshness,
            currency,
        }
    }

    pub fn games(&self) -> &[Game] {
        &self.games
    }

    pub fn game(&self, id: AppId) -> Option<&Game> {
        self.games
            .binary_search_by_key(&id, |game| game.id)
            .ok()
            .map(|i| &self.games[i])
    }

    /// The same catalog with these games still to come out, which the IDF
    /// does not count.
    pub fn with_upcoming(mut self, mut upcoming: Vec<UpcomingGame>) -> Catalog {
        upcoming.sort_unstable_by_key(|game| game.id);
        self.upcoming = upcoming;
        self
    }

    /// The same catalog with the audience of its games, which is never saved
    /// with it.
    pub fn with_audience(mut self, audience: Arc<Audience>) -> Catalog {
        self.audience = audience;
        self
    }

    pub fn audience(&self) -> &Audience {
        &self.audience
    }

    pub fn shared_audience(&self) -> Arc<Audience> {
        Arc::clone(&self.audience)
    }

    /// The same catalog with the typical playtime of its games, which is never saved with it.
    pub fn with_playtimes(mut self, playtimes: Arc<Playtimes>) -> Catalog {
        self.playtimes = playtimes;
        self
    }

    pub fn playtimes(&self) -> &Playtimes {
        &self.playtimes
    }

    pub fn shared_playtimes(&self) -> Arc<Playtimes> {
        Arc::clone(&self.playtimes)
    }

    pub fn upcoming(&self) -> &[UpcomingGame] {
        &self.upcoming
    }

    pub fn upcoming_game(&self, id: AppId) -> Option<&UpcomingGame> {
        self.upcoming
            .binary_search_by_key(&id, |game| game.id)
            .ok()
            .map(|i| &self.upcoming[i])
    }
}

pub fn compute_idf(games: &[Game]) -> BTreeMap<TagId, f64> {
    idf_from(&tag_frequencies(games))
}

/// How many games a catalog has, and in how many of them each tag weighs
/// more than zero: what the IDF is made of.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagFrequencies {
    pub games: u32,
    pub tags: BTreeMap<TagId, u32>,
}

impl TagFrequencies {
    /// The IDF of these frequencies, with the tags of `games` that they
    /// miss counted in no game.
    pub fn idf_for(&self, games: &[Game]) -> BTreeMap<TagId, f64> {
        let mut frequencies = self.clone();
        for tag in games.iter().flat_map(|game| &game.tags) {
            if tag.weight > 0.0 {
                frequencies.tags.entry(tag.id).or_insert(0);
            }
        }
        idf_from(&frequencies)
    }
}

pub fn tag_frequencies(games: &[Game]) -> TagFrequencies {
    let mut tags: BTreeMap<TagId, u32> = BTreeMap::new();
    for tag in games.iter().flat_map(|game| &game.tags) {
        if tag.weight > 0.0 {
            *tags.entry(tag.id).or_default() += 1;
        }
    }
    TagFrequencies {
        games: u32::try_from(games.len()).unwrap_or(u32::MAX),
        tags,
    }
}

pub fn idf_from(frequencies: &TagFrequencies) -> BTreeMap<TagId, f64> {
    let total = f64::from(frequencies.games);
    frequencies
        .tags
        .iter()
        .map(|(&id, &df)| (id, (total / (1.0 + f64::from(df))).ln().max(0.0)))
        .collect()
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TagName {
    pub english: String,
    pub italian: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Freshness {
    pub prices_updated_at: Timestamp,
    pub tags_updated_at: Timestamp,
    pub region: Region,
}

impl Freshness {
    pub fn prices_are_stale(&self, now: Timestamp, max_age_hours: u32, region: Region) -> bool {
        self.region != region
            || now.ms_since(self.prices_updated_at) > i64::from(max_age_hours) * 3_600_000
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{GameTag, Price, Reviews};

    const HOUR_MS: i64 = 3_600_000;
    const UPDATED_AT: Timestamp = Timestamp(1_700_000_000_000);

    fn freshness() -> Freshness {
        Freshness {
            prices_updated_at: UPDATED_AT,
            tags_updated_at: UPDATED_AT,
            region: Region::ITALY,
        }
    }

    fn hours_after_update(hours: i64) -> Timestamp {
        Timestamp(UPDATED_AT.0 + hours * HOUR_MS)
    }

    fn game_with_tags(id: u32, tags: &[(u32, f64)]) -> Game {
        Game {
            id: AppId(id),
            name: String::new(),
            price: Price {
                original_cents: 1000,
                discount: None,
            },
            reviews: Reviews {
                total: 0,
                positive: 0,
            },
            is_early_access: false,
            tags: tags
                .iter()
                .map(|&(id, weight)| GameTag {
                    id: TagId(id),
                    weight,
                })
                .collect(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    #[test]
    fn compute_idf_follows_the_smoothed_formula() {
        let games = [
            game_with_tags(1, &[(2, 0.5), (5, 0.5)]),
            game_with_tags(2, &[(2, 1.0)]),
            game_with_tags(3, &[]),
            game_with_tags(4, &[]),
        ];

        let idf = compute_idf(&games);

        assert_eq!(idf[&TagId(5)], 2.0_f64.ln());
        assert_eq!(idf[&TagId(2)], (4.0_f64 / 3.0).ln());
    }

    #[test]
    fn upcoming_games_stay_apart_and_leave_the_idf_alone() {
        let games = vec![game_with_tags(1, &[(2, 1.0)]), game_with_tags(2, &[])];
        let idf = compute_idf(&games);
        let upcoming = |id: u32| UpcomingGame {
            id: AppId(id),
            name: String::new(),
            price: None,
            is_early_access: false,
            tags: vec![GameTag {
                id: TagId(5),
                weight: 1.0,
            }],
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
            release_precision: crate::game::ReleasePrecision::None,
        };

        let catalog = Catalog::new(
            games,
            BTreeMap::new(),
            idf.clone(),
            freshness(),
            Currency::italian(),
        )
        .with_upcoming(vec![upcoming(9), upcoming(7)]);

        assert_eq!(catalog.idf, idf);
        assert_eq!(compute_idf(catalog.games()), idf);
        let ids: Vec<AppId> = catalog.upcoming().iter().map(|game| game.id).collect();
        assert_eq!(ids, [AppId(7), AppId(9)]);
        assert!(catalog.upcoming_game(AppId(9)).is_some());
        assert_eq!(catalog.game(AppId(9)), None);
        assert_eq!(catalog.upcoming_game(AppId(1)), None);
    }

    #[test]
    fn the_audience_comes_with_the_catalog_and_is_empty_without_it() {
        let audience = Audience::new(20261212, 1, vec![AppId(1)], vec![0.5]).unwrap();
        let bare = Catalog::new(
            Vec::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            freshness(),
            Currency::italian(),
        );

        assert!(bare.audience().is_empty());
        let with = bare.with_audience(Arc::new(audience));
        assert_eq!(with.audience().get(AppId(1)), Some(&[0.5][..]));
    }

    #[test]
    fn compute_idf_is_never_negative() {
        let games = [game_with_tags(1, &[(2, 1.0)])];

        assert_eq!(compute_idf(&games)[&TagId(2)], 0.0);
    }

    #[test]
    fn compute_idf_ignores_tags_with_zero_weight() {
        let games = [game_with_tags(1, &[(2, 1.0), (5, 0.0)])];

        assert!(!compute_idf(&games).contains_key(&TagId(5)));
    }

    #[test]
    fn the_idf_from_the_frequencies_is_the_idf_of_the_games() {
        let games = [
            game_with_tags(1, &[(2, 0.5), (5, 0.5), (7, 0.0)]),
            game_with_tags(2, &[(2, 1.0), (9, 0.2)]),
            game_with_tags(3, &[(9, 0.4)]),
            game_with_tags(4, &[]),
        ];

        let frequencies = tag_frequencies(&games);

        assert_eq!(frequencies.games, 4);
        assert_eq!(
            frequencies.tags,
            BTreeMap::from([(TagId(2), 2), (TagId(5), 1), (TagId(9), 2)])
        );
        assert_eq!(idf_from(&frequencies), compute_idf(&games));
    }

    #[test]
    fn a_tag_the_frequencies_miss_counts_in_no_game() {
        let frequencies = TagFrequencies {
            games: 100,
            tags: BTreeMap::from([(TagId(2), 9), (TagId(3), 49)]),
        };
        let games = [game_with_tags(1, &[(2, 1.0), (5, 0.5), (6, 0.0)])];

        let idf = frequencies.idf_for(&games);

        assert_eq!(idf[&TagId(2)], 10.0_f64.ln());
        assert_eq!(idf[&TagId(3)], 2.0_f64.ln());
        assert_eq!(idf[&TagId(5)], 100.0_f64.ln());
        assert!(!idf.contains_key(&TagId(6)));
    }

    #[test]
    fn prices_are_stale_when_older_than_max_age() {
        let now = Timestamp(hours_after_update(24).0 + 1);
        assert!(freshness().prices_are_stale(now, 24, Region::ITALY));
    }

    #[test]
    fn prices_are_not_stale_when_newer_than_max_age() {
        assert!(!freshness().prices_are_stale(hours_after_update(23), 24, Region::ITALY));
    }

    #[test]
    fn prices_are_not_stale_at_exactly_max_age() {
        assert!(!freshness().prices_are_stale(hours_after_update(24), 24, Region::ITALY));
    }

    #[test]
    fn prices_of_another_region_are_stale_even_when_new() {
        let us = Region::new("US").unwrap();

        assert!(freshness().prices_are_stale(UPDATED_AT, 24, us));
        assert!(!freshness().prices_are_stale(UPDATED_AT, 24, Region::ITALY));
    }
}
