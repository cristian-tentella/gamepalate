use std::{cmp::Ordering, sync::Arc};

use gamepalate_core::{
    browse::marks,
    explanation::{NamedTag, seed_tags, shared_tags},
    filters::FilterContext,
    game::Reviews,
    ids::AppId,
    more_like::{MoreLikeOptions, more_like},
    search::SearchInputs,
    timestamp::Timestamp,
};

use super::{BrowseRow, Gamepalate};
use crate::{catalog_search::NameIndex, library::Standings};

/// The games most like one game, for its panel.
#[derive(Debug, Clone, PartialEq)]
pub struct MoreLike {
    /// The name of the game the list is about.
    pub name: Arc<str>,
    /// Its tags, the ones that can be lit: at most nine.
    pub tags: Vec<NamedTag>,
    /// The most similar first, at most 50.
    pub rows: Vec<MoreLikeRow>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MoreLikeRow {
    pub game: BrowseRow,
    /// The tags of the list's game that this one has too, at most five. With none, the two are
    /// played by the same people.
    pub shared: Vec<NamedTag>,
    /// In the wishlist or followed: a standing does not say it.
    pub wished: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoreLikeOrder {
    #[default]
    MostSimilar,
    BestReviewed,
    LowestPrice,
    BiggestDiscount,
}

impl MoreLike {
    /// The places in `rows` in the order of `order`. The rows stay as they are, so a change to
    /// one of them holds in every order. What is equal stays with the most similar first.
    pub fn order(&self, order: MoreLikeOrder) -> Vec<usize> {
        let mut places: Vec<usize> = (0..self.rows.len()).collect();
        places.sort_by(|&a, &b| {
            let (a, b) = (&self.rows[a].game, &self.rows[b].game);
            match order {
                MoreLikeOrder::MostSimilar => Ordering::Equal,
                MoreLikeOrder::BestReviewed => share(b.reviews, a.reviews),
                MoreLikeOrder::LowestPrice => price(a).cmp(&price(b)),
                MoreLikeOrder::BiggestDiscount => discount(b).cmp(&discount(a)),
            }
        });
        places
    }
}

// Compares the shares of positive reviews of `a` and `b`, without rounding them.
fn share(a: Reviews, b: Reviews) -> Ordering {
    let cross =
        |of: Reviews, other: Reviews| u64::from(of.positive) * u64::from(other.total.max(1));
    cross(a, b).cmp(&cross(b, a))
}

// A game without a price goes after every price.
fn price(row: &BrowseRow) -> (bool, u32) {
    (row.price.original_cents == 0, row.price.final_cents())
}

fn discount(row: &BrowseRow) -> u8 {
    row.price.discount.map_or(0, |discount| discount.percent)
}

fn list(
    inputs: &SearchInputs,
    names: &NameIndex,
    id: AppId,
    options: &MoreLikeOptions,
    now: Timestamp,
) -> Option<MoreLike> {
    let catalog = inputs.catalog;
    let context = FilterContext::new(
        inputs.signals,
        inputs.families,
        inputs.votes,
        inputs.corrections,
    );
    let marks = marks(&context, now);
    let positions = more_like(catalog, inputs.game_vectors, &marks, id, options, now)?;
    let games = catalog.games();
    let seed = games.binary_search_by_key(&id, |game| game.id).ok()?;
    let shown = names.shown_names(catalog);
    let tags = seed_tags(&games[seed], catalog);
    let standings = Standings::new(inputs);

    let rows = positions
        .into_iter()
        .map(|position| {
            let game = &games[position];
            let mark = marks.get(&game.id);
            MoreLikeRow {
                game: BrowseRow {
                    id: game.id,
                    name: Arc::clone(&shown[position]),
                    standing: mark.and_then(|_| standings.of(game.id, now)),
                    saved: mark.is_some_and(|mark| mark.saved),
                    price: game.price.as_of(now),
                    reviews: game.reviews,
                },
                shared: shared_tags(&tags, game),
                wished: mark.is_some_and(|mark| mark.wished),
            }
        })
        .collect();

    Some(MoreLike {
        name: Arc::clone(&shown[seed]),
        tags,
        rows,
    })
}

impl Gamepalate {
    /// The games of the catalog most like `id`, with what they share with it. `None` for a game
    /// that is not in the catalog. The taste and the votes don't change the order.
    pub fn more_like(&self, id: AppId, options: &MoreLikeOptions) -> Option<MoreLike> {
        let now = Timestamp(jiff::Timestamp::now().as_millisecond());
        self.with_inputs(|inputs| list(inputs, &self.names, id, options, now))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use gamepalate_core::{
        catalog::{Catalog, Freshness, TagName},
        config::Config,
        corrections::Corrections,
        currency::Currency,
        families::Families,
        game::{Discount, Game, GameTag, Price},
        game_vector::{GameVector, game_vectors},
        ids::TagId,
        more_like::MoreLikeMode,
        off_catalog::OffCatalogGames,
        region::Region,
        signals::{LibraryGame, Signals},
        votes::{Vote, VoteKind, Votes},
    };

    use super::*;
    use crate::library::GameStanding;

    const NOW: Timestamp = Timestamp(1_800_000_000_000);

    fn game(id: u32, tags: &[u32]) -> Game {
        Game {
            id: AppId(id),
            name: format!("Game {id}"),
            price: Price {
                original_cents: 1000,
                discount: None,
            },
            reviews: Reviews {
                total: 1000,
                positive: 900,
            },
            is_early_access: false,
            tags: tags
                .iter()
                .map(|&id| GameTag {
                    id: TagId(id),
                    weight: 1.0,
                })
                .collect(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    struct Fixture {
        catalog: Catalog,
        vectors: Vec<GameVector>,
        signals: Signals,
        votes: Votes,
        corrections: Corrections,
        families: Families,
        off_catalog: OffCatalogGames,
        config: Config,
    }

    impl Fixture {
        fn new(games: Vec<Game>) -> Fixture {
            let tags = BTreeMap::from([(
                TagId(1),
                TagName {
                    english: "Roguelike".to_string(),
                    italian: "Roguelike".to_string(),
                },
            )]);
            let catalog = Catalog::new(
                games,
                tags,
                (1..10).map(|id| (TagId(id), 1.0)).collect(),
                Freshness {
                    prices_updated_at: NOW,
                    tags_updated_at: NOW,
                    region: Region::ITALY,
                },
                Currency::italian(),
            );
            Fixture {
                vectors: game_vectors(&catalog),
                catalog,
                signals: Signals {
                    read_at: NOW,
                    library: Vec::new(),
                    borrowed: Vec::new(),
                    recent: Vec::new(),
                    wishlist: Vec::new(),
                    followed: Vec::new(),
                },
                votes: Votes::new(),
                corrections: Corrections::default(),
                families: Families::default(),
                off_catalog: OffCatalogGames::new(),
                config: Config::default(),
            }
        }

        fn list(&self, id: u32, options: &MoreLikeOptions) -> Option<MoreLike> {
            let inputs = SearchInputs {
                catalog: &self.catalog,
                game_vectors: &self.vectors,
                signals: &self.signals,
                votes: &self.votes,
                corrections: &self.corrections,
                families: &self.families,
                off_catalog: &self.off_catalog,
                config: &self.config,
            };
            let names = NameIndex::new(&self.catalog);
            list(&inputs, &names, AppId(id), options, NOW)
        }
    }

    fn ids(list: &MoreLike, order: MoreLikeOrder) -> Vec<u32> {
        list.order(order)
            .into_iter()
            .map(|place| list.rows[place].game.id.0)
            .collect()
    }

    #[test]
    fn a_list_has_the_name_and_tags_of_its_game_and_the_shared_tags_of_each_row() {
        let fixture = Fixture::new(vec![game(1, &[1, 2]), game(2, &[2, 3]), game(3, &[1, 2])]);

        let list = fixture.list(1, &MoreLikeOptions::default()).unwrap();

        assert_eq!(&*list.name, "Game 1");
        let tags = |tags: &[NamedTag]| -> Vec<String> {
            tags.iter().map(|tag| tag.name.clone()).collect()
        };
        assert_eq!(tags(&list.tags), ["Roguelike", "#2"]);
        assert_eq!(ids(&list, MoreLikeOrder::MostSimilar), [3, 2]);
        assert_eq!(tags(&list.rows[0].shared), ["Roguelike", "#2"]);
        assert_eq!(tags(&list.rows[1].shared), ["#2"]);
        assert_eq!(&*list.rows[1].game.name, "Game 2");
        assert!(fixture.list(9, &MoreLikeOptions::default()).is_none());
    }

    #[test]
    fn a_row_says_where_the_game_stands_and_has_the_price_of_now() {
        let mut over = game(4, &[1]);
        over.price.discount = Some(Discount {
            percent: 50,
            final_cents: 500,
            end: Some(Timestamp(NOW.0 - 1)),
        });
        let mut fixture = Fixture::new(vec![game(1, &[1]), game(2, &[1]), game(3, &[1]), over]);
        fixture.signals.library.push(LibraryGame {
            id: AppId(2),
            total_hours: 4.0,
            last_played: None,
        });
        fixture.votes.insert(
            AppId(3),
            Vote {
                saved: true,
                ..Vote::new(VoteKind::WouldTry, "2026-12-01")
            },
        );

        fixture.signals.wishlist.push(AppId(4));

        let list = fixture.list(1, &MoreLikeOptions::default()).unwrap();

        assert_eq!(
            list.rows.iter().map(|row| row.wished).collect::<Vec<_>>(),
            [false, false, true]
        );
        let rows: Vec<_> = list
            .rows
            .iter()
            .map(|row| (row.game.standing, row.game.saved))
            .collect();
        assert_eq!(
            rows,
            [
                (Some(GameStanding::InLibrary { hours: 4.0 }), false),
                (Some(GameStanding::WouldTry), true),
                (None, false),
            ]
        );
        assert_eq!(list.rows[2].game.price.discount, None);

        let new = MoreLikeOptions {
            mode: MoreLikeMode::NewToYou,
            ..MoreLikeOptions::default()
        };
        let list = fixture.list(1, &new).unwrap();
        assert_eq!(ids(&list, MoreLikeOrder::MostSimilar), [3, 4]);
    }

    #[test]
    fn a_game_without_tags_has_an_empty_list() {
        let fixture = Fixture::new(vec![game(1, &[]), game(2, &[1])]);

        let list = fixture.list(1, &MoreLikeOptions::default()).unwrap();

        assert!(list.tags.is_empty() && list.rows.is_empty());
    }

    // The rows come in the order of the ids: they all have the same tags and quality but what
    // each order looks at.
    fn priced(rows: &[(u32, u32, u8, u32, u32)]) -> MoreLike {
        MoreLike {
            name: Arc::from("seed"),
            tags: Vec::new(),
            rows: rows
                .iter()
                .map(|&(id, original, percent, total, positive)| MoreLikeRow {
                    game: BrowseRow {
                        id: AppId(id),
                        name: Arc::from("game"),
                        standing: None,
                        saved: false,
                        price: Price {
                            original_cents: original,
                            discount: (percent > 0).then_some(Discount {
                                percent,
                                final_cents: original * u32::from(100 - percent) / 100,
                                end: None,
                            }),
                        },
                        reviews: Reviews { total, positive },
                    },
                    shared: Vec::new(),
                    wished: false,
                })
                .collect(),
        }
    }

    #[test]
    fn the_other_orders_reorder_the_same_rows_and_leave_ties_by_similarity() {
        // id, price, discount, reviews, positive
        let list = priced(&[
            (1, 2000, 0, 100, 80),
            (2, 0, 0, 100, 90),
            (3, 1000, 50, 200, 160),
            (4, 500, 0, 300, 270),
            (5, 800, 20, 1000, 950),
        ]);

        assert_eq!(ids(&list, MoreLikeOrder::MostSimilar), [1, 2, 3, 4, 5]);
        // 2 and 4 are at 90%, 1 and 3 at 80%
        assert_eq!(ids(&list, MoreLikeOrder::BestReviewed), [5, 2, 4, 1, 3]);
        // 3 and 4 cost 500, and 2 has no price
        assert_eq!(ids(&list, MoreLikeOrder::LowestPrice), [3, 4, 5, 1, 2]);
        assert_eq!(ids(&list, MoreLikeOrder::BiggestDiscount), [3, 5, 1, 2, 4]);
    }
}
