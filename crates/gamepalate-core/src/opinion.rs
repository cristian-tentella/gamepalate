use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use rayon::prelude::*;

use crate::{
    audience::Audience,
    catalog::Catalog,
    creators::LikedCreators,
    game::Game,
    ids::{AppId, TagId},
    votes::Votes,
};

const MIN_TAG_GAMES: usize = 8;
pub const MIN_LABELS: usize = 10;
const STEPS: usize = 400;
const LEARNING_RATE: f64 = 0.5;
const L2: f64 = 0.1;
const FOLDS: usize = 10;
// The made-up games, as the whole audience table is on average, added to the voted ones when the
// audience columns are put on one scale: with few voted games in the table, theirs is too narrow.
const PRIOR_GAMES: f64 = 30.0;

#[derive(Debug, Clone)]
struct TrainingRow<'a> {
    game: &'a Game,
    label: f64,
}

#[derive(Debug, Clone)]
pub struct Standardization {
    pub means: Vec<f64>,
    pub deviations: Vec<f64>,
}

// The audience numbers as extra columns after the tags. A game that is not in the table gets
// `fill`, the mean of the voted games that are and of the made-up ones: it is also the center
// of the column, so its standardized terms are 0.
#[derive(Debug, Clone)]
struct AudienceColumns {
    audience: Arc<Audience>,
    fill: Vec<f64>,
}

#[derive(Debug, Clone)]
pub struct OpinionModel {
    pub tags: Vec<TagId>,
    pub liked: LikedCreators,
    audience: Option<AudienceColumns>,
    pub standardization: Standardization,
    pub weights: Vec<f64>,
}

impl OpinionModel {
    pub fn opinion(&self, game: &Game) -> f64 {
        self.opinion_with(game, &mut Vec::new())
    }

    // The terms of the standardized row times the weights, place by place, with 0 where the
    // game has no feature: the sum of the dense row, in its order, without writing it.
    fn opinion_with(&self, game: &Game, features: &mut Vec<(usize, f64)>) -> f64 {
        features_into(game, &self.tags, &self.liked, features);
        let Standardization { means, deviations } = &self.standardization;
        let split = columns(&self.tags);
        let mut present = features.iter().peekable();

        let numbers = self
            .audience
            .as_ref()
            .map(|columns| (columns.audience.get(game.id), &columns.fill));
        let audience = (split..means.len()).map(|j| {
            let x = numbers.map_or(0.0, |(numbers, fill)| {
                numbers.map_or(fill[j - split], |numbers| f64::from(numbers[j - split]))
            });
            (x - means[j]) / deviations[j] * self.weights[j]
        });

        means[..split]
            .iter()
            .zip(&deviations[..split])
            .zip(&self.weights[..split])
            .enumerate()
            .map(|(j, ((mean, deviation), w))| {
                let x = present
                    .next_if(|&&(place, _)| place == j)
                    .map_or(0.0, |&(_, x)| x);
                (x - mean) / deviation * w
            })
            .chain(audience)
            .sum()
    }
}

fn training_rows<'a>(votes: &Votes, catalog: &'a Catalog) -> Vec<TrainingRow<'a>> {
    votes
        .iter()
        .filter_map(|(id, vote)| {
            let label = vote.kind.label()?;
            let game = catalog.game(*id)?;
            Some(TrainingRow { game, label })
        })
        .collect()
}

fn used_tags(training_rows: &[TrainingRow]) -> Vec<TagId> {
    let mut seen: BTreeMap<TagId, usize> = BTreeMap::new();

    for row in training_rows {
        for tag in &row.game.tags {
            *seen.entry(tag.id).or_insert(0) += 1;
        }
    }

    seen.into_iter()
        .filter(|&(_, count)| count >= MIN_TAG_GAMES)
        .map(|(id, _)| id)
        .collect()
}

fn columns(tag_ids: &[TagId]) -> usize {
    5 + tag_ids.len()
}

fn audience_columns(
    training_rows: &[TrainingRow],
    audience: &Arc<Audience>,
) -> Option<AudienceColumns> {
    let present: Vec<&[f32]> = training_rows
        .iter()
        .filter_map(|row| audience.get(row.game.id))
        .collect();
    if present.is_empty() {
        return None;
    }
    let fill = (0..audience.columns())
        .map(|c| {
            let sum = present.iter().map(|row| f64::from(row[c])).sum::<f64>();
            (sum + PRIOR_GAMES * audience.means()[c]) / (present.len() as f64 + PRIOR_GAMES)
        })
        .collect();

    Some(AudienceColumns {
        audience: Arc::clone(audience),
        fill,
    })
}

// The audience columns of the training rows, written out one row after the other: they are
// all there, so they stay out of the pairs.
fn audience_matrix(training_rows: &[TrainingRow], columns: &AudienceColumns) -> Vec<f64> {
    let mut matrix = Vec::with_capacity(training_rows.len() * columns.fill.len());
    for row in training_rows {
        match columns.audience.get(row.game.id) {
            Some(numbers) => matrix.extend(numbers.iter().map(|&x| f64::from(x))),
            None => matrix.extend(&columns.fill),
        }
    }
    matrix
}

// The features of a game without its zeros, as (place, value) in the order of the places:
// a game has few of the tags.
fn features(game: &Game, tag_ids: &[TagId], liked: &LikedCreators) -> Vec<(usize, f64)> {
    let mut features = Vec::new();
    features_into(game, tag_ids, liked, &mut features);
    features
}

fn features_into(
    game: &Game,
    tag_ids: &[TagId],
    liked: &LikedCreators,
    features: &mut Vec<(usize, f64)>,
) {
    let positive_share = game.reviews.positive_share().unwrap_or(0.0);
    let first = [
        (1.0 + game.reviews.total as f64).log10(),
        positive_share,
        (1.0 + game.price.original_cents as f64).log10(),
        if liked.has_liked_developer(game) {
            1.0
        } else {
            0.0
        },
        if liked.has_liked_franchise(game) {
            1.0
        } else {
            0.0
        },
    ];

    features.clear();
    features.extend(first.into_iter().enumerate().filter(|&(_, x)| x != 0.0));
    let tags_start = features.len();
    // From the last tag back, so a repeated tag keeps its last weight, even a 0
    for tag in game.tags.iter().rev() {
        if let Ok(i) = tag_ids.binary_search(&tag.id)
            && !features[tags_start..]
                .iter()
                .any(|&(place, _)| place == 5 + i)
        {
            features.push((5 + i, tag.weight));
        }
    }
    features.retain(|&(_, x)| x != 0.0);
    features[tags_start..].sort_unstable_by_key(|&(place, _)| place);
}

// The sums of the dense rows, in their order: the zeros add nothing to the means, but every
// row gives its (x - mean)² to every deviation, with x = 0 where it has no feature.
fn standardization(rows: &[Vec<(usize, f64)>], columns: usize) -> Standardization {
    let n = rows.len() as f64;

    let mut sums = vec![0.0; columns];
    for row in rows {
        for &(j, x) in row {
            sums[j] += x;
        }
    }
    let means: Vec<f64> = sums.iter().map(|sum| sum / n).collect();

    let mut squares = vec![0.0; columns];
    for row in rows {
        let mut present = row.iter().peekable();
        for (j, (square, mean)) in squares.iter_mut().zip(&means).enumerate() {
            let x = present
                .next_if(|&&(place, _)| place == j)
                .map_or(0.0, |&(_, x)| x);
            *square += (x - mean).powi(2);
        }
    }
    let deviations = squares
        .iter()
        .map(|square| {
            let deviation = (square / n).sqrt();
            if deviation == 0.0 { 1.0 } else { deviation }
        })
        .collect();

    Standardization { means, deviations }
}

// The same for the audience columns, around `fill` and with the made-up games. A deviation within
// the rounding of the f32 of the table counts as none: dividing by it would blow up the games out
// of the votes.
fn audience_standardization(
    matrix: &[f64],
    columns: &AudienceColumns,
    standardization: &mut Standardization,
) {
    let means = &columns.fill;
    let n = (matrix.len() / means.len()) as f64;
    let mut squares: Vec<f64> = vec![0.0; means.len()];
    for row in matrix.chunks_exact(means.len()) {
        for ((square, mean), x) in squares.iter_mut().zip(means).zip(row) {
            *square += (x - mean).powi(2);
        }
    }
    let variances = columns.audience.variances();
    let deviations = squares
        .iter()
        .zip(means)
        .zip(variances)
        .map(|((square, mean), variance)| {
            let deviation = ((square + PRIOR_GAMES * variance) / (n + PRIOR_GAMES)).sqrt();
            if deviation <= mean.abs() * f64::from(f32::EPSILON) {
                1.0
            } else {
                deviation
            }
        });
    standardization.deviations.extend(deviations);
    standardization.means.extend(means);
}

fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

// Gradient descent on the standardized features, (x - mean) / deviation, without
// writing them: on sparse rows each step only touches the features a game has.
fn train(
    rows: &[Vec<(usize, f64)>],
    matrix: &[f64],
    width: usize,
    standardization: &Standardization,
    labels: &[f64],
) -> Vec<f64> {
    let Standardization { means, deviations } = standardization;
    let mut w: Vec<f64> = vec![0.0; means.len()];
    let mut b: f64 = 0.0;
    let n = rows.len() as f64;

    for _ in 0..STEPS {
        let scaled: Vec<f64> = w.iter().zip(deviations).map(|(w, d)| w / d).collect();
        let offset = b - dot(means, &scaled);
        let mut sums = vec![0.0; w.len()];
        let mut grad_b = 0.0;
        let split = w.len() - width;
        let (scaled_pairs, scaled_audience) = scaled.split_at(split);
        let (sums_pairs, sums_audience) = sums.split_at_mut(split);

        for (i, (row, label)) in rows.iter().zip(labels).enumerate() {
            let audience = &matrix[i * width..(i + 1) * width];
            let score = offset
                + row
                    .iter()
                    .map(|&(j, x)| x * scaled_pairs[j])
                    .chain(audience.iter().zip(scaled_audience).map(|(x, s)| x * s))
                    .sum::<f64>();
            let error = sigmoid(score) - label;

            for &(j, x) in row {
                sums_pairs[j] += error * x;
            }
            for (sum, x) in sums_audience.iter_mut().zip(audience) {
                *sum += error * x;
            }
            grad_b += error;
        }

        for (j, w_j) in w.iter_mut().enumerate() {
            let grad_j = (sums[j] - means[j] * grad_b) / deviations[j];
            *w_j -= LEARNING_RATE * (grad_j / n + L2 * *w_j);
        }
        b -= LEARNING_RATE * grad_b / n;
    }

    w
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Labels {
    pub would_try: usize,
    pub not_for_me: usize,
}

impl Labels {
    pub fn enough(&self) -> bool {
        self.would_try >= MIN_LABELS && self.not_for_me >= MIN_LABELS
    }
}

pub fn labels(votes: &Votes, catalog: &Catalog) -> Labels {
    let training_rows = training_rows(votes, catalog);
    let would_try = training_rows.iter().filter(|row| row.label == 1.0).count();

    Labels {
        would_try,
        not_for_me: training_rows.len() - would_try,
    }
}

pub fn opinion_model(
    votes: &Votes,
    catalog: &Catalog,
    liked: &LikedCreators,
) -> Option<OpinionModel> {
    model(
        &training_rows(votes, catalog),
        liked,
        &catalog.shared_audience(),
    )
}

pub fn held_out_opinions(
    votes: &Votes,
    catalog: &Catalog,
    liked: &LikedCreators,
) -> HashMap<AppId, f64> {
    let training_rows = training_rows(votes, catalog);
    let audience = catalog.shared_audience();
    let Some(full_model) = model(&training_rows, liked, &audience) else {
        return HashMap::new();
    };

    let mut opinions: HashMap<AppId, f64> = votes
        .keys()
        .filter_map(|&id| catalog.game(id))
        .map(|game| (game.id, full_model.opinion(game)))
        .collect();

    let folds: Vec<Vec<(AppId, Option<f64>)>> = (0..FOLDS)
        .into_par_iter()
        .map(|fold| {
            let kept: Vec<TrainingRow> = training_rows
                .iter()
                .enumerate()
                .filter(|(i, _)| i % FOLDS != fold)
                .map(|(_, row)| row.clone())
                .collect();
            let fold_model = model(&kept, liked, &audience);

            training_rows
                .iter()
                .enumerate()
                .filter(|(i, _)| i % FOLDS == fold)
                .map(|(_, row)| {
                    (
                        row.game.id,
                        fold_model.as_ref().map(|model| model.opinion(row.game)),
                    )
                })
                .collect()
        })
        .collect();

    for (id, opinion) in folds.into_iter().flatten() {
        match opinion {
            Some(opinion) => opinions.insert(id, opinion),
            None => opinions.remove(&id),
        };
    }

    opinions
}

fn model(
    training_rows: &[TrainingRow],
    liked: &LikedCreators,
    audience: &Arc<Audience>,
) -> Option<OpinionModel> {
    let positive_labels = training_rows.iter().filter(|row| row.label == 1.0).count();
    let negative_labels = training_rows.len() - positive_labels;
    if positive_labels < MIN_LABELS || negative_labels < MIN_LABELS {
        return None;
    }

    let tags = used_tags(training_rows);
    let audience = audience_columns(training_rows, audience);
    let rows = training_rows
        .iter()
        .map(|row| features(row.game, &tags, liked))
        .collect::<Vec<_>>();
    let mut standardization = standardization(&rows, columns(&tags));
    let matrix = audience
        .as_ref()
        .map_or_else(Vec::new, |columns| audience_matrix(training_rows, columns));
    let width = audience.as_ref().map_or(0, |columns| columns.fill.len());
    if let Some(columns) = &audience {
        audience_standardization(&matrix, columns, &mut standardization);
    }
    let labels = training_rows
        .iter()
        .map(|row| row.label)
        .collect::<Vec<_>>();

    let weights = train(&rows, &matrix, width, &standardization, &labels);

    Some(OpinionModel {
        tags,
        liked: liked.clone(),
        audience,
        standardization,
        weights,
    })
}

pub fn opinions(opinion_model: &OpinionModel, catalog: &Catalog) -> Vec<f64> {
    catalog
        .games()
        .par_iter()
        .map_init(Vec::new, |features, game| {
            opinion_model.opinion_with(game, features)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::{
        catalog::Freshness,
        currency::Currency,
        game::{GameTag, Price, Reviews},
        ids::AppId,
        region::Region,
        timestamp::Timestamp,
        votes::{Vote, VoteKind},
    };

    fn game(id: u32) -> Game {
        Game {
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
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    fn vote(kind: VoteKind) -> Vote {
        Vote::new(kind, "2026-10-01")
    }

    #[test]
    fn the_labels_count_only_the_voted_games_of_the_catalog() {
        let catalog = Catalog::new(
            vec![game(1), game(2), game(3)],
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        let votes = Votes::from([
            (AppId(1), vote(VoteKind::WouldTry)),
            (AppId(2), vote(VoteKind::NotForMe)),
            (AppId(3), vote(VoteKind::Later)),
            (AppId(4), vote(VoteKind::WouldTry)),
        ]);

        let labels = labels(&votes, &catalog);

        assert_eq!(
            labels,
            Labels {
                would_try: 1,
                not_for_me: 1
            }
        );
        assert!(!labels.enough());
    }

    #[test]
    fn a_not_for_me_on_an_upcoming_game_teaches_the_opinion_only_once_it_is_out() {
        use crate::game::{ReleasePrecision, UpcomingGame};

        let freshness = Freshness {
            prices_updated_at: Timestamp(0),
            tags_updated_at: Timestamp(0),
            region: Region::ITALY,
        };
        let upcoming = UpcomingGame {
            id: AppId(5),
            name: "game 5".to_string(),
            price: None,
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
            release_precision: ReleasePrecision::None,
        };
        let votes = Votes::from([(AppId(5), vote(VoteKind::NotForMe))]);

        let before = Catalog::new(
            vec![game(1)],
            BTreeMap::new(),
            BTreeMap::new(),
            freshness,
            Currency::italian(),
        )
        .with_upcoming(vec![upcoming]);
        assert!(training_rows(&votes, &before).is_empty());

        let after = Catalog::new(
            vec![game(1), game(5)],
            BTreeMap::new(),
            BTreeMap::new(),
            freshness,
            Currency::italian(),
        );
        let rows = training_rows(&votes, &after);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, 0.0);
    }

    #[test]
    fn ten_labels_of_each_kind_are_enough() {
        let enough = |would_try, not_for_me| {
            Labels {
                would_try,
                not_for_me,
            }
            .enough()
        };

        assert!(enough(10, 10));
        assert!(!enough(10, 9));
        assert!(!enough(9, 30));
    }

    fn tagged_catalog(count: u32) -> Catalog {
        let games = (1..=count)
            .map(|id| Game {
                tags: vec![GameTag {
                    id: TagId(id % 3),
                    weight: 1.0,
                }],
                reviews: Reviews {
                    total: 100 * id,
                    positive: 90 * id - id % 7,
                },
                ..game(id)
            })
            .collect();

        Catalog::new(
            games,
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

    fn alternate_votes(count: u32) -> Votes {
        (1..=count)
            .map(|id| {
                let kind = if id % 2 == 0 || id % 3 == 0 {
                    VoteKind::WouldTry
                } else {
                    VoteKind::NotForMe
                };
                (AppId(id), vote(kind))
            })
            .collect()
    }

    #[test]
    fn a_held_out_opinion_does_not_depend_on_the_vote_of_its_game() {
        let catalog = tagged_catalog(40);
        let votes = alternate_votes(40);
        let mut changed = votes.clone();
        changed.insert(AppId(12), vote(VoteKind::NotForMe));

        let before = held_out_opinions(&votes, &catalog, &LikedCreators::default());
        let after = held_out_opinions(&changed, &catalog, &LikedCreators::default());

        assert_eq!(before.len(), 40);
        assert_eq!(before[&AppId(12)], after[&AppId(12)]);
        assert_ne!(before[&AppId(13)], after[&AppId(13)]);
    }

    #[test]
    fn the_held_out_opinions_are_the_same_at_every_call() {
        let catalog = tagged_catalog(40);
        let votes = alternate_votes(40);

        assert_eq!(
            held_out_opinions(&votes, &catalog, &LikedCreators::default()),
            held_out_opinions(&votes, &catalog, &LikedCreators::default())
        );
    }

    #[test]
    fn a_vote_that_is_not_a_label_takes_the_opinion_of_the_whole_model() {
        let catalog = tagged_catalog(41);
        let mut votes = alternate_votes(40);
        votes.insert(AppId(41), vote(VoteKind::Later));

        let opinions = held_out_opinions(&votes, &catalog, &LikedCreators::default());
        let model = opinion_model(&votes, &catalog, &LikedCreators::default()).unwrap();

        assert_eq!(
            opinions[&AppId(41)],
            model.opinion(catalog.game(AppId(41)).unwrap())
        );
    }

    fn liked_developer(name: &str, games: &[u32]) -> LikedCreators {
        LikedCreators {
            games: games.iter().map(|&id| AppId(id)).collect(),
            developers: BTreeMap::from([(name.to_string(), games.len())]),
            franchises: BTreeMap::new(),
        }
    }

    #[test]
    fn a_new_game_of_a_liked_developer_gets_a_higher_opinion() {
        let developer = |id: u32| {
            if id <= 18 || id == 39 || id == 50 {
                "Liked Studio"
            } else {
                "Other Studio"
            }
        };
        let games = (1..=51)
            .map(|id| Game {
                tags: vec![GameTag {
                    id: TagId(1),
                    weight: 1.0,
                }],
                developers: vec![developer(id).to_string()],
                ..game(id)
            })
            .collect();
        let catalog = Catalog::new(
            games,
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        let votes: Votes = (1..=40)
            .map(|id| {
                let kind = if id <= 20 {
                    VoteKind::WouldTry
                } else {
                    VoteKind::NotForMe
                };
                (AppId(id), vote(kind))
            })
            .collect();

        let model =
            opinion_model(&votes, &catalog, &liked_developer("liked studio", &[100])).unwrap();
        let opinion = |id| model.opinion(catalog.game(AppId(id)).unwrap());

        assert!(model.weights[3] > 0.0);
        assert!(opinion(50) > opinion(51));
    }

    #[test]
    fn without_signals_the_opinion_is_the_one_without_the_creator_features() {
        let tagged = tagged_catalog(41);
        let games = tagged
            .games()
            .iter()
            .map(|game| Game {
                developers: vec![format!("studio {}", game.id.0 % 4)],
                franchises: vec![format!("saga {}", game.id.0 % 5)],
                ..game.clone()
            })
            .collect();
        let catalog = Catalog::new(
            games,
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        let votes = alternate_votes(40);
        let liked = LikedCreators::default();

        let model = opinion_model(&votes, &catalog, &liked).unwrap();

        let rows = training_rows(&votes, &catalog);
        let without_creators = |game: &Game| {
            let mut features = features(game, &model.tags, &liked, None);
            features.drain(3..5);
            features
        };
        let old_features: Vec<Vec<f64>> =
            rows.iter().map(|row| without_creators(row.game)).collect();
        let old_standardization = standardization(&old_features);
        let old_weights = train(
            &old_features
                .iter()
                .map(|features| sparse(features))
                .collect::<Vec<_>>(),
            &[],
            0,
            &old_standardization,
            &rows.iter().map(|row| row.label).collect::<Vec<_>>(),
        );

        assert_eq!(&model.weights[3..5], &[0.0, 0.0]);
        for game in catalog.games() {
            let old_opinion = dot(
                &old_standardization.apply(&without_creators(game)),
                &old_weights,
            );
            assert!((model.opinion(game) - old_opinion).abs() < 1e-12);
        }
    }

    // The features as they were, every place written out, and what read them: the reference
    // for the opinion on pairs
    fn features(
        game: &Game,
        tag_ids: &[TagId],
        liked: &LikedCreators,
        audience: Option<&AudienceColumns>,
    ) -> Vec<f64> {
        let positive_share = game.reviews.positive_share().unwrap_or(0.0);

        let mut features = vec![0.0; 5 + tag_ids.len()];
        features[0] = (1.0 + game.reviews.total as f64).log10();
        features[1] = positive_share;
        features[2] = (1.0 + game.price.original_cents as f64).log10();
        if liked.has_liked_developer(game) {
            features[3] = 1.0;
        }
        if liked.has_liked_franchise(game) {
            features[4] = 1.0;
        }

        for tag in &game.tags {
            if let Ok(i) = tag_ids.binary_search(&tag.id) {
                features[5 + i] = tag.weight;
            }
        }

        if let Some(AudienceColumns { audience, fill }) = audience {
            match audience.get(game.id) {
                Some(numbers) => features.extend(numbers.iter().map(|&x| f64::from(x))),
                None => features.extend(fill),
            }
        }

        features
    }

    fn standardization(features: &[Vec<f64>]) -> Standardization {
        let mut means: Vec<f64> = Vec::new();
        let mut deviations: Vec<f64> = Vec::new();

        let n = features.len() as f64;

        for j in 0..features[0].len() {
            let mean = features.iter().map(|row| row[j]).sum::<f64>() / n;
            means.push(mean);

            let deviation = (features
                .iter()
                .map(|row| (row[j] - mean).powi(2))
                .sum::<f64>()
                / n)
                .sqrt();
            deviations.push(if deviation == 0.0 { 1.0 } else { deviation });
        }

        Standardization { means, deviations }
    }

    // The scale of the audience columns, a column at a time from the table: what the voted games
    // in it give, and PRIOR_GAMES games with the mean and the variance of the whole table
    fn audience_scale(training_rows: &[TrainingRow], audience: &Audience) -> Standardization {
        let (mut means, mut deviations) = (Vec::new(), Vec::new());
        for c in 0..audience.columns() {
            let voted: Vec<f64> = training_rows
                .iter()
                .filter_map(|row| audience.get(row.game.id))
                .map(|row| f64::from(row[c]))
                .collect();
            let all: Vec<f64> = audience
                .ids()
                .iter()
                .map(|&id| f64::from(audience.get(id).unwrap()[c]))
                .collect();
            let table_mean = all.iter().sum::<f64>() / all.len() as f64;
            let table_variance =
                all.iter().map(|x| (x - table_mean).powi(2)).sum::<f64>() / all.len() as f64;

            let center = (voted.iter().sum::<f64>() + PRIOR_GAMES * table_mean)
                / (voted.len() as f64 + PRIOR_GAMES);
            let squares = voted.iter().map(|x| (x - center).powi(2)).sum::<f64>();
            let variance = (squares + PRIOR_GAMES * table_variance)
                / (training_rows.len() as f64 + PRIOR_GAMES);
            means.push(center);
            deviations.push(variance.sqrt());
        }

        Standardization { means, deviations }
    }

    fn sparse(features: &[f64]) -> Vec<(usize, f64)> {
        features
            .iter()
            .enumerate()
            .filter(|&(_, &x)| x != 0.0)
            .map(|(j, &x)| (j, x))
            .collect()
    }

    impl Standardization {
        fn apply(&self, features: &[f64]) -> Vec<f64> {
            features
                .iter()
                .zip(&self.means)
                .zip(&self.deviations)
                .map(|((x, mean), deviation)| (x - mean) / deviation)
                .collect()
        }
    }

    fn dense_model(
        training_rows: &[TrainingRow],
        liked: &LikedCreators,
        audience: &Arc<Audience>,
    ) -> Option<OpinionModel> {
        let positive_labels = training_rows.iter().filter(|row| row.label == 1.0).count();
        if positive_labels < MIN_LABELS || training_rows.len() - positive_labels < MIN_LABELS {
            return None;
        }
        let tags = used_tags(training_rows);
        let audience = audience_columns(training_rows, audience);
        let features: Vec<Vec<f64>> = training_rows
            .iter()
            .map(|row| features(row.game, &tags, liked, audience.as_ref()))
            .collect();
        let mut standardization = standardization(&features);
        if let Some(AudienceColumns { audience, .. }) = &audience {
            let scale = audience_scale(training_rows, audience);
            let first = 5 + tags.len();
            standardization.means.splice(first.., scale.means);
            standardization.deviations.splice(first.., scale.deviations);
        }
        let labels: Vec<f64> = training_rows.iter().map(|row| row.label).collect();
        let width = audience.as_ref().map_or(0, |columns| columns.fill.len());
        let matrix = features
            .iter()
            .flat_map(|row| &row[5 + tags.len()..])
            .copied()
            .collect::<Vec<_>>();
        let rows: Vec<_> = features
            .iter()
            .map(|row| sparse(&row[..5 + tags.len()]))
            .collect();
        let weights = train(&rows, &matrix, width, &standardization, &labels);

        Some(OpinionModel {
            tags,
            liked: liked.clone(),
            audience,
            standardization,
            weights,
        })
    }

    fn dense_opinion(model: &OpinionModel, game: &Game) -> f64 {
        let features = features(game, &model.tags, &model.liked, model.audience.as_ref());
        dot(&model.standardization.apply(&features), &model.weights)
    }

    fn dense_held_out_opinions(
        votes: &Votes,
        catalog: &Catalog,
        liked: &LikedCreators,
    ) -> HashMap<AppId, f64> {
        let training_rows = training_rows(votes, catalog);
        let audience = catalog.shared_audience();
        let Some(full_model) = dense_model(&training_rows, liked, &audience) else {
            return HashMap::new();
        };
        let mut opinions: HashMap<AppId, f64> = votes
            .keys()
            .filter_map(|&id| catalog.game(id))
            .map(|game| (game.id, dense_opinion(&full_model, game)))
            .collect();
        for fold in 0..FOLDS {
            let kept: Vec<TrainingRow> = training_rows
                .iter()
                .enumerate()
                .filter(|(i, _)| i % FOLDS != fold)
                .map(|(_, row)| row.clone())
                .collect();
            let fold_model = dense_model(&kept, liked, &audience);
            for (_, row) in training_rows
                .iter()
                .enumerate()
                .filter(|(i, _)| i % FOLDS == fold)
            {
                match &fold_model {
                    Some(model) => opinions.insert(row.game.id, dense_opinion(model, row.game)),
                    None => opinions.remove(&row.game.id),
                };
            }
        }
        opinions
    }

    fn bits(values: &[f64]) -> Vec<u64> {
        values.iter().map(|x| x.to_bits()).collect()
    }

    fn bits_by_id(opinions: &HashMap<AppId, f64>) -> BTreeMap<AppId, u64> {
        opinions.iter().map(|(id, x)| (*id, x.to_bits())).collect()
    }

    // Zeros in the first five places, tags out of order, a repeated tag (once with a last
    // weight of 0), tags of fewer than MIN_TAG_GAMES games, liked developers and franchises,
    // and games out of the training without any used tag
    fn uneven_catalog() -> Catalog {
        let tag = |id: u32, weight: f64| GameTag {
            id: TagId(id),
            weight,
        };
        let games = (1..=50)
            .map(|id| {
                let mut tags = vec![
                    tag(9, f64::from(id % 7) / 7.0 + 0.1),
                    tag(
                        2,
                        if id % 6 == 0 {
                            0.0
                        } else {
                            1.0 / f64::from(id)
                        },
                    ),
                ];
                if id % 4 == 0 {
                    tags.push(tag(5, 0.3));
                }
                if id % 5 == 0 {
                    tags.push(tag(9, 0.77));
                }
                if id % 10 == 0 {
                    tags.push(tag(2, 0.0));
                }
                tags.push(tag(100 + id, 0.5));
                if id == 45 {
                    tags.clear();
                }
                if id == 46 {
                    tags = vec![tag(300, 1.0)];
                }
                Game {
                    tags,
                    reviews: if id % 8 == 0 {
                        Reviews {
                            total: 0,
                            positive: 0,
                        }
                    } else {
                        Reviews {
                            total: 37 * id,
                            positive: 30 * id - id % 11,
                        }
                    },
                    price: Price {
                        original_cents: if id % 9 == 0 { 0 } else { 499 + 100 * id },
                        discount: None,
                    },
                    developers: vec![
                        if id % 3 == 0 { "Liked Studio" } else { "Other" }.to_string(),
                    ],
                    franchises: if id % 4 == 1 {
                        vec!["Liked Saga".to_string()]
                    } else {
                        Vec::new()
                    },
                    ..game(id)
                }
            })
            .collect();

        Catalog::new(
            games,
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

    fn liked_creators() -> LikedCreators {
        LikedCreators {
            games: [AppId(1000)].into_iter().collect(),
            developers: BTreeMap::from([("liked studio".to_string(), 3)]),
            franchises: BTreeMap::from([("liked saga".to_string(), 3)]),
        }
    }

    #[test]
    fn the_features_on_pairs_are_the_dense_ones_without_zeros() {
        let catalog = uneven_catalog();
        let liked = liked_creators();
        let tags = used_tags(&training_rows(&alternate_votes(40), &catalog));

        for game in catalog.games() {
            assert_eq!(
                super::features(game, &tags, &liked),
                sparse(&features(game, &tags, &liked, None)),
                "{:?}",
                game.id
            );
        }
        assert!(tags.contains(&TagId(2)) && tags.contains(&TagId(5)) && tags.contains(&TagId(9)));
        assert!(!tags.contains(&TagId(101)));
    }

    #[test]
    fn the_opinion_on_pairs_is_the_dense_one_to_the_bit() {
        let catalog = uneven_catalog();
        let votes = alternate_votes(40);

        for liked in [liked_creators(), LikedCreators::default()] {
            let model = opinion_model(&votes, &catalog, &liked).unwrap();
            let dense = dense_model(
                &training_rows(&votes, &catalog),
                &liked,
                &catalog.shared_audience(),
            )
            .unwrap();

            assert_eq!(
                bits(&model.standardization.means),
                bits(&dense.standardization.means)
            );
            assert_eq!(
                bits(&model.standardization.deviations),
                bits(&dense.standardization.deviations)
            );
            assert_eq!(bits(&model.weights), bits(&dense.weights));
            let dense_opinions: Vec<f64> = catalog
                .games()
                .iter()
                .map(|game| dense_opinion(&dense, game))
                .collect();
            assert_eq!(bits(&opinions(&model, &catalog)), bits(&dense_opinions));
            for game in catalog.games() {
                assert_eq!(
                    model.opinion(game).to_bits(),
                    dense_opinion(&dense, game).to_bits()
                );
            }
        }
    }

    #[test]
    fn the_held_out_opinions_on_pairs_are_the_dense_ones_to_the_bit() {
        let catalog = uneven_catalog();
        let mut votes = alternate_votes(40);
        votes.insert(AppId(45), vote(VoteKind::Later));
        votes.insert(AppId(46), vote(VoteKind::Later));
        let liked = liked_creators();

        let opinions = held_out_opinions(&votes, &catalog, &liked);

        assert_eq!(opinions.len(), 42);
        assert_eq!(
            bits_by_id(&opinions),
            bits_by_id(&dense_held_out_opinions(&votes, &catalog, &liked))
        );
    }

    #[test]
    fn with_too_few_labels_in_a_fold_the_held_out_opinions_are_still_the_dense_ones() {
        let catalog = uneven_catalog();
        let votes: Votes = (1..=22)
            .map(|id| {
                let kind = if id <= 11 {
                    VoteKind::WouldTry
                } else {
                    VoteKind::NotForMe
                };
                (AppId(id), vote(kind))
            })
            .collect();
        let liked = liked_creators();

        let opinions = held_out_opinions(&votes, &catalog, &liked);

        assert_eq!(opinions.len(), 22 - 6);
        assert_eq!(
            bits_by_id(&opinions),
            bits_by_id(&dense_held_out_opinions(&votes, &catalog, &liked))
        );
    }

    // The training as it was, on the standardized rows written out
    fn dense_train(rows: &[Vec<f64>], labels: &[f64]) -> Vec<f64> {
        let mut w = vec![0.0; rows[0].len()];
        let mut b = 0.0;
        let n = rows.len() as f64;
        for _ in 0..STEPS {
            let mut grad = vec![0.0; w.len()];
            let mut grad_b = 0.0;
            for (row, label) in rows.iter().zip(labels) {
                let error = sigmoid(b + dot(row, &w)) - label;
                for (g, z) in grad.iter_mut().zip(row) {
                    *g += error * z;
                }
                grad_b += error;
            }
            for (w_j, grad_j) in w.iter_mut().zip(&grad) {
                *w_j -= LEARNING_RATE * (grad_j / n + L2 * *w_j);
            }
            b -= LEARNING_RATE * grad_b / n;
        }
        w
    }

    #[test]
    fn the_sparse_training_gives_the_weights_of_the_standardized_rows() {
        let catalog = tagged_catalog(41);
        let votes = alternate_votes(40);
        let liked = LikedCreators::default();
        let rows = training_rows(&votes, &catalog);
        let tags = used_tags(&rows);
        let features: Vec<Vec<f64>> = rows
            .iter()
            .map(|row| features(row.game, &tags, &liked, None))
            .collect();
        let standardization = standardization(&features);
        let labels: Vec<f64> = rows.iter().map(|row| row.label).collect();

        let sparse_weights = train(
            &features.iter().map(|row| sparse(row)).collect::<Vec<_>>(),
            &[],
            0,
            &standardization,
            &labels,
        );
        let dense_weights = dense_train(
            &features
                .iter()
                .map(|row| standardization.apply(row))
                .collect::<Vec<_>>(),
            &labels,
        );

        assert!(features.iter().flatten().any(|&x| x == 0.0));
        for (sparse, dense) in sparse_weights.iter().zip(&dense_weights) {
            assert!((sparse - dense).abs() < 1e-12);
        }
    }

    // Three numbers per game, with zeros, for the games of uneven_catalog but every fifth one
    fn with_audience(catalog: Catalog) -> Catalog {
        let ids: Vec<AppId> = (1..=50).filter(|id| id % 5 != 0).map(AppId).collect();
        let values = ids
            .iter()
            .flat_map(|id| {
                let n = id.0 as f32;
                [
                    (n * 0.37).sin(),
                    if id.0 % 3 == 0 { 0.0 } else { n / 50.0 },
                    (n * 1.3).cos() * 0.5,
                ]
            })
            .collect();
        let audience = Audience::new(20261212, 3, ids, values).unwrap();

        catalog.with_audience(Arc::new(audience))
    }

    #[test]
    fn the_opinion_with_the_audience_is_the_dense_one_to_the_bit() {
        let catalog = with_audience(uneven_catalog());
        let mut votes = alternate_votes(40);
        votes.insert(AppId(45), vote(VoteKind::Later));
        let liked = liked_creators();

        let model = opinion_model(&votes, &catalog, &liked).unwrap();
        let dense = dense_model(
            &training_rows(&votes, &catalog),
            &liked,
            &catalog.shared_audience(),
        )
        .unwrap();

        assert_eq!(model.weights.len(), 5 + model.tags.len() + 3);
        assert_eq!(bits(&model.weights), bits(&dense.weights));
        let dense_opinions: Vec<f64> = catalog
            .games()
            .iter()
            .map(|game| dense_opinion(&dense, game))
            .collect();
        assert_eq!(bits(&opinions(&model, &catalog)), bits(&dense_opinions));
        assert_eq!(
            bits_by_id(&held_out_opinions(&votes, &catalog, &liked)),
            bits_by_id(&dense_held_out_opinions(&votes, &catalog, &liked))
        );
    }

    #[test]
    fn a_game_out_of_the_table_is_not_moved_by_the_audience_columns() {
        let catalog = with_audience(uneven_catalog());
        let model = opinion_model(&alternate_votes(40), &catalog, &liked_creators()).unwrap();
        let columns = model.audience.as_ref().unwrap();
        let first = 5 + model.tags.len();

        assert!(catalog.audience().get(AppId(5)).is_none());
        for (i, fill) in columns.fill.iter().enumerate() {
            let standardization = &model.standardization;
            let term =
                (fill - standardization.means[first + i]) / standardization.deviations[first + i];
            assert_eq!(term, 0.0);
        }
    }

    #[test]
    fn with_no_voted_game_in_the_table_the_opinion_has_no_audience_columns() {
        let bare = uneven_catalog();
        let votes: Votes = (1..=40)
            .map(|id| {
                let kind = if id % 2 == 0 || id % 3 == 0 {
                    VoteKind::WouldTry
                } else {
                    VoteKind::NotForMe
                };
                (AppId(id), vote(kind))
            })
            .collect();
        let far = Audience::new(1, 2, vec![AppId(900), AppId(901)], vec![1.0; 4]).unwrap();
        let other = uneven_catalog().with_audience(Arc::new(far));
        let liked = liked_creators();

        let plain = opinion_model(&votes, &bare, &liked).unwrap();
        let with_table = opinion_model(&votes, &other, &liked).unwrap();

        assert!(with_table.audience.is_none());
        assert_eq!(bits(&plain.weights), bits(&with_table.weights));
        assert_eq!(
            bits(&opinions(&plain, &bare)),
            bits(&opinions(&with_table, &other))
        );
        assert_eq!(
            bits_by_id(&held_out_opinions(&votes, &bare, &liked)),
            bits_by_id(&held_out_opinions(&votes, &other, &liked))
        );
    }

    #[test]
    fn the_audience_changes_the_opinion_when_it_is_there() {
        let bare = uneven_catalog();
        let with = with_audience(uneven_catalog());
        let votes = alternate_votes(40);
        let liked = liked_creators();

        let plain = opinions(&opinion_model(&votes, &bare, &liked).unwrap(), &bare);
        let audible = opinions(&opinion_model(&votes, &with, &liked).unwrap(), &with);

        assert_ne!(bits(&plain), bits(&audible));
    }

    #[test]
    fn a_column_almost_the_same_for_every_voted_game_does_not_blow_up() {
        let next = f32::from_bits(0.1f32.to_bits() + 1);
        let ids: Vec<AppId> = (1..=50).map(AppId).collect();
        let values = (1..=50)
            .map(|id| match id {
                41.. => 1.0,
                7 | 20 => next,
                _ => 0.1,
            })
            .collect();
        let audience = Audience::new(20261212, 1, ids, values).unwrap();
        let bare = uneven_catalog();
        let with = uneven_catalog().with_audience(Arc::new(audience));
        let votes = alternate_votes(40);
        let liked = liked_creators();

        let plain = opinions(&opinion_model(&votes, &bare, &liked).unwrap(), &bare);
        let audible = opinions(&opinion_model(&votes, &with, &liked).unwrap(), &with);

        for (plain, audible) in plain.iter().zip(&audible) {
            assert!((plain - audible).abs() < 1e-3, "{plain} {audible}");
        }
    }

    // The voted games 7 and 20 are the only ones in the table, and almost the same: alone, they
    // would give a scale hundreds of times too narrow for the other games of the table
    #[test]
    fn two_voted_games_in_the_table_do_not_blow_up_the_others() {
        let ids: Vec<AppId> = [7, 20].into_iter().chain(41..=50).map(AppId).collect();
        let values = ids
            .iter()
            .map(|id| match id.0 {
                7 => 0.1,
                20 => 0.101,
                id => (id as f32 * 0.9).sin(),
            })
            .collect();
        let bare = uneven_catalog();
        let with = uneven_catalog()
            .with_audience(Arc::new(Audience::new(20261212, 1, ids, values).unwrap()));
        let votes = alternate_votes(40);
        let liked = liked_creators();

        let plain = opinions(&opinion_model(&votes, &bare, &liked).unwrap(), &bare);
        let audible = opinions(&opinion_model(&votes, &with, &liked).unwrap(), &with);

        let largest = |opinions: &[f64]| opinions.iter().fold(0.0, |max: f64, x| max.max(x.abs()));
        assert!(
            largest(&audible) < 1.5 * largest(&plain),
            "{} {}",
            largest(&audible),
            largest(&plain)
        );
    }

    #[test]
    fn a_column_with_one_value_or_a_table_of_one_game_adds_nothing() {
        let bare = uneven_catalog();
        let votes = alternate_votes(40);
        let liked = liked_creators();
        let plain = opinions(&opinion_model(&votes, &bare, &liked).unwrap(), &bare);

        for ids in [(1..=50).map(AppId).collect::<Vec<_>>(), vec![AppId(7)]] {
            let values = vec![0.1; ids.len()];
            let audience = Audience::new(20261212, 1, ids, values).unwrap();
            let with = uneven_catalog().with_audience(Arc::new(audience));
            let model = opinion_model(&votes, &with, &liked).unwrap();

            assert_eq!(model.standardization.deviations.last(), Some(&1.0));
            for (plain, audible) in plain.iter().zip(opinions(&model, &with)) {
                assert!((plain - audible).abs() < 1e-12, "{plain} {audible}");
            }
        }
    }

    // Games 4 and 14 are in the same fold, and 4 takes the fill of the column. 14 changes places
    // with 45, which has no vote, so the table keeps its mean and its variance
    #[test]
    fn a_held_out_opinion_does_not_see_the_audience_of_its_fold() {
        let catalog = |voted: f32, not_voted: f32| {
            let ids: Vec<AppId> = (1..=50).filter(|&id| id != 4).map(AppId).collect();
            let values = ids
                .iter()
                .map(|id| match id.0 {
                    14 => voted,
                    45 => not_voted,
                    id => (id as f32 * 0.37).sin(),
                })
                .collect();
            uneven_catalog()
                .with_audience(Arc::new(Audience::new(20261212, 1, ids, values).unwrap()))
        };
        let votes = alternate_votes(40);

        let before = held_out_opinions(&votes, &catalog(0.5, -3.0), &liked_creators());
        let after = held_out_opinions(&votes, &catalog(-3.0, 0.5), &liked_creators());

        let moved = |id| (before[&AppId(id)] - after[&AppId(id)]).abs();
        assert!(moved(4) < 1e-12, "{}", moved(4));
        assert!(moved(14) > 1e-3, "{}", moved(14));
        assert!(moved(5) > 1e-3, "{}", moved(5));
    }

    #[test]
    fn without_enough_labels_there_are_no_held_out_opinions() {
        let catalog = tagged_catalog(10);

        assert!(
            held_out_opinions(&alternate_votes(10), &catalog, &LikedCreators::default()).is_empty()
        );
    }
}
