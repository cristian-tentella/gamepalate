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
use gamepalate_store::gui::{BuyOrder, PlayOrder, RefineSettings};
use jiff::tz::TimeZone;

use super::{
    Gamepalate, RecommendError,
    game_order::{GameOrder, OrderKey, sort_games},
    votes::games_passing,
};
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

/// The list of a mode of Refine, with what the window needs to draw it.
#[derive(Debug, Clone, PartialEq)]
pub struct RefineList {
    /// The games that pass the filters, in order.
    pub games: Vec<RefineGame>,
    /// How many games the filters leave in: `games.len()`.
    pub passing: usize,
    /// How many games the mode has, whatever the filters.
    pub total: usize,
    /// No Best match has been computed for the mode yet, ever: the games without a score are
    /// all there is to order by.
    pub matches_waiting: bool,
}

/// Both modes of Refine. A filter that cannot be applied is the error of its mode alone.
#[derive(Debug)]
pub struct RefineLists {
    pub play: Result<RefineList, RecommendError>,
    pub buy: Result<RefineList, RecommendError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModeOrder {
    BestMatch,
    Positive,
    Shared(GameOrder),
}

impl From<PlayOrder> for ModeOrder {
    fn from(order: PlayOrder) -> ModeOrder {
        match order {
            PlayOrder::BestMatch => ModeOrder::BestMatch,
            PlayOrder::Positive => ModeOrder::Positive,
        }
    }
}

impl From<BuyOrder> for ModeOrder {
    fn from(order: BuyOrder) -> ModeOrder {
        match order {
            BuyOrder::BestMatch => ModeOrder::BestMatch,
            BuyOrder::Price => ModeOrder::Shared(GameOrder::Price),
            BuyOrder::Discount => ModeOrder::Shared(GameOrder::Discount),
            BuyOrder::Newest => ModeOrder::Shared(GameOrder::Newest),
        }
    }
}

/// The share of positive reviews; a game without reviews goes last.
fn positive(reviews: Option<&Reviews>) -> f64 {
    reviews.and_then(Reviews::positive_share).unwrap_or(-1.0)
}

fn total(reviews: Option<&Reviews>) -> u32 {
    reviews.map_or(0, |reviews| reviews.total)
}

/// The list of a mode: `games` are all of its games, `passing` the ones that pass its filters
/// (`None` when none is chosen) and `matches` its Best match, if there has ever been one.
fn refine_list(
    games: &[RefineGame],
    passing: Option<&BTreeSet<AppId>>,
    order: ModeOrder,
    matches: Option<&HashMap<AppId, f64>>,
) -> RefineList {
    let mut rows: Vec<&RefineGame> = games
        .iter()
        .filter(|game| passing.is_none_or(|passing| passing.contains(&game.id)))
        .collect();
    rows.sort_by_key(|game| game.id);
    let name = |game: &RefineGame| game.name.to_lowercase();

    match order {
        ModeOrder::BestMatch => {
            let score = |game: &RefineGame| {
                matches
                    .and_then(|matches| matches.get(&game.id))
                    .copied()
                    .unwrap_or(f64::NEG_INFINITY)
            };
            rows.sort_by(|a, b| {
                score(b)
                    .total_cmp(&score(a))
                    .then_with(|| name(a).cmp(&name(b)))
            });
        }
        ModeOrder::Positive => rows.sort_by(|a, b| {
            positive(b.reviews.as_ref())
                .total_cmp(&positive(a.reviews.as_ref()))
                .then_with(|| total(b.reviews.as_ref()).cmp(&total(a.reviews.as_ref())))
                .then_with(|| name(a).cmp(&name(b)))
        }),
        ModeOrder::Shared(order) => sort_games(&mut rows, order, |game| OrderKey {
            price: game.price,
            added: game.added.as_deref(),
            name: &game.name,
        }),
    }

    RefineList {
        passing: rows.len(),
        total: games.len(),
        matches_waiting: matches.is_none(),
        games: rows.into_iter().cloned().collect(),
    }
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
    fn refine_games(&self, mode: RefineMode, wishlist: bool) -> Vec<RefineGame> {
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
    fn refine_passing(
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

    /// The lists of both modes of Refine for `settings`, in their orders. The Best match is the
    /// last one computed, of whatever revision: a vote does not send the list back to waiting nor
    /// reorder it, and a mode that has never had one says so in `matches_waiting`.
    pub fn refine_lists(&self, settings: &RefineSettings) -> RefineLists {
        let list = |mode: RefineMode,
                    wishlist: bool,
                    filters: &FilterOptions,
                    order: ModeOrder|
         -> Result<RefineList, RecommendError> {
            let games = self.refine_games(mode, wishlist);
            let passing = if *filters == FilterOptions::default() {
                None
            } else {
                let ids: Vec<AppId> = games.iter().map(|game| game.id).collect();
                Some(self.refine_passing(&ids, filters)?)
            };
            let matches = self.last_matches(mode);
            Ok(refine_list(
                &games,
                passing.as_ref(),
                order,
                matches.as_ref(),
            ))
        };
        RefineLists {
            play: list(
                RefineMode::Play,
                true,
                &settings.play.filters,
                settings.play.order.into(),
            ),
            buy: list(
                RefineMode::Buy,
                settings.buy.wishlist,
                &settings.buy.filters,
                settings.buy.order.into(),
            ),
        }
    }

    /// The last Best match computed for a mode, of any revision, without computing one.
    fn last_matches(&self, mode: RefineMode) -> Option<HashMap<AppId, f64>> {
        let cache = match mode {
            RefineMode::Play => &self.play_matches,
            RefineMode::Buy => &self.buy_matches,
        };
        last_of(cache)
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

/// What `cache` holds, of whatever revision, without computing anything.
fn last_of(cache: &Mutex<Option<(u64, HashMap<AppId, f64>)>>) -> Option<HashMap<AppId, f64>> {
    cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|(_, matches)| matches.clone())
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
        catalog::Freshness,
        currency::Currency,
        game::{Discount, Game},
        off_catalog::OffCatalogGame,
        region::Region,
        votes::VoteKind,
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

    fn game(id: u32, name: &str) -> RefineGame {
        RefineGame {
            id: AppId(id),
            name: name.to_string(),
            price: None,
            reviews: None,
            store_url: String::new(),
            vote: None,
            wished: false,
            added: None,
            release_date: None,
            upcoming: false,
            out_now: false,
        }
    }

    fn reviewed(id: u32, name: &str, total: u32, positive: u32) -> RefineGame {
        RefineGame {
            reviews: Some(Reviews { total, positive }),
            ..game(id, name)
        }
    }

    fn priced(id: u32, name: &str, cents: u32, discount: Option<u8>) -> RefineGame {
        RefineGame {
            price: Some(Price {
                original_cents: cents,
                discount: discount.map(|percent| Discount {
                    percent,
                    final_cents: cents * u32::from(100 - percent) / 100,
                    end: None,
                }),
            }),
            ..game(id, name)
        }
    }

    fn ids(list: &RefineList) -> Vec<u32> {
        list.games.iter().map(|game| game.id.0).collect()
    }

    fn ordered(games: &[RefineGame], order: ModeOrder) -> Vec<u32> {
        ids(&refine_list(games, None, order, None))
    }

    #[test]
    fn best_match_puts_the_games_without_a_score_last() {
        let games = [game(1, "Alpha"), game(2, "Beta"), game(3, "Gamma")];
        let matches = HashMap::from([(AppId(1), 0.2), (AppId(3), 0.9)]);

        let list = refine_list(&games, None, ModeOrder::BestMatch, Some(&matches));

        assert_eq!(ids(&list), [3, 1, 2]);
        assert!(!list.matches_waiting);
    }

    #[test]
    fn positive_share_puts_missing_reviews_last() {
        assert_eq!(positive(None), -1.0);
        assert_eq!(
            positive(Some(&Reviews {
                total: 0,
                positive: 0
            })),
            -1.0
        );
        assert_eq!(
            positive(Some(&Reviews {
                total: 4,
                positive: 3
            })),
            0.75
        );
    }

    #[test]
    fn positive_reviews_go_by_share_then_by_count() {
        let games = [
            reviewed(1, "Small", 10, 9),
            reviewed(2, "Big", 1000, 900),
            reviewed(3, "Best", 100, 99),
            game(4, "None"),
        ];

        assert_eq!(ordered(&games, ModeOrder::Positive), [3, 2, 1, 4]);
    }

    #[test]
    fn price_and_discount_use_the_shared_order() {
        let games = [
            priced(1, "Dear", 3000, Some(50)),
            priced(2, "Cheap", 500, None),
            priced(3, "Off", 2000, Some(75)),
            game(4, "Unpriced"),
        ];

        assert_eq!(
            ordered(&games, ModeOrder::Shared(GameOrder::Price)),
            [2, 3, 1, 4]
        );
        assert_eq!(
            ordered(&games, ModeOrder::Shared(GameOrder::Discount)),
            [3, 1, 2, 4]
        );
    }

    #[test]
    fn newest_puts_the_last_added_first_and_the_undated_last() {
        let dated = |id, name, day: &str| RefineGame {
            added: Some(day.to_string()),
            ..game(id, name)
        };
        let games = [
            dated(1, "Old", "2026-01-02"),
            game(2, "Undated"),
            dated(3, "New", "2026-11-20"),
        ];

        assert_eq!(
            ordered(&games, ModeOrder::Shared(GameOrder::Newest)),
            [3, 1, 2]
        );
    }

    #[test]
    fn games_that_tie_stay_in_the_order_of_their_id() {
        let games = [game(3, "Same"), game(1, "Same"), game(2, "Same")];

        assert_eq!(ordered(&games, ModeOrder::BestMatch), [1, 2, 3]);
        assert_eq!(
            ordered(&games, ModeOrder::Shared(GameOrder::Price)),
            [1, 2, 3]
        );
    }

    #[test]
    fn only_the_games_that_pass_the_filters_are_listed_and_counted() {
        let games = [game(1, "Alpha"), game(2, "Beta"), game(3, "Gamma")];
        let passing = BTreeSet::from([AppId(1), AppId(3)]);

        let list = refine_list(
            &games,
            Some(&passing),
            ModeOrder::Shared(GameOrder::Newest),
            None,
        );

        assert_eq!(ids(&list), [1, 3]);
        assert_eq!((list.passing, list.total), (2, 3));
        assert_eq!(
            refine_list(&games, None, ModeOrder::Positive, None).passing,
            3
        );
    }

    #[test]
    fn without_any_best_match_the_list_waits_for_one() {
        let games = [game(1, "Alpha")];

        assert!(refine_list(&games, None, ModeOrder::BestMatch, None).matches_waiting);
        assert!(
            !refine_list(&games, None, ModeOrder::BestMatch, Some(&HashMap::new())).matches_waiting
        );
    }

    #[test]
    fn each_order_of_gui_toml_maps_to_its_order() {
        assert_eq!(ModeOrder::from(PlayOrder::Positive), ModeOrder::Positive);
        assert_eq!(ModeOrder::from(BuyOrder::BestMatch), ModeOrder::BestMatch);
        assert_eq!(
            ModeOrder::from(BuyOrder::Price),
            ModeOrder::Shared(GameOrder::Price)
        );
        assert_eq!(
            ModeOrder::from(BuyOrder::Discount),
            ModeOrder::Shared(GameOrder::Discount)
        );
        assert_eq!(
            ModeOrder::from(BuyOrder::Newest),
            ModeOrder::Shared(GameOrder::Newest)
        );
    }

    #[test]
    fn the_last_best_match_is_read_whatever_its_revision() {
        let play = Mutex::new(None);
        assert_eq!(last_of(&play), None);

        kept(&play, 0, || matches(1.0));

        assert_eq!(last_of(&play), Some(matches(1.0)));
        kept(&play, 5, || matches(2.0));
        assert_eq!(last_of(&play), Some(matches(2.0)));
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
