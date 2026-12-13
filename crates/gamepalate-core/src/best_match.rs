use std::collections::HashMap;

use crate::{
    affinity::{MixedProfile, audience_columns, halves, profile_similarity},
    game_vector::GameVector,
    ids::AppId,
    opinion::{held_out_opinions, opinion_model},
    ranking::relevance,
    search::{SearchInputs, search_tastes},
    tag_vector::{add_weighted, norm},
    taste::Taste,
};

/// How well each candidate matches the taste of the Signals, which leaves the candidate out. A
/// voted candidate gets the Parere of the votes without its own; the others the usual one. A
/// candidate without a vector has no score.
pub fn best_matches(
    inputs: &SearchInputs,
    candidates: impl IntoIterator<Item = AppId>,
    quality_weight: f64,
) -> HashMap<AppId, f64> {
    let Some(signals) = search_tastes(inputs, None)
        .ok()
        .and_then(|tastes| tastes.into_iter().next())
    else {
        return HashMap::new();
    };
    let mut indices: Vec<usize> = candidates
        .into_iter()
        .filter_map(|id| {
            inputs
                .game_vectors
                .binary_search_by_key(&id, |game_vector| game_vector.id)
                .ok()
        })
        .collect();
    indices.sort_unstable();
    indices.dedup();
    let Some(affinities) = held_out_affinities(inputs.game_vectors, &signals.taste, &indices)
    else {
        return HashMap::new();
    };
    let votes_weight = inputs.config.relevance.votes_weight;
    let opinions = if votes_weight > 0.0 {
        candidate_opinions(inputs, &indices)
    } else {
        HashMap::new()
    };

    indices
        .iter()
        .zip(affinities)
        .map(|(&i, affinity)| {
            let game_vector = &inputs.game_vectors[i];
            let opinion = opinions.get(&game_vector.id).copied().unwrap_or(0.0);
            let score = relevance(affinity, game_vector.quality, quality_weight)
                * (votes_weight * opinion).exp();
            (game_vector.id, score)
        })
        .collect()
}

fn candidate_opinions(inputs: &SearchInputs, indices: &[usize]) -> HashMap<AppId, f64> {
    let (voted, unvoted): (Vec<AppId>, Vec<AppId>) = indices
        .iter()
        .map(|&i| inputs.game_vectors[i].id)
        .partition(|id| inputs.votes.contains_key(id));
    let liked = inputs.liked_creators();
    let mut opinions = if voted.is_empty() {
        HashMap::new()
    } else {
        held_out_opinions(inputs.votes, inputs.catalog, &liked)
    };
    if !unvoted.is_empty()
        && let Some(model) = opinion_model(inputs.votes, inputs.catalog, &liked)
    {
        opinions.extend(unvoted.iter().filter_map(|&id| {
            inputs
                .catalog
                .game(id)
                .map(|game| (id, model.opinion(game)))
        }));
    }
    opinions
}

fn held_out_affinities(
    game_vectors: &[GameVector],
    taste: &Taste,
    candidates: &[usize],
) -> Option<Vec<f64>> {
    let mut halves = halves(game_vectors, taste)?;
    let profile = taste.profile();
    let mixed_profile = MixedProfile::new(taste, audience_columns(game_vectors));

    for &i in candidates {
        let game_vector = &game_vectors[i];
        let Some(taste_game) = taste.games.iter().find(|game| game.id == game_vector.id) else {
            continue;
        };
        let mut held_out_profile = profile.clone();
        add_weighted(
            &mut held_out_profile,
            &taste_game.tag_vector,
            -taste_game.weight,
        );
        let held_out_norm = norm(&held_out_profile);
        halves.profile[i] = if held_out_norm == 0.0 {
            0.0
        } else {
            profile_similarity(game_vector, &held_out_profile, held_out_norm)
        };

        if let Some(row) = &game_vector.audience
            && let Ok(at) = halves.mixed.binary_search_by_key(&i, |mixed| mixed.game)
        {
            let held_out_profile = mixed_profile.without(taste_game);
            halves.mixed[at].profile =
                held_out_profile.similarity(game_vector, &row.unit(), held_out_profile.norm());
        }
    }

    let affinities = halves.affinities();

    Some(candidates.iter().map(|&i| affinities[i]).collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{
        catalog::{Catalog, Freshness},
        config::{Config, RelevanceConfig},
        corrections::Corrections,
        creators::LikedCreators,
        currency::Currency,
        families::Families,
        game::{Game, GameTag, Price, Reviews},
        game_vector::game_vectors,
        ids::TagId,
        off_catalog::OffCatalogGames,
        region::Region,
        signals::{LibraryGame, Signals},
        timestamp::Timestamp,
        votes::{Vote, VoteKind, Votes},
    };

    fn game(id: u32, tags: &[u32]) -> Game {
        Game {
            id: AppId(id),
            name: format!("game {id}"),
            price: Price {
                original_cents: 999,
                discount: None,
            },
            reviews: Reviews {
                total: 5000,
                positive: 4500,
            },
            is_early_access: false,
            tags: tags
                .iter()
                .map(|&tag| GameTag {
                    id: TagId(tag),
                    weight: 1.0,
                })
                .collect(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    fn would_try() -> Vote {
        Vote::new(VoteKind::WouldTry, "2026-11-02")
    }

    fn library(hours: f64) -> Signals {
        Signals {
            read_at: Timestamp(0),
            library: vec![LibraryGame {
                id: AppId(1),
                total_hours: hours,
                last_played: None,
            }],
            borrowed: Vec::new(),
            recent: Vec::new(),
            wishlist: Vec::new(),
            followed: Vec::new(),
        }
    }

    fn scores(
        games: Vec<Game>,
        signals: &Signals,
        votes: &Votes,
        config: &Config,
        candidates: &[u32],
        quality_weight: f64,
    ) -> HashMap<AppId, f64> {
        let catalog = Catalog::new(
            games,
            BTreeMap::new(),
            BTreeMap::from([(TagId(1), 1.0), (TagId(2), 1.0), (TagId(3), 1.0)]),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        let vectors = game_vectors(&catalog);

        best_matches(
            &SearchInputs {
                catalog: &catalog,
                game_vectors: &vectors,
                signals,
                votes,
                corrections: &Corrections::default(),
                families: &Families::default(),
                off_catalog: &OffCatalogGames::new(),
                config,
            },
            candidates.iter().map(|&id| AppId(id)),
            quality_weight,
        )
    }

    // What Votes asks: its voted games, with the quality weight of the config.
    fn matches_of(games: Vec<Game>, votes: &Votes) -> HashMap<AppId, f64> {
        let config = Config::default();
        let voted: Vec<u32> = votes.keys().map(|id| id.0).collect();
        scores(
            games,
            &library(20.0),
            votes,
            &config,
            &voted,
            config.relevance.quality_weight,
        )
    }

    #[test]
    fn a_would_try_scores_nothing_from_its_own_tags() {
        let votes = Votes::from([(AppId(10), would_try()), (AppId(11), would_try())]);

        let matches = matches_of(
            vec![
                game(1, &[1]),
                game(2, &[2]),
                game(10, &[3]),
                game(11, &[1, 2]),
            ],
            &votes,
        );

        assert_eq!(matches[&AppId(10)], 0.0);
        assert!(matches[&AppId(11)] > 0.0);
    }

    #[test]
    fn a_would_try_closer_to_the_taste_comes_first() {
        let votes = Votes::from([(AppId(10), would_try()), (AppId(11), would_try())]);

        let matches = matches_of(
            vec![
                game(1, &[1]),
                game(2, &[3]),
                game(10, &[1]),
                game(11, &[1, 2]),
            ],
            &votes,
        );

        assert!(matches[&AppId(10)] > matches[&AppId(11)]);
    }

    #[test]
    fn a_voted_game_out_of_the_catalog_has_no_score() {
        let votes = Votes::from([(AppId(10), would_try()), (AppId(99), would_try())]);

        let matches = matches_of(vec![game(1, &[1]), game(10, &[1])], &votes);

        assert!(matches.contains_key(&AppId(10)));
        assert!(!matches.contains_key(&AppId(99)));
    }

    fn reviewed(id: u32, tags: &[u32], positive: u32) -> Game {
        Game {
            reviews: Reviews {
                total: 5000,
                positive,
            },
            ..game(id, tags)
        }
    }

    #[test]
    fn with_no_quality_weight_the_quality_changes_nothing() {
        let games = vec![
            game(1, &[1]),
            reviewed(10, &[1, 2], 4900),
            reviewed(11, &[1, 2], 2600),
        ];
        let config = Config::default();
        let play = scores(
            games.clone(),
            &library(20.0),
            &Votes::new(),
            &config,
            &[10, 11],
            0.0,
        );
        let buy = scores(
            games,
            &library(20.0),
            &Votes::new(),
            &config,
            &[10, 11],
            config.relevance.quality_weight,
        );

        assert!(play[&AppId(10)] > 0.0);
        assert_eq!(play[&AppId(10)], play[&AppId(11)]);
        assert!(buy[&AppId(10)] > buy[&AppId(11)]);
    }

    #[test]
    fn a_wished_game_scores_as_if_it_were_not_wished() {
        let games = vec![game(1, &[1]), game(2, &[2]), game(10, &[3])];
        let config = Config::default();
        let wished = Signals {
            wishlist: vec![AppId(10)],
            ..library(20.0)
        };
        let score = |signals: &Signals| {
            scores(
                games.clone(),
                signals,
                &Votes::new(),
                &config,
                &[10],
                config.relevance.quality_weight,
            )[&AppId(10)]
        };

        assert!(config.signals.wishlist_hours > 0.0);
        assert_eq!(score(&wished), score(&library(20.0)));
    }

    #[test]
    fn a_game_without_a_vector_has_no_score() {
        let config = Config::default();
        let matches = scores(
            vec![game(1, &[1]), game(10, &[1])],
            &library(20.0),
            &Votes::new(),
            &config,
            &[10, 99],
            0.0,
        );

        assert!(matches.contains_key(&AppId(10)));
        assert!(!matches.contains_key(&AppId(99)));
    }

    #[test]
    fn with_an_audience_a_game_of_the_taste_is_scored_without_itself() {
        use std::sync::Arc;

        use crate::{
            affinity::halves,
            audience::{Audience, AudienceRow},
            taste::{Taste, TasteGame},
        };

        // Game 4 has no audience
        let table = Arc::new(
            Audience::new(
                20261212,
                2,
                [1, 2, 3, 5].map(AppId).to_vec(),
                vec![1.0, 0.5, -0.5, 1.0, 0.8, 0.1, 1.0, 1.0],
            )
            .unwrap(),
        );
        let games = [
            game(1, &[1]),
            game(2, &[1, 2]),
            game(3, &[2, 3]),
            game(4, &[1, 3]),
            game(5, &[3]),
        ];
        let catalog = Catalog::new(
            games.to_vec(),
            BTreeMap::new(),
            BTreeMap::from([(TagId(1), 1.0), (TagId(2), 2.0), (TagId(3), 1.5)]),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        )
        .with_audience(Arc::clone(&table));
        let vectors = game_vectors(&catalog);
        let taste = Taste {
            games: vectors[..4]
                .iter()
                .map(|vector| TasteGame {
                    id: vector.id,
                    weight: f64::from(vector.id.0),
                    tag_vector: vector.tag_vector.clone(),
                    audience: AudienceRow::new(&table, vector.id),
                })
                .collect(),
        };

        for i in 0..5 {
            // Only the halves of the candidate leave it out, not the scales of the others
            let mut expected = halves(&vectors, &taste).unwrap();
            let rest = halves(&vectors, &taste.without(vectors[i].id)).unwrap();
            expected.profile[i] = rest.profile[i];
            expected.references[i] = rest.references[i];
            for (mixed, rest) in expected.mixed.iter_mut().zip(&rest.mixed) {
                if mixed.game == i {
                    *mixed = *rest;
                }
            }

            let affinity = held_out_affinities(&vectors, &taste, &[i]).unwrap()[0];
            assert!((affinity - expected.affinities()[i]).abs() < 1e-12);
        }
    }

    #[test]
    fn a_voted_candidate_gets_the_held_out_parere_and_the_others_the_usual_one() {
        // Twelve Would try with tag 1 and twelve Not for me with tag 2: a Parere in every fold
        let mut games = vec![game(1, &[1, 2, 3])];
        let mut votes = Votes::new();
        for id in 20..32 {
            games.push(game(id, &[1]));
            votes.insert(AppId(id), would_try());
        }
        for id in 40..52 {
            games.push(game(id, &[2]));
            votes.insert(AppId(id), Vote::new(VoteKind::NotForMe, "2026-11-02"));
        }
        games.push(game(10, &[1, 3]));
        let with_votes = Config::default();
        let without_votes = Config {
            relevance: RelevanceConfig {
                votes_weight: 0.0,
                ..with_votes.relevance
            },
            ..Config::default()
        };
        let ratio = |id: u32| {
            let score = |config: &Config| {
                scores(
                    games.clone(),
                    &library(20.0),
                    &votes,
                    config,
                    &[10, 20],
                    0.0,
                )[&AppId(id)]
            };
            score(&with_votes) / score(&without_votes)
        };
        let catalog = Catalog::new(
            games.clone(),
            BTreeMap::new(),
            BTreeMap::from([(TagId(1), 1.0), (TagId(2), 1.0), (TagId(3), 1.0)]),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        let liked = LikedCreators::default();
        let model = opinion_model(&votes, &catalog, &liked).unwrap();
        let held_out = held_out_opinions(&votes, &catalog, &liked);
        let weight = with_votes.relevance.votes_weight;

        let unvoted = (weight * model.opinion(catalog.game(AppId(10)).unwrap())).exp();
        let voted = (weight * held_out[&AppId(20)]).exp();
        assert!((ratio(10) - unvoted).abs() < 1e-9);
        assert!((ratio(20) - voted).abs() < 1e-9);
        assert_ne!(
            held_out[&AppId(20)],
            model.opinion(catalog.game(AppId(20)).unwrap())
        );
    }
}
