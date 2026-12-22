//! The games most like one game: what they have in common with it, not what the
//! user would like. Neither the taste, the opinion nor the votes change the order.

use std::collections::{HashMap, HashSet};

use crate::{
    browse::Mark,
    catalog::Catalog,
    game::Game,
    game_vector::GameVector,
    ids::{AppId, TagId},
    tag_vector::dot,
    timestamp::Timestamp,
    votes::VoteKind,
};

/// The most games in a list.
pub const MORE_LIKE_GAMES: usize = 50;

// A candidate has at least these reviews; the game the list is about needs none.
const MIN_REVIEWS: u32 = 300;

// How many games of one developer or franchise a list takes.
const PER_MAKER: usize = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MoreLikeMode {
    #[default]
    EveryGame,
    /// Without the games you have and the Not for me.
    NewToYou,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MoreLikeOptions {
    pub mode: MoreLikeMode,
    /// A game stays only with all of these among its tags.
    pub tags: Vec<TagId>,
    pub only_discounted: bool,
}

/// The positions in `Catalog::games` of the games most like `seed`, the closest first, at most
/// [`MORE_LIKE_GAMES`]. `vectors` are the `game_vectors` of the catalog. `None` for a game that
/// is not in the catalog.
pub fn more_like(
    catalog: &Catalog,
    vectors: &[GameVector],
    marks: &HashMap<AppId, Mark>,
    seed: AppId,
    options: &MoreLikeOptions,
    now: Timestamp,
) -> Option<Vec<usize>> {
    let games = catalog.games();
    let seed = games.binary_search_by_key(&seed, |game| game.id).ok()?;
    let from = &vectors[seed];
    if from.norm == 0.0 {
        return Some(Vec::new());
    }
    let audience = from.audience.as_ref().map(|row| row.unit());

    let mut scored: Vec<(usize, f64)> = games
        .iter()
        .zip(vectors)
        .enumerate()
        .filter(|&(position, (game, vector))| {
            position != seed
                && vector.norm > 0.0
                && game.reviews.total >= MIN_REVIEWS
                && passes(game, marks, options, now)
        })
        .map(|(position, (_, vector))| {
            let tags = dot(&from.tag_vector, &vector.tag_vector) / (from.norm * vector.norm);
            let players = audience
                .as_ref()
                .zip(vector.audience.as_ref())
                .map(|(from, row)| from.iter().zip(row.unit()).map(|(a, b)| a * b).sum::<f64>());
            let similarity = players.map_or(tags, |players| (tags + players) / 2.0);
            (position, similarity * vector.quality.max(0.0).sqrt())
        })
        .collect();
    // The catalog is in appid order, so a tie goes by the position
    scored.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));

    let mut taken: HashMap<&str, usize> = HashMap::new();
    let mut list = Vec::new();
    for (position, _) in scored {
        if list.len() == MORE_LIKE_GAMES {
            break;
        }
        let game = &games[position];
        let makers: HashSet<&str> = game
            .developers
            .iter()
            .chain(&game.franchises)
            .map(String::as_str)
            .collect();
        if makers
            .iter()
            .any(|maker| taken.get(maker).is_some_and(|&count| count >= PER_MAKER))
        {
            continue;
        }
        for maker in makers {
            *taken.entry(maker).or_default() += 1;
        }
        list.push(position);
    }
    Some(list)
}

fn passes(
    game: &Game,
    marks: &HashMap<AppId, Mark>,
    options: &MoreLikeOptions,
    now: Timestamp,
) -> bool {
    let new = options.mode == MoreLikeMode::EveryGame
        || !marks
            .get(&game.id)
            .is_some_and(|mark| mark.owned || mark.vote.is_some_and(VoteKind::is_no));
    let discounted = !options.only_discounted
        || game
            .price
            .as_of(now)
            .discount
            .is_some_and(|discount| discount.percent > 0);

    new && discounted
        && options
            .tags
            .iter()
            .all(|&tag| game.tags.iter().any(|own| own.id == tag))
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use super::*;
    use crate::{
        audience::Audience,
        catalog::Freshness,
        currency::Currency,
        game::{Discount, GameTag, Price, Reviews},
        game_vector::game_vectors,
        region::Region,
    };

    const NOW: Timestamp = Timestamp(1_000_000_000_000);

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

    fn reviewed(mut game: Game, total: u32, positive: u32) -> Game {
        game.reviews = Reviews { total, positive };
        game
    }

    fn by(mut game: Game, developers: &[&str], franchises: &[&str]) -> Game {
        game.developers = developers.iter().map(|name| name.to_string()).collect();
        game.franchises = franchises.iter().map(|name| name.to_string()).collect();
        game
    }

    // Every tag has the same IDF, so the cosine of the tags only counts how many are shared.
    fn catalog(games: Vec<Game>) -> Catalog {
        let idf = (1..100).map(|id| (TagId(id), 1.0)).collect();
        Catalog::new(
            games,
            BTreeMap::new(),
            idf,
            Freshness {
                prices_updated_at: NOW,
                tags_updated_at: NOW,
                region: Region::ITALY,
            },
            Currency::italian(),
        )
    }

    fn with_audience(catalog: Catalog, rows: &[(u32, [f32; 2])]) -> Catalog {
        let ids = rows.iter().map(|&(id, _)| AppId(id)).collect();
        let values = rows.iter().flat_map(|&(_, values)| values).collect();
        let audience = Audience::new(20_261_221, 2, ids, values).unwrap();
        catalog.with_audience(Arc::new(audience))
    }

    fn listed_with(
        catalog: &Catalog,
        marks: &HashMap<AppId, Mark>,
        seed: u32,
        options: &MoreLikeOptions,
    ) -> Vec<u32> {
        let vectors = game_vectors(catalog);
        more_like(catalog, &vectors, marks, AppId(seed), options, NOW)
            .unwrap()
            .into_iter()
            .map(|position| catalog.games()[position].id.0)
            .collect()
    }

    fn listed(catalog: &Catalog, seed: u32) -> Vec<u32> {
        listed_with(catalog, &HashMap::new(), seed, &MoreLikeOptions::default())
    }

    #[test]
    fn a_game_outside_the_catalog_has_no_list() {
        let catalog = catalog(vec![game(1, &[1])]);

        let list = more_like(
            &catalog,
            &game_vectors(&catalog),
            &HashMap::new(),
            AppId(9),
            &MoreLikeOptions::default(),
            NOW,
        );

        assert_eq!(list, None);
    }

    #[test]
    fn similarity_is_half_the_tags_and_half_the_audience() {
        // 2 has all the tags but other players, 3 half the tags and the same players: tags
        // alone put 2 first, the mean puts 3 first (0.5 against 0.854)
        let games = vec![game(1, &[1, 2]), game(2, &[1, 2]), game(3, &[1, 3])];
        let tags_only = catalog(games.clone());
        let mixed = with_audience(
            catalog(games),
            &[(1, [1.0, 0.0]), (2, [0.0, 1.0]), (3, [1.0, 0.0])],
        );

        assert_eq!(listed(&tags_only, 1), [2, 3]);
        assert_eq!(listed(&mixed, 1), [3, 2]);
    }

    #[test]
    fn without_the_audience_of_one_of_the_two_only_the_tags_count() {
        // 2 has no audience: its similarity is its whole tags cosine, 1, above the 0.854 of 3
        let games = vec![game(1, &[1, 2]), game(2, &[1, 2]), game(3, &[1, 3])];
        let catalog = with_audience(catalog(games), &[(1, [1.0, 0.0]), (3, [1.0, 0.0])]);

        assert_eq!(listed(&catalog, 1), [2, 3]);
    }

    #[test]
    fn a_row_of_zeros_counts_as_no_audience_on_either_side() {
        let games = vec![game(1, &[1, 2]), game(2, &[1, 2]), game(3, &[1, 3])];
        let candidate = with_audience(
            catalog(games.clone()),
            &[(1, [1.0, 0.0]), (2, [0.0, 0.0]), (3, [1.0, 0.0])],
        );
        let seed = with_audience(
            catalog(games),
            &[(1, [0.0, 0.0]), (2, [0.0, 1.0]), (3, [1.0, 0.0])],
        );

        assert_eq!(listed(&candidate, 1), [2, 3]);
        assert_eq!(listed(&seed, 1), [2, 3]);
    }

    #[test]
    fn a_seed_without_audience_goes_by_the_tags_alone() {
        let games = vec![game(1, &[1, 2]), game(2, &[1, 2]), game(3, &[1, 3])];
        let catalog = with_audience(catalog(games), &[(2, [0.0, 1.0]), (3, [1.0, 0.0])]);

        assert_eq!(listed(&catalog, 1), [2, 3]);
    }

    #[test]
    fn the_order_is_similarity_times_the_root_of_the_quality_and_then_the_appid() {
        // The same tags: 2 is worse reviewed than 3 and 4, which are equal
        let catalog = catalog(vec![
            game(1, &[1]),
            reviewed(game(2, &[1]), 1000, 500),
            game(4, &[1]),
            game(3, &[1]),
        ]);

        assert_eq!(listed(&catalog, 1), [3, 4, 2]);
    }

    #[test]
    fn a_candidate_has_300_reviews_and_tags_and_is_not_the_seed() {
        let catalog = catalog(vec![
            reviewed(game(1, &[1]), 10, 10),
            reviewed(game(2, &[1]), 299, 299),
            reviewed(game(3, &[1]), 300, 300),
            game(4, &[]),
        ]);

        assert_eq!(listed(&catalog, 1), [3]);
    }

    #[test]
    fn a_seed_without_tags_has_an_empty_list() {
        let catalog = catalog(vec![game(1, &[]), game(2, &[1])]);

        assert!(listed(&catalog, 1).is_empty());
    }

    #[test]
    fn a_developer_or_franchise_is_taken_twice_at_most() {
        // 6 shares the developer of 2 and 3 only as a franchise, and 7 has no maker
        let catalog = catalog(vec![
            game(1, &[1]),
            by(game(2, &[1]), &["Studio"], &["Studio"]),
            by(game(3, &[1]), &["Studio"], &[]),
            by(game(4, &[1]), &["Studio"], &["Other"]),
            by(game(5, &[1]), &["Third"], &["Other"]),
            by(game(6, &[1]), &["Fourth"], &["Studio"]),
            game(7, &[1]),
        ]);

        assert_eq!(listed(&catalog, 1), [2, 3, 5, 7]);
    }

    #[test]
    fn a_game_left_out_for_its_maker_takes_no_place_of_its_other_makers() {
        let catalog = catalog(vec![
            game(1, &[1]),
            by(game(2, &[1]), &["Full"], &[]),
            by(game(3, &[1]), &["Full"], &[]),
            by(game(4, &[1]), &["Full", "New"], &[]),
            by(game(5, &[1]), &["New"], &[]),
            by(game(6, &[1]), &["New"], &[]),
        ]);

        assert_eq!(listed(&catalog, 1), [2, 3, 5, 6]);
    }

    #[test]
    fn a_list_has_50_games_and_a_tag_fills_it_again_from_further_down() {
        // 1 to 60 are closer than 100 to 110, which alone have the tag 9
        let mut games = vec![game(200, &[1])];
        games.extend((1..=60).map(|id| game(id, &[1])));
        games.extend((100..=110).map(|id| game(id, &[1, 9])));
        let catalog = catalog(games);
        let lit = MoreLikeOptions {
            tags: vec![TagId(9)],
            ..MoreLikeOptions::default()
        };

        assert_eq!(listed(&catalog, 200), (1..=50).collect::<Vec<_>>());
        assert_eq!(
            listed_with(&catalog, &HashMap::new(), 200, &lit),
            (100..=110).collect::<Vec<_>>()
        );
    }

    #[test]
    fn the_filters_go_before_the_maker_cap() {
        let catalog = catalog(vec![
            game(1, &[1]),
            by(game(2, &[1]), &["Studio"], &[]),
            by(game(3, &[1]), &["Studio"], &[]),
            by(game(4, &[1, 9]), &["Studio"], &[]),
        ]);
        let lit = MoreLikeOptions {
            tags: vec![TagId(9)],
            ..MoreLikeOptions::default()
        };

        assert_eq!(listed_with(&catalog, &HashMap::new(), 1, &lit), [4]);
    }

    #[test]
    fn every_lit_tag_must_be_among_the_tags_of_a_game_with_any_weight() {
        let mut faint = game(3, &[1, 2]);
        faint.tags.push(GameTag {
            id: TagId(3),
            weight: 0.01,
        });
        let catalog = catalog(vec![game(1, &[1]), game(2, &[1, 2]), faint]);
        let lit = MoreLikeOptions {
            tags: vec![TagId(2), TagId(3)],
            ..MoreLikeOptions::default()
        };

        assert_eq!(listed_with(&catalog, &HashMap::new(), 1, &lit), [3]);
    }

    #[test]
    fn new_to_you_leaves_out_the_owned_games_and_the_not_for_me() {
        let catalog = catalog((1..=6).map(|id| game(id, &[1])).collect());
        let mark = |owned, vote| Mark {
            owned,
            vote,
            ..Mark::default()
        };
        let marks = HashMap::from([
            (AppId(2), mark(true, None)),
            (AppId(3), mark(false, Some(VoteKind::NotForMe))),
            (AppId(4), mark(false, Some(VoteKind::WouldTry))),
            (AppId(5), mark(false, Some(VoteKind::Later))),
        ]);
        let new = MoreLikeOptions {
            mode: MoreLikeMode::NewToYou,
            ..MoreLikeOptions::default()
        };

        assert_eq!(listed_with(&catalog, &marks, 1, &new), [4, 5, 6]);
        assert_eq!(
            listed_with(&catalog, &marks, 1, &MoreLikeOptions::default()),
            [2, 3, 4, 5, 6]
        );
    }

    #[test]
    fn on_sale_keeps_the_discounts_that_still_run() {
        let sale = |id, end| {
            let mut game = game(id, &[1]);
            game.price.discount = Some(Discount {
                percent: 50,
                final_cents: 500,
                end: Some(Timestamp(NOW.0 + end)),
            });
            game
        };
        let catalog = catalog(vec![game(1, &[1]), game(2, &[1]), sale(3, 1), sale(4, -1)]);
        let options = MoreLikeOptions {
            only_discounted: true,
            ..MoreLikeOptions::default()
        };

        assert_eq!(listed_with(&catalog, &HashMap::new(), 1, &options), [3]);
    }
}
