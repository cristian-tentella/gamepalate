use std::{collections::HashMap, f64::consts::FRAC_1_SQRT_2};

use rayon::prelude::*;

use crate::{
    game_vector::GameVector,
    ids::{AppId, TagId},
    tag_vector::{TagVector, add_weighted, dot, norm},
    taste::{Taste, TasteGame},
};

// How many times larger than the scale of the tags the mixed one can be
const MAX_MIXED_SCALE: f64 = 10.0;

#[derive(Debug, Clone)]
pub struct Reference {
    pub id: AppId,
    pub weight: f64,
    pub tag_vector: TagVector,
    pub norm: f64,
    /// Its audience, long 1.
    pub audience: Option<Vec<f64>>,
}

#[derive(Debug, Clone)]
pub struct ReferenceMatch {
    pub id: AppId,
    pub weight: f64,
    pub similarity: f64,
}

#[derive(Debug, Clone)]
pub struct GameAffinity {
    pub id: AppId,
    pub affinity: f64,
}

pub fn references(taste: &Taste) -> Vec<Reference> {
    taste
        .games
        .iter()
        .filter(|game| game.weight > 0.0 && !game.tag_vector.is_empty())
        .map(|game| Reference {
            id: game.id,
            weight: game.weight,
            tag_vector: game.tag_vector.clone(),
            norm: norm(&game.tag_vector),
            audience: game.audience.as_ref().map(|row| row.unit()),
        })
        .collect()
}

/// The Profile for the games with an audience. A game of the taste is half tags and half
/// audience, as long as its tags alone, so it weighs the same as in `Taste::profile`; one
/// without an audience is all tags.
#[derive(Debug, Clone)]
pub struct MixedProfile {
    pub tags: TagVector,
    pub audience: Vec<f64>,
}

impl MixedProfile {
    pub fn new(taste: &Taste, columns: usize) -> MixedProfile {
        let mut profile = MixedProfile {
            tags: TagVector::new(),
            audience: vec![0.0; columns],
        };
        for game in &taste.games {
            profile.add(game, game.weight);
        }
        profile
    }

    pub fn without(&self, game: &TasteGame) -> MixedProfile {
        let mut profile = self.clone();
        profile.add(game, -game.weight);
        profile
    }

    fn add(&mut self, game: &TasteGame, weight: f64) {
        let Some(row) = &game.audience else {
            add_weighted(&mut self.tags, &game.tag_vector, weight);
            return;
        };

        let half = weight * FRAC_1_SQRT_2;
        add_weighted(&mut self.tags, &game.tag_vector, half);
        let length = half * norm(&game.tag_vector);
        for (sum, value) in self.audience.iter_mut().zip(row.unit()) {
            *sum += length * value;
        }
    }

    pub fn norm(&self) -> f64 {
        norm(&self.tags).hypot(dense_norm(&self.audience))
    }

    pub fn similarity(&self, game_vector: &GameVector, audience: &[f64], profile_norm: f64) -> f64 {
        self.similarity_with(
            dot(&game_vector.tag_vector, &self.tags),
            game_vector,
            audience,
            profile_norm,
        )
    }

    /// `similarity` when the product of the tags is already known.
    pub fn similarity_with(
        &self,
        tags_dot: f64,
        game_vector: &GameVector,
        audience: &[f64],
        profile_norm: f64,
    ) -> f64 {
        if game_vector.norm == 0.0 || profile_norm == 0.0 {
            return 0.0;
        }

        let audience_dot: f64 = audience
            .iter()
            .zip(&self.audience)
            .map(|(a, b)| a * b)
            .sum();
        FRAC_1_SQRT_2 * (tags_dot / game_vector.norm + audience_dot) / profile_norm
    }
}

fn dense_norm(values: &[f64]) -> f64 {
    values.iter().map(|v| v * v).sum::<f64>().sqrt()
}

pub fn profile_similarity(game_vector: &GameVector, profile: &TagVector, profile_norm: f64) -> f64 {
    if game_vector.norm == 0.0 {
        return 0.0;
    }

    dot(&game_vector.tag_vector, profile) / (profile_norm * game_vector.norm)
}

// For each tag, the references that have it, with their value for that tag.
#[derive(Debug, Clone)]
pub struct ReferenceIndex<'a> {
    references: &'a [Reference],
    postings: HashMap<TagId, Vec<(usize, f64)>>,
    // For each audience column, the value of every reference, zero without an audience
    audience: Vec<Vec<f64>>,
}

impl<'a> ReferenceIndex<'a> {
    pub fn new(references: &'a [Reference]) -> ReferenceIndex<'a> {
        let mut postings: HashMap<TagId, Vec<(usize, f64)>> = HashMap::new();
        for (i, reference) in references.iter().enumerate() {
            for (&tag, &value) in &reference.tag_vector {
                postings.entry(tag).or_default().push((i, value));
            }
        }

        let rows = || {
            references
                .iter()
                .map(|reference| reference.audience.as_ref())
        };
        let columns = rows().flatten().map(Vec::len).next().unwrap_or(0);
        let audience = (0..columns)
            .map(|column| {
                rows()
                    .map(|row| row.map_or(0.0, |row| row[column]))
                    .collect()
            })
            .collect();

        ReferenceIndex {
            references,
            postings,
            audience,
        }
    }

    // Four columns at a time, to go over `dots` fewer times
    fn audience_dots(&self, audience: &[f64], dots: &mut [f64]) {
        dots.fill(0.0);
        for (values, columns) in audience.chunks(4).zip(self.audience.chunks(4)) {
            if let (&[a, b, c, d], [as_, bs, cs, ds]) = (values, columns) {
                for ((((dot, x), y), z), w) in dots.iter_mut().zip(as_).zip(bs).zip(cs).zip(ds) {
                    *dot += a * x + b * y + c * z + d * w;
                }
            } else {
                for (value, column) in values.iter().zip(columns) {
                    for (dot, x) in dots.iter_mut().zip(column) {
                        *dot += value * x;
                    }
                }
            }
        }
    }

    pub fn scratch(&self) -> Scratch {
        Scratch {
            tags: vec![0.0; self.references.len()],
            audience: vec![0.0; self.references.len()],
        }
    }
}

// One slot per reference. The tags are all zero between calls.
#[derive(Debug, Clone)]
pub struct Scratch {
    tags: Vec<f64>,
    audience: Vec<f64>,
}

/// The references closest to a game, from the closest.
#[derive(Debug, Clone, Default)]
pub struct ClosestReferences {
    /// By the tags alone.
    pub tags: Vec<ReferenceMatch>,
    /// By tags and audience, empty for a game without an audience.
    pub mixed: Vec<ReferenceMatch>,
}

pub fn closest_references(
    game_vector: &GameVector,
    index: &ReferenceIndex,
    scratch: &mut Scratch,
    count: usize,
) -> ClosestReferences {
    if game_vector.norm == 0.0 {
        return ClosestReferences::default();
    }

    for (tag, &value) in &game_vector.tag_vector {
        if let Some(posting) = index.postings.get(tag) {
            for &(i, reference_value) in posting {
                scratch.tags[i] += value * reference_value;
            }
        }
    }
    let tags_similarity =
        |reference: &Reference, dot: f64| dot / (game_vector.norm * reference.norm);

    let tags = closest(
        game_vector.id,
        index
            .references
            .iter()
            .zip(&scratch.tags)
            .map(|(reference, &dot)| (reference, tags_similarity(reference, dot))),
        count,
    );
    let mixed = game_vector.audience.as_ref().map(|row| {
        index.audience_dots(&row.unit(), &mut scratch.audience);
        closest(
            game_vector.id,
            index
                .references
                .iter()
                .zip(&scratch.tags)
                .zip(&scratch.audience)
                .map(|((reference, &dot), audience)| {
                    let tags = tags_similarity(reference, dot);
                    let similarity = match reference.audience {
                        Some(_) => 0.5 * tags + 0.5 * audience,
                        None => FRAC_1_SQRT_2 * tags,
                    };
                    (reference, similarity)
                }),
            count,
        )
    });
    scratch.tags.fill(0.0);

    ClosestReferences {
        tags,
        mixed: mixed.unwrap_or_default(),
    }
}

fn closest<'a>(
    id: AppId,
    similarities: impl Iterator<Item = (&'a Reference, f64)>,
    count: usize,
) -> Vec<ReferenceMatch> {
    let mut closest: Vec<ReferenceMatch> = Vec::new();

    for (reference, similarity) in similarities {
        if similarity == 0.0 || reference.id == id {
            continue;
        }

        let beats_last = closest.len() < count || {
            let last = &closest[count - 1];
            similarity > last.similarity
                || (similarity == last.similarity && reference.id < last.id)
        };
        if !beats_last {
            continue;
        }

        closest.push(ReferenceMatch {
            id: reference.id,
            weight: reference.weight,
            similarity,
        });
        closest.sort_by(|a, b| {
            a.similarity
                .total_cmp(&b.similarity)
                .reverse()
                .then(a.id.cmp(&b.id))
        });
        closest.truncate(count);
    }

    closest
}

pub fn references_similarity<'a>(
    reference_matches: impl IntoIterator<Item = &'a ReferenceMatch>,
) -> f64 {
    let mut total_weight = 0.0;
    let mut total_weighted_similarity = 0.0;

    for reference_match in reference_matches {
        total_weight += reference_match.weight;
        total_weighted_similarity += reference_match.weight * reference_match.similarity;
    }

    // Reference weights are positive, so zero means no references
    if total_weight == 0.0 {
        return 0.0;
    }

    total_weighted_similarity / total_weight
}

pub fn scale(values: &[f64]) -> f64 {
    let sum = values.iter().sum::<f64>();
    if sum == 0.0 {
        return 0.0;
    }
    values.len() as f64 / sum
}

/// The two halves of every game by the tags alone, and by tags and audience for the games that
/// have one.
#[derive(Debug, Clone)]
pub struct Halves {
    pub profile: Vec<f64>,
    pub references: Vec<f64>,
    /// In the order of the games.
    pub mixed: Vec<MixedHalves>,
}

#[derive(Debug, Clone, Copy)]
pub struct MixedHalves {
    /// The place of the game in the other two lists.
    pub game: usize,
    pub profile: f64,
    pub references: f64,
}

impl Halves {
    /// A game without an audience keeps the Affinity of its tags alone. Both kinds are scaled on
    /// the games with an audience, so they can stay in the same list. With no such game, or no
    /// usable scale, it is the Affinity of the tags as it always was.
    pub fn affinities(&self) -> Vec<f64> {
        if self.mixed.is_empty() {
            return affinity_values(&self.profile, &self.references);
        }

        let scale_of = |half: &dyn Fn(&MixedHalves) -> f64| {
            scale(&self.mixed.iter().map(half).collect::<Vec<f64>>())
        };
        let tags_scales = [
            scale_of(&|mixed| self.profile[mixed.game]),
            scale_of(&|mixed| self.references[mixed.game]),
        ];
        let mixed_scales = [
            scale_of(&|mixed| mixed.profile),
            scale_of(&|mixed| mixed.references),
        ];
        // Opposite audiences can bring the mean of a half to zero or under, and its scale would
        // blow up or turn the order around
        let usable = |(mixed, tags): (&f64, &f64)| *mixed > 0.0 && *mixed <= MAX_MIXED_SCALE * tags;
        if !mixed_scales.iter().zip(&tags_scales).all(usable) {
            return affinity_values(&self.profile, &self.references);
        }

        // Two audiences can be opposite, and a negative Affinity would turn the Opinion around
        let affinity = |profile: f64, references: f64, scales: [f64; 2]| {
            (0.5 * profile * scales[0] + 0.5 * references * scales[1]).max(0.0)
        };

        let mut affinities: Vec<f64> = self
            .profile
            .iter()
            .zip(&self.references)
            .map(|(&profile, &references)| affinity(profile, references, tags_scales))
            .collect();
        for mixed in &self.mixed {
            affinities[mixed.game] = affinity(mixed.profile, mixed.references, mixed_scales);
        }
        affinities
    }
}

/// How many audience columns the games have, zero when none has an audience.
pub fn audience_columns(game_vectors: &[GameVector]) -> usize {
    game_vectors
        .iter()
        .find_map(|game_vector| game_vector.audience.as_ref())
        .map_or(0, |row| row.values().len())
}

pub fn halves(game_vectors: &[GameVector], taste: &Taste) -> Option<Halves> {
    let profile = taste.profile();
    let profile_norm = norm(&profile);
    if profile_norm == 0.0 {
        return None;
    }
    let mixed_profile = MixedProfile::new(taste, audience_columns(game_vectors));
    let mixed_norm = mixed_profile.norm();
    let references = references(taste);
    let index = ReferenceIndex::new(&references);

    let rows: Vec<([f64; 2], Option<[f64; 2]>)> = game_vectors
        .par_iter()
        .map_init(
            || index.scratch(),
            |scratch, game_vector| {
                let closest = closest_references(game_vector, &index, scratch, 3);
                let tags = [
                    profile_similarity(game_vector, &profile, profile_norm),
                    references_similarity(&closest.tags),
                ];
                let mixed = game_vector.audience.as_ref().map(|row| {
                    [
                        mixed_profile.similarity(game_vector, &row.unit(), mixed_norm),
                        references_similarity(&closest.mixed),
                    ]
                });
                (tags, mixed)
            },
        )
        .collect();

    Some(Halves {
        profile: rows.iter().map(|(tags, _)| tags[0]).collect(),
        references: rows.iter().map(|(tags, _)| tags[1]).collect(),
        mixed: rows
            .iter()
            .enumerate()
            .filter_map(|(game, &(_, mixed))| {
                let [profile, references] = mixed?;
                Some(MixedHalves {
                    game,
                    profile,
                    references,
                })
            })
            .collect(),
    })
}

pub fn affinities(game_vectors: &[GameVector], taste: &Taste) -> Option<Vec<GameAffinity>> {
    let affinities = game_vectors
        .iter()
        .zip(halves(game_vectors, taste)?.affinities())
        .map(|(game_vector, affinity)| GameAffinity {
            id: game_vector.id,
            affinity,
        })
        .collect();

    Some(affinities)
}

pub fn affinity_values(profile_halves: &[f64], references_halves: &[f64]) -> Vec<f64> {
    let profile_half_scale = scale(profile_halves);
    let references_half_scale = scale(references_halves);

    profile_halves
        .iter()
        .zip(references_halves)
        .map(|(profile_value, references_value)| {
            0.5 * profile_value * profile_half_scale
                + 0.5 * references_value * references_half_scale
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use super::*;
    use crate::{
        audience::{Audience, AudienceRow},
        tag_vector::apply_multipliers,
    };

    const COLUMNS: usize = 6;

    type Numbers = [f32; COLUMNS];

    const UP: Numbers = [1.0, 2.0, 0.5, 0.0, -1.0, 3.0];
    const SIDE: Numbers = [0.5, 1.0, 2.0, 1.0, 0.0, -0.5];
    const DOWN: Numbers = [-1.0, -2.0, -0.5, 0.0, 1.0, -3.0];

    fn tags(pairs: &[(u32, f64)]) -> TagVector {
        pairs
            .iter()
            .map(|&(id, value)| (TagId(id), value))
            .collect()
    }

    fn row(id: u32, numbers: Numbers) -> Option<AudienceRow> {
        let table = Audience::new(20261212, COLUMNS, vec![AppId(id)], numbers.to_vec()).unwrap();
        AudienceRow::new(&Arc::new(table), AppId(id))
    }

    fn game(id: u32, pairs: &[(u32, f64)], audience: Option<Numbers>) -> GameVector {
        let tag_vector = tags(pairs);
        GameVector {
            id: AppId(id),
            norm: norm(&tag_vector),
            tag_vector,
            quality: 1.0,
            audience: audience.and_then(|numbers| row(id, numbers)),
        }
    }

    fn liked(id: u32, weight: f64, pairs: &[(u32, f64)], audience: Option<Numbers>) -> TasteGame {
        TasteGame {
            id: AppId(id),
            weight,
            tag_vector: tags(pairs),
            audience: audience.and_then(|numbers| row(id, numbers)),
        }
    }

    fn cosine(a: &Numbers, b: &Numbers) -> f64 {
        let dot = |a: &Numbers, b: &Numbers| -> f64 {
            a.iter().zip(b).map(|(a, b)| f64::from(a * b)).sum()
        };
        dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()
    }

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-12, "{a} {b}");
    }

    fn values(games: &[GameVector], taste: &Taste) -> Vec<f64> {
        affinities(games, taste)
            .unwrap()
            .iter()
            .map(|game| game.affinity)
            .collect()
    }

    fn bare(games: &[GameVector]) -> Vec<GameVector> {
        games
            .iter()
            .map(|game| GameVector {
                audience: None,
                ..game.clone()
            })
            .collect()
    }

    #[test]
    fn two_games_are_as_close_as_the_mean_of_tags_and_audience() {
        let taste = Taste {
            games: vec![liked(1, 2.0, &[(1, 3.0), (2, 4.0)], Some(UP))],
        };
        let halves = halves(&[game(10, &[(1, 1.0)], Some(SIDE))], &taste).unwrap();

        let expected = 0.5 * 0.6 + 0.5 * cosine(&UP, &SIDE);
        assert_close(halves.mixed[0].profile, expected);
        assert_close(halves.mixed[0].references, expected);
        assert_close(halves.profile[0], 0.6);
        assert_close(halves.references[0], 0.6);
    }

    #[test]
    fn a_reference_with_no_tag_in_common_is_close_by_its_audience() {
        let references = references(&Taste {
            games: vec![
                liked(1, 1.0, &[(1, 1.0)], Some(UP)),
                liked(2, 1.0, &[(1, 1.0)], Some(DOWN)),
                liked(3, 1.0, &[(1, 1.0)], None),
            ],
        });
        let index = ReferenceIndex::new(&references);
        let mut scratch = index.scratch();
        let mut closest = |audience| {
            closest_references(&game(10, &[(2, 1.0)], audience), &index, &mut scratch, 3)
        };

        let with = closest(Some(UP));
        assert!(with.tags.is_empty());
        let ids: Vec<u32> = with.mixed.iter().map(|reference| reference.id.0).collect();
        assert_eq!(ids, [1, 2]);
        assert_close(with.mixed[0].similarity, 0.5);
        assert_close(with.mixed[1].similarity, -0.5);

        let without = closest(None);
        assert!(without.tags.is_empty() && without.mixed.is_empty());
    }

    #[test]
    fn the_mixed_profile_weighs_each_game_like_its_tags_and_the_corrections_touch_only_them() {
        let multiplied = apply_multipliers(
            &tags(&[(1, 3.0), (2, 4.0)]),
            &BTreeMap::from([(TagId(2), 0.5)]),
        );
        let corrected = TasteGame {
            tag_vector: multiplied.clone(),
            ..liked(1, 2.0, &[], Some(UP))
        };
        let of = |game: &TasteGame| {
            MixedProfile::new(
                &Taste {
                    games: vec![game.clone()],
                },
                COLUMNS,
            )
        };

        let profile = of(&corrected);
        assert_close(profile.norm(), 2.0 * norm(&multiplied));
        assert_close(profile.tags[&TagId(1)] / profile.tags[&TagId(2)], 1.5);
        assert_close(dense_norm(&profile.audience), norm(&profile.tags));
        let plain = of(&liked(1, 2.0, &[(1, 3.0), (2, 4.0)], Some(UP)));
        for (a, b) in profile.audience.iter().zip(&plain.audience) {
            assert_close(
                a / dense_norm(&profile.audience),
                b / dense_norm(&plain.audience),
            );
        }

        let tags_only = of(&liked(1, 2.0, &[(1, 3.0), (2, 4.0)], None));
        assert_close(tags_only.norm(), 10.0);
        assert_eq!(tags_only.audience, [0.0; COLUMNS]);
    }

    fn mixed_list() -> (Vec<GameVector>, Taste) {
        (
            vec![
                game(10, &[(1, 1.0), (2, 2.0)], Some(UP)),
                game(11, &[(2, 1.0), (3, 1.0)], Some(SIDE)),
                game(12, &[(1, 2.0), (3, 1.0)], None),
                game(13, &[(3, 1.0)], Some(DOWN)),
                game(14, &[(2, 1.0)], None),
            ],
            Taste {
                games: vec![
                    liked(1, 2.0, &[(1, 1.0), (2, 1.0)], Some(UP)),
                    liked(2, 1.0, &[(2, 1.0), (3, 0.5)], Some(SIDE)),
                    liked(3, 0.5, &[(1, 1.0)], None),
                ],
            },
        )
    }

    #[test]
    fn with_no_audience_in_the_games_the_one_of_the_taste_changes_nothing() {
        let (games, taste) = mixed_list();
        let bare_taste = Taste {
            games: taste
                .games
                .iter()
                .map(|game| TasteGame {
                    audience: None,
                    ..game.clone()
                })
                .collect(),
        };

        let today = halves(&bare(&games), &bare_taste).unwrap();
        assert_eq!(
            values(&bare(&games), &taste),
            affinity_values(&today.profile, &today.references)
        );
    }

    #[test]
    fn the_scales_are_made_on_the_games_with_an_audience() {
        let (games, taste) = mixed_list();
        let halves = halves(&games, &taste).unwrap();
        let today = super::halves(&bare(&games), &taste).unwrap();
        assert_eq!(halves.profile, today.profile);
        assert_eq!(halves.references, today.references);

        let covered = [0, 1, 3];
        let mean = |values: &[f64]| covered.iter().map(|&i| values[i]).sum::<f64>() / 3.0;
        let affinities = halves.affinities();
        for i in [2, 4] {
            assert_close(
                affinities[i],
                0.5 * today.profile[i] / mean(&today.profile)
                    + 0.5 * today.references[i] / mean(&today.references),
            );
        }
        let mean_of =
            |half: fn(&MixedHalves) -> f64| halves.mixed.iter().map(half).sum::<f64>() / 3.0;
        let first = halves.mixed[0];
        assert_close(
            affinities[0],
            0.5 * first.profile / mean_of(|mixed| mixed.profile)
                + 0.5 * first.references / mean_of(|mixed| mixed.references),
        );
    }

    #[test]
    fn an_affinity_under_zero_becomes_zero() {
        let taste = Taste {
            games: vec![liked(1, 1.0, &[(1, 1.0)], Some(UP))],
        };
        let games = [
            game(10, &[(1, 1.0)], Some(UP)),
            game(11, &[(2, 1.0)], Some(DOWN)),
            game(12, &[(1, 1.0)], Some(SIDE)),
        ];

        assert!(halves(&games, &taste).unwrap().mixed[1].profile < 0.0);
        let affinities = values(&games, &taste);
        assert_eq!(affinities[1], 0.0);
        assert!(affinities[0] > affinities[2] && affinities[2] > 0.0);
    }

    #[test]
    fn without_a_usable_mixed_scale_the_affinity_is_the_one_of_the_tags() {
        // A mean under zero, at zero, and so small that its scale is over the limit
        for (profile, references) in [
            ([0.3, -0.7], [0.4, 0.6]),
            ([0.3, 0.2], [0.4, -0.7]),
            ([0.5, -0.5], [0.4, 0.6]),
            ([0.5, -0.499], [0.4, 0.6]),
        ] {
            let halves = Halves {
                profile: vec![0.5, 0.2, 0.4],
                references: vec![0.6, 0.1, 0.5],
                mixed: (0..2)
                    .map(|game| MixedHalves {
                        game,
                        profile: profile[game],
                        references: references[game],
                    })
                    .collect(),
            };

            assert_eq!(
                halves.affinities(),
                affinity_values(&halves.profile, &halves.references)
            );
        }
    }

    #[test]
    fn a_taste_opposite_to_every_audience_keeps_the_order_of_the_tags() {
        let taste = Taste {
            games: vec![liked(1, 1.0, &[(1, 1.0)], Some(UP))],
        };
        let games = [
            game(10, &[(1, 1.0), (2, 3.0)], Some(DOWN)),
            game(11, &[(1, 1.0), (2, 1.0)], Some(DOWN)),
            game(12, &[(1, 2.0), (2, 1.0)], None),
        ];

        let affinities = values(&games, &taste);
        assert_eq!(affinities, values(&bare(&games), &taste));
        assert!(affinities[2] > affinities[1] && affinities[1] > affinities[0]);
    }

    #[test]
    fn a_game_without_tags_has_no_affinity_even_with_an_audience() {
        let (mut games, taste) = mixed_list();
        games.push(game(15, &[], Some(UP)));

        assert_eq!(values(&games, &taste)[5], 0.0);
    }
}
