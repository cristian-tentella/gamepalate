use std::{cmp::Ordering, collections::HashSet};

use crate::{
    affinity::affinities,
    creators::{normalized_name, upcoming_liked_creators},
    explanation::{KnownFrom, known_from, similar_to, specific_tag_names},
    filters::{find_tags, owned_games, tags_hit_ban},
    game::{Price, ReleasePrecision, UpcomingGame},
    game_vector::GameVector,
    ids::{AppId, TagId},
    search::{SearchError, SearchInputs, search_known_games, search_tastes},
    tag_vector::{norm, tf_idf_vector},
    taste::game_name,
    timestamp::Timestamp,
    votes::standing,
};

/// How much Upcoming favours a game of a developer you like, and one of a franchise you like.
/// With no reviews to weigh, the creators are one of the few things known before the release.
const LIKED_DEVELOPER_BOOST: f64 = 2.0;
const LIKED_FRANCHISE_BOOST: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum UpcomingSort {
    #[default]
    BestMatch,
    /// The nearest release dates first, the games without a date last.
    ReleaseDate,
}

/// The options of the upcoming games: the tastes, the order and the filters that mean
/// something for a game without reviews.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(default)
)]
pub struct UpcomingOptions {
    pub family: Option<String>,
    pub signals_only: bool,
    pub sort: UpcomingSort,
    pub limit: Option<usize>,
    pub tags: Vec<String>,
    pub without_tags: Vec<String>,
    pub without_early_access: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct RecommendedUpcoming {
    pub position: usize,
    pub id: AppId,
    pub name: String,
    pub price: Option<Price>,
    pub release_date: Option<Timestamp>,
    pub release_precision: ReleasePrecision,
    pub store_url: String,
    pub from_family: Option<String>,
    pub affinity: f64,
    pub tags: Vec<String>,
    pub similar_to: Option<String>,
    pub similar_to_id: Option<AppId>,
    pub similar_to_known_from: Option<KnownFrom>,
    pub similar_to_multiplier: Option<f64>,
    pub in_wishlist: bool,
    pub is_early_access: bool,
    /// The developer you like that moved the game up, as the game writes it.
    pub liked_developer: Option<String>,
    /// The franchise you like that moved the game up, as the game writes it.
    pub liked_franchise: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UpcomingList {
    pub games: Vec<RecommendedUpcoming>,
    pub family: Option<String>,
    /// The games of this page and of the ones before: to pass as it is to the next page.
    pub shown: HashSet<AppId>,
}

struct Ranked<'a> {
    game: &'a UpcomingGame,
    affinity: f64,
    /// The Affinity with the boosts of the liked creators: what Best match sorts by.
    score: f64,
    from: usize,
    vector: &'a GameVector,
    developer: Option<&'a str>,
    franchise: Option<&'a str>,
}

/// The upcoming games by Affinity with the same tastes as Discover, without Quality,
/// Opinion, turns or Bets. The voted, hidden, banned and owned games stay out; the wishlist
/// stays in. `shown` are the games of the pages before.
pub fn upcoming(
    inputs: &SearchInputs,
    options: &UpcomingOptions,
    shown: &HashSet<AppId>,
    now: Timestamp,
) -> Result<UpcomingList, SearchError> {
    let catalog = inputs.catalog;
    let required = find_tags(&options.tags, catalog)?;
    let excluded = find_tags(&options.without_tags, catalog)?;
    let without_early_access = options
        .without_early_access
        .unwrap_or(!inputs.config.results.early_access);
    let mut tastes = search_tastes(inputs, options.family.as_deref())?;
    if options.signals_only && options.family.is_none() {
        tastes.truncate(1);
    }

    let vectors: Vec<GameVector> = catalog
        .upcoming()
        .iter()
        .map(|game| {
            let tag_vector = tf_idf_vector(&game.tags, &catalog.idf);
            GameVector {
                id: game.id,
                norm: norm(&tag_vector),
                tag_vector,
                quality: 0.0,
                audience: None,
            }
        })
        .collect();

    // Each game takes the taste it matches best, the first one on a tie
    let mut best: Vec<(f64, usize)> = vec![(0.0, 0); vectors.len()];
    for (from, search_taste) in tastes.iter().enumerate() {
        let Some(affinities) = affinities(&vectors, &search_taste.taste) else {
            continue;
        };
        for (best, affinity) in best.iter_mut().zip(affinities) {
            if from == 0 || affinity.affinity > best.0 {
                *best = (affinity.affinity, from);
            }
        }
    }

    let owned = owned_games(inputs.signals, inputs.corrections);
    let corrections = inputs.corrections;
    let liked = upcoming_liked_creators(
        inputs.signals,
        inputs.votes,
        &corrections.played_elsewhere,
        &inputs.config.signals,
        catalog,
    );
    let has = |game: &UpcomingGame, id: TagId| game.tags.iter().any(|tag| tag.id == id);
    let mut ranked: Vec<Ranked> = catalog
        .upcoming()
        .iter()
        .zip(&vectors)
        .zip(best)
        .filter(|((game, _), _)| {
            standing(inputs.votes, game.id, now).is_none()
                && !corrections.hidden_games.contains(&game.id)
                && !owned.contains(&game.id)
                && !shown.contains(&game.id)
                && !corrections
                    .banned_tags
                    .iter()
                    .any(|(&tag_id, &ban)| tags_hit_ban(&game.tags, tag_id, ban))
                && !(without_early_access && game.is_early_access)
                && required.iter().all(|&id| has(game, id))
                && !excluded.iter().any(|&id| has(game, id))
        })
        .map(|((game, vector), (affinity, from))| {
            let developer = liked.liked_developer_of(game.id, &game.developers);
            // A franchise named like a liked developer is often only the studio's label
            let liked_developers: Vec<String> = game
                .developers
                .iter()
                .filter(|name| {
                    liked
                        .liked_developer_of(game.id, std::slice::from_ref(name))
                        .is_some()
                })
                .map(|name| normalized_name(name))
                .collect();
            let franchise = game
                .franchises
                .iter()
                .find(|name| {
                    !liked_developers.contains(&normalized_name(name))
                        && liked
                            .liked_franchise_of(game.id, std::slice::from_ref(name))
                            .is_some()
                })
                .map(String::as_str);
            let boost = |liked: Option<&str>, boost: f64| if liked.is_some() { boost } else { 1.0 };
            Ranked {
                game,
                affinity,
                score: affinity
                    * boost(developer, LIKED_DEVELOPER_BOOST)
                    * boost(franchise, LIKED_FRANCHISE_BOOST),
                from,
                vector,
                developer,
                franchise,
            }
        })
        .collect();

    let by_affinity =
        |a: &Ranked, b: &Ranked| b.score.total_cmp(&a.score).then(a.game.id.cmp(&b.game.id));
    match options.sort {
        UpcomingSort::BestMatch => ranked.sort_by(by_affinity),
        UpcomingSort::ReleaseDate => ranked.sort_by(|a, b| {
            release_order(a.game.release_date, b.game.release_date).then_with(|| by_affinity(a, b))
        }),
    }
    ranked.truncate(options.limit.unwrap_or(inputs.config.results.count));

    let known = if ranked.is_empty() {
        Vec::new()
    } else {
        search_known_games(inputs)
    };
    let games: Vec<RecommendedUpcoming> = ranked
        .iter()
        .enumerate()
        .map(|(i, ranked)| {
            let game = ranked.game;
            let id = game.id;
            let similar = similar_to(id, &ranked.vector.tag_vector, &known);
            RecommendedUpcoming {
                position: shown.len() + i + 1,
                id,
                name: game.name.clone(),
                price: game.price.map(|price| price.as_of(now)),
                release_date: game.release_date,
                release_precision: game.release_precision,
                store_url: format!("https://store.steampowered.com/app/{}/", id.0),
                from_family: tastes[ranked.from].family.clone(),
                affinity: ranked.affinity,
                tags: specific_tag_names(&game.tags, catalog),
                similar_to: similar.map(|known| game_name(known.id, catalog, inputs.off_catalog)),
                similar_to_id: similar.map(|known| known.id),
                similar_to_known_from: similar.and_then(|known| {
                    known_from(
                        known.id,
                        inputs.signals,
                        inputs.votes,
                        &inputs.corrections.played_elsewhere,
                        inputs.families,
                    )
                }),
                similar_to_multiplier: similar
                    .and_then(|known| inputs.corrections.game_multipliers.get(&known.id))
                    .copied(),
                in_wishlist: inputs.signals.wishlist.contains(&id),
                is_early_access: game.is_early_access,
                liked_developer: ranked.developer.map(str::to_string),
                liked_franchise: ranked.franchise.map(str::to_string),
            }
        })
        .collect();

    let mut next = shown.clone();
    next.extend(games.iter().map(|game| game.id));
    Ok(UpcomingList {
        games,
        family: options.family.clone(),
        shown: next,
    })
}

fn release_order(a: Option<Timestamp>, b: Option<Timestamp>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::*;
    use crate::{
        catalog::{Catalog, Freshness, TagName},
        config::{Config, ResultsConfig},
        corrections::{Ban, Corrections},
        currency::Currency,
        families::Families,
        game::{Game, GameTag, Reviews},
        game_vector::game_vectors,
        off_catalog::OffCatalogGames,
        region::Region,
        signals::{LibraryGame, Signals},
        votes::{Vote, VoteKind, Votes},
    };

    const NOW: Timestamp = Timestamp(1_793_638_800_000);

    fn tags(ids: &[u32]) -> Vec<GameTag> {
        ids.iter()
            .map(|&id| GameTag {
                id: TagId(id),
                weight: 1.0,
            })
            .collect()
    }

    fn game(id: u32, tag: u32) -> Game {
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
            tags: tags(&[tag]),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    fn coming(id: u32, tag: u32, release: Option<i64>) -> UpcomingGame {
        UpcomingGame {
            id: AppId(id),
            name: format!("upcoming {id}"),
            price: None,
            is_early_access: false,
            tags: tags(&[tag]),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: release.map(Timestamp),
            release_precision: ReleasePrecision::Day,
        }
    }

    fn catalog() -> Catalog {
        catalog_of(
            vec![game(1, 1), game(2, 2)],
            vec![
                coming(10, 1, Some(200)),
                coming(11, 2, Some(100)),
                coming(12, 1, None),
                coming(13, 1, Some(50)),
                coming(14, 1, Some(50)),
                coming(15, 3, Some(50)),
                coming(16, 1, Some(50)),
                coming(17, 1, None),
                UpcomingGame {
                    is_early_access: true,
                    ..coming(18, 1, Some(300))
                },
            ],
        )
    }

    fn catalog_of(games: Vec<Game>, upcoming: Vec<UpcomingGame>) -> Catalog {
        let name = |name: &str| TagName {
            english: name.to_string(),
            italian: name.to_string(),
        };
        Catalog::new(
            games,
            BTreeMap::from([
                (TagId(1), name("Puzzle")),
                (TagId(2), name("Racing")),
                (TagId(3), name("Horror")),
            ]),
            BTreeMap::from([(TagId(1), 1.0), (TagId(2), 1.0), (TagId(3), 1.0)]),
            Freshness {
                prices_updated_at: NOW,
                tags_updated_at: NOW,
                region: Region::ITALY,
            },
            Currency::italian(),
        )
        .with_upcoming(upcoming)
    }

    fn list_with(options: &UpcomingOptions, config: &Config) -> Vec<AppId> {
        listed(catalog(), options, config)
            .iter()
            .map(|game| game.id)
            .collect()
    }

    fn listed(
        catalog: Catalog,
        options: &UpcomingOptions,
        config: &Config,
    ) -> Vec<RecommendedUpcoming> {
        let vectors = game_vectors(&catalog);
        let owned = |id: u32, hours: f64| LibraryGame {
            id: AppId(id),
            total_hours: hours,
            last_played: None,
        };
        let signals = Signals {
            read_at: NOW,
            library: vec![owned(1, 20.0), owned(16, 0.0)],
            borrowed: Vec::new(),
            recent: Vec::new(),
            wishlist: vec![AppId(17)],
            followed: Vec::new(),
        };
        let votes = Votes::from([(AppId(13), Vote::new(VoteKind::WouldTry, "2026-11-30"))]);
        let corrections = Corrections {
            hidden_games: BTreeSet::from([AppId(14)]),
            banned_tags: BTreeMap::from([(TagId(3), Ban::Everywhere)]),
            ..Corrections::default()
        };
        let inputs = SearchInputs {
            catalog: &catalog,
            game_vectors: &vectors,
            signals: &signals,
            votes: &votes,
            corrections: &corrections,
            families: &Families::default(),
            off_catalog: &OffCatalogGames::new(),
            config,
        };

        upcoming(&inputs, options, &HashSet::new(), NOW)
            .unwrap()
            .games
    }

    fn list(options: &UpcomingOptions) -> Vec<AppId> {
        list_with(options, &Config::default())
    }

    fn ids(ids: &[u32]) -> Vec<AppId> {
        ids.iter().map(|&id| AppId(id)).collect()
    }

    #[test]
    fn the_best_match_leaves_out_voted_hidden_banned_and_owned_games_but_not_the_wishlist() {
        assert_eq!(
            list(&UpcomingOptions::default()),
            ids(&[10, 12, 17, 18, 11])
        );
    }

    #[test]
    fn the_audience_changes_nothing() {
        let rows = |catalog: Catalog| -> Vec<(AppId, u64)> {
            listed(catalog, &UpcomingOptions::default(), &Config::default())
                .iter()
                .map(|game| (game.id, game.affinity.to_bits()))
                .collect()
        };
        let audience = crate::audience::Audience::new(
            20261212,
            2,
            ids(&[1, 2, 10, 11]),
            vec![1.0, 0.0, 0.0, 1.0, -1.0, 0.5, 1.0, 0.5],
        )
        .unwrap();

        assert_eq!(
            rows(catalog().with_audience(std::sync::Arc::new(audience))),
            rows(catalog())
        );
    }

    #[test]
    fn the_release_date_puts_the_nearest_first_and_the_games_without_a_date_last() {
        let options = UpcomingOptions {
            sort: UpcomingSort::ReleaseDate,
            ..UpcomingOptions::default()
        };
        assert_eq!(list(&options), ids(&[11, 10, 18, 12, 17]));
    }

    #[test]
    fn the_tags_filter_the_upcoming_games() {
        let options = UpcomingOptions {
            tags: vec!["racing".to_string()],
            ..UpcomingOptions::default()
        };
        assert_eq!(list(&options), ids(&[11]));

        let options = UpcomingOptions {
            without_tags: vec!["Puzzle".to_string()],
            ..UpcomingOptions::default()
        };
        assert_eq!(list(&options), ids(&[11]));
    }

    #[test]
    fn early_access_follows_the_option_or_else_the_config() {
        let options = UpcomingOptions {
            without_early_access: Some(true),
            ..UpcomingOptions::default()
        };
        assert_eq!(list(&options), ids(&[10, 12, 17, 11]));

        let config = Config {
            results: ResultsConfig {
                early_access: false,
                ..ResultsConfig::default()
            },
            ..Config::default()
        };
        assert_eq!(
            list_with(&UpcomingOptions::default(), &config),
            ids(&[10, 12, 17, 11])
        );
    }

    #[test]
    fn a_liked_developer_and_a_liked_franchise_each_double_the_affinity() {
        let by = |developers: &[&str], franchises: &[&str], game: UpcomingGame| UpcomingGame {
            developers: developers.iter().map(|name| name.to_string()).collect(),
            franchises: franchises.iter().map(|name| name.to_string()).collect(),
            ..game
        };
        let played = Game {
            developers: vec!["Studio".to_string()],
            franchises: vec!["Saga".to_string(), "Studio".to_string()],
            ..game(1, 1)
        };
        let catalog = catalog_of(
            vec![played, game(2, 2)],
            vec![
                coming(10, 1, Some(50)),
                by(&["studio"], &[], coming(12, 1, Some(300))),
                by(&["Studio"], &["Saga"], coming(19, 1, Some(200))),
                by(&["Saga"], &["Saga"], coming(20, 1, Some(250))),
                by(&["Studio"], &["Studio"], coming(21, 1, Some(260))),
                by(&["Studio"], &["Studio", "Saga"], coming(22, 1, Some(50))),
                by(&["Saga", "Studio"], &["Studio"], coming(23, 1, Some(300))),
            ],
        );

        let games = listed(
            catalog.clone(),
            &UpcomingOptions::default(),
            &Config::default(),
        );

        let order: Vec<u32> = games.iter().map(|game| game.id.0).collect();
        assert_eq!(order, [19, 22, 12, 20, 21, 23, 10]);
        assert_eq!(games[0].affinity, games[2].affinity);
        assert_eq!(games[0].liked_developer.as_deref(), Some("Studio"));
        assert_eq!(games[0].liked_franchise.as_deref(), Some("Saga"));
        assert_eq!(games[1].liked_developer.as_deref(), Some("Studio"));
        assert_eq!(games[1].liked_franchise.as_deref(), Some("Saga"));
        assert_eq!(games[2].liked_developer.as_deref(), Some("studio"));
        assert_eq!(games[2].liked_franchise, None);
        assert_eq!(games[3].liked_developer, None);
        assert_eq!(games[3].liked_franchise.as_deref(), Some("Saga"));
        assert_eq!(games[4].liked_developer.as_deref(), Some("Studio"));
        assert_eq!(games[4].liked_franchise, None);
        assert_eq!(games[5].liked_developer.as_deref(), Some("Studio"));
        assert_eq!(games[5].liked_franchise, None);
        assert_eq!(games[6].liked_developer, None);

        let by_date = UpcomingOptions {
            sort: UpcomingSort::ReleaseDate,
            ..UpcomingOptions::default()
        };
        let order: Vec<u32> = listed(catalog, &by_date, &Config::default())
            .iter()
            .map(|game| game.id.0)
            .collect();
        assert_eq!(order, [22, 10, 19, 20, 21, 12, 23]);
    }

    #[test]
    fn the_limit_cuts_the_list() {
        let options = UpcomingOptions {
            limit: Some(2),
            ..UpcomingOptions::default()
        };
        assert_eq!(list(&options), ids(&[10, 12]));
    }
}
