use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Mutex, PoisonError},
};

use gamepalate_core::{
    best_match::best_matches,
    catalog::Catalog,
    filters::{FilterContext, FilterOptions, RefineMode, refine_games},
    game::{Price, Reviews},
    ids::AppId,
    off_catalog::OffCatalogGames,
    search::SearchInputs,
    taste::game_name,
    timestamp::Timestamp,
    votes::{Vote, Votes},
};
use jiff::tz::TimeZone;

use super::{Gamepalate, RecommendError, votes::games_passing};
use crate::log::failed;

/// A game of Refine, as its list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct RefineGame {
    pub id: AppId,
    pub name: String,
    pub price: Option<Price>,
    pub reviews: Option<Reviews>,
    pub store_url: String,
    pub vote: Option<Vote>,
    pub wished: bool,
    /// The day of the vote, or else the day the game went in the wishlist: for Newest.
    pub added: Option<String>,
    pub release_date: Option<Timestamp>,
    /// Still to come out. Buy leaves these out, since they can't be bought yet.
    pub upcoming: bool,
    /// Voted before it came out, and out for less than `OUT_NOW_DAYS`.
    pub out_now: bool,
}

fn candidates(inputs: &SearchInputs, mode: RefineMode, wishlist: bool) -> BTreeSet<AppId> {
    let context = FilterContext::new(
        inputs.signals,
        inputs.families,
        inputs.votes,
        inputs.corrections,
    );
    refine_games(
        mode,
        wishlist,
        inputs.signals,
        inputs.catalog,
        &context,
        &inputs.config.signals,
    )
}

struct Sources<'a> {
    votes: &'a Votes,
    catalog: &'a Catalog,
    off_catalog: &'a OffCatalogGames,
    wishlist: &'a [AppId],
    wishlist_added: &'a BTreeMap<AppId, Timestamp>,
}

fn rows(
    games: &BTreeSet<AppId>,
    sources: &Sources,
    now: Timestamp,
    zone: &TimeZone,
) -> Vec<RefineGame> {
    games
        .iter()
        .map(|&id| {
            let game = sources.catalog.game(id);
            let upcoming = sources.catalog.upcoming_game(id);
            let release_date = game
                .and_then(|game| game.release_date)
                .or_else(|| upcoming.and_then(|game| game.release_date));
            let vote = sources.votes.get(&id).cloned();
            let wished_on = sources
                .wishlist_added
                .get(&id)
                .and_then(|&at| day(at, zone));
            RefineGame {
                id,
                name: game_name(id, sources.catalog, sources.off_catalog),
                price: game.map(|game| game.price.as_of(now)),
                reviews: game.map(|game| game.reviews),
                store_url: format!("https://store.steampowered.com/app/{}/", id.0),
                added: vote.as_ref().map(|vote| vote.date.clone()).or(wished_on),
                release_date,
                upcoming: upcoming.is_some(),
                out_now: game.is_some()
                    && vote
                        .as_ref()
                        .is_some_and(|vote| vote.out_now(release_date, now)),
                vote,
                wished: sources.wishlist.contains(&id),
            }
        })
        .collect()
}

fn day(at: Timestamp, zone: &TimeZone) -> Option<String> {
    jiff::Timestamp::from_millisecond(at.0)
        .ok()
        .map(|time| time.to_zoned(zone.clone()).date().to_string())
}

fn quality_weight(inputs: &SearchInputs, mode: RefineMode) -> f64 {
    match mode {
        // You already bought the games you play, so how good they are doesn't count
        RefineMode::Play => 0.0,
        RefineMode::Buy => inputs.config.relevance.quality_weight,
    }
}

impl Gamepalate {
    /// The games of a mode of Refine. `wishlist` adds the wishlist to Buy.
    pub fn refine_games(&self, mode: RefineMode, wishlist: bool) -> Vec<RefineGame> {
        self.with_inputs(|inputs| {
            rows(
                &candidates(inputs, mode, wishlist),
                &Sources {
                    votes: inputs.votes,
                    catalog: inputs.catalog,
                    off_catalog: inputs.off_catalog,
                    wishlist: &inputs.signals.wishlist,
                    wishlist_added: &self.wishlist_added,
                },
                Timestamp(jiff::Timestamp::now().as_millisecond()),
                &TimeZone::system(),
            )
        })
    }

    /// The games among `games` that the filters in `options` leave in: with a filter, only
    /// those of the Catalog.
    pub fn refine_passing(
        &self,
        games: &[AppId],
        options: &FilterOptions,
    ) -> Result<BTreeSet<AppId>, RecommendError> {
        self.with_inputs(|inputs| {
            games_passing(
                inputs,
                games.iter().copied(),
                options,
                Timestamp(jiff::Timestamp::now().as_millisecond()),
            )
        })
        .inspect_err(failed("could not filter the games of Refine"))
    }

    /// The Best match of every game of a mode, the wishlist included. Kept until the revision
    /// changes, one for each mode.
    pub fn refine_matches(&self, mode: RefineMode) -> HashMap<AppId, f64> {
        let cache = match mode {
            RefineMode::Play => &self.play_matches,
            RefineMode::Buy => &self.buy_matches,
        };
        self.with_inputs(|inputs| {
            // Read with the inputs locked: a change takes their lock before its revision goes up
            let revision = self.revision();
            kept(cache, revision, || {
                best_matches(
                    inputs,
                    candidates(inputs, mode, true),
                    quality_weight(inputs, mode),
                )
            })
        })
    }
}

/// The Best match of a mode, kept until the revision changes: reopening Refine does not compute
/// them again.
fn kept(
    cache: &Mutex<Option<(u64, HashMap<AppId, f64>)>>,
    revision: u64,
    compute: impl FnOnce() -> HashMap<AppId, f64>,
) -> HashMap<AppId, f64> {
    let lock = || cache.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((kept_revision, matches)) = &*lock()
        && *kept_revision == revision
    {
        return matches.clone();
    }
    let matches = compute();
    *lock() = Some((revision, matches.clone()));
    matches
}

#[cfg(test)]
mod tests {
    use gamepalate_core::{
        catalog::Freshness, currency::Currency, game::Game, off_catalog::OffCatalogGame,
        region::Region, votes::VoteKind,
    };

    use super::*;

    fn catalog() -> Catalog {
        Catalog::new(
            vec![Game {
                id: AppId(10),
                name: "Portal 2".to_string(),
                price: Price {
                    original_cents: 999,
                    discount: None,
                },
                reviews: Reviews {
                    total: 100,
                    positive: 90,
                },
                is_early_access: false,
                tags: Vec::new(),
                developers: Vec::new(),
                franchises: Vec::new(),
                release_date: None,
            }],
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

    fn matches(score: f64) -> HashMap<AppId, f64> {
        HashMap::from([(AppId(620), score)])
    }

    #[test]
    fn the_best_matches_are_kept_while_the_revision_stays() {
        let cache = Mutex::new(None);
        let mut computed = 0;

        let first = kept(&cache, 0, || {
            computed += 1;
            matches(1.0)
        });
        let second = kept(&cache, 0, || {
            computed += 1;
            matches(2.0)
        });

        assert_eq!(computed, 1);
        assert_eq!(first, matches(1.0));
        assert_eq!(second, matches(1.0));
    }

    #[test]
    fn the_best_matches_are_computed_again_after_a_vote() {
        let cache = Mutex::new(None);
        kept(&cache, 0, || matches(1.0));

        let after_vote = kept(&cache, 1, || matches(2.0));

        assert_eq!(after_vote, matches(2.0));
        assert_eq!(kept(&cache, 1, || matches(3.0)), matches(2.0));
    }

    #[test]
    fn a_row_says_its_vote_its_wishlist_and_its_day() {
        let votes = Votes::from([(AppId(10), Vote::new(VoteKind::WouldTry, "2026-11-02"))]);
        let off_catalog = OffCatalogGames::from([(
            AppId(20),
            OffCatalogGame {
                tags: Vec::new(),
                name: Some("Old game".to_string()),
            },
        )]);
        let wishlist_added = BTreeMap::from([
            (AppId(10), Timestamp(1_700_000_000_000)),
            (AppId(20), Timestamp(1_700_000_000_000)),
        ]);
        let sources = Sources {
            votes: &votes,
            catalog: &catalog(),
            off_catalog: &off_catalog,
            wishlist: &[AppId(10), AppId(20)],
            wishlist_added: &wishlist_added,
        };

        let rows = rows(
            &BTreeSet::from([AppId(10), AppId(20), AppId(30)]),
            &sources,
            Timestamp(0),
            &TimeZone::UTC,
        );

        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "Portal 2");
        assert_eq!(rows[0].price.map(|price| price.final_cents()), Some(999));
        assert_eq!(rows[0].added.as_deref(), Some("2026-11-02"));
        assert!(rows[0].wished);
        assert_eq!(rows[1].name, "Old game");
        assert_eq!(rows[1].vote, None);
        assert_eq!(rows[1].price, None);
        assert_eq!(rows[1].added.as_deref(), Some("2023-11-14"));
        assert_eq!(rows[1].store_url, "https://store.steampowered.com/app/20/");
        assert!(!rows[2].wished);
        assert_eq!(rows[2].added, None);
    }

    #[test]
    fn a_game_voted_before_it_came_out_is_out_now_for_seven_days() {
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let release = Timestamp(100 * DAY);
        let mut catalog = catalog();
        catalog = Catalog::new(
            catalog
                .games()
                .iter()
                .map(|game| Game {
                    release_date: Some(release),
                    ..game.clone()
                })
                .collect(),
            BTreeMap::new(),
            BTreeMap::new(),
            catalog.freshness,
            catalog.currency,
        );
        let vote_at = |day: i64| Vote {
            at: Some(Timestamp(day * DAY)),
            ..Vote::new(VoteKind::WouldTry, "")
        };
        let out_now = |vote: Vote, today: i64| {
            let votes = Votes::from([(AppId(10), vote)]);
            let sources = Sources {
                votes: &votes,
                catalog: &catalog,
                off_catalog: &OffCatalogGames::new(),
                wishlist: &[],
                wishlist_added: &BTreeMap::new(),
            };
            let rows = rows(
                &BTreeSet::from([AppId(10)]),
                &sources,
                Timestamp(today * DAY),
                &TimeZone::UTC,
            );
            assert_eq!(rows[0].release_date, Some(release));
            assert!(!rows[0].upcoming);
            rows[0].out_now
        };

        assert!(out_now(vote_at(90), 106));
        assert!(!out_now(vote_at(90), 108));
        assert!(!out_now(vote_at(101), 103));
    }
}
