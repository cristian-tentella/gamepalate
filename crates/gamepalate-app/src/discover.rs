use gamepalate_core::{
    explanation::KnownFrom,
    filters::FilterOptions,
    ids::AppId,
    search::{RecommendedGame, SearchOptions},
    upcoming::{RecommendedUpcoming, UpcomingOptions},
};

use crate::discover_queue::Queue;

/// What Discover opens with, already read from the facade.
#[derive(Debug, Clone)]
pub struct DiscoverStart {
    pub options: SearchOptions,
    pub upcoming: UpcomingOptions,
    /// The saved options, which differ from the ones above when a family was asked for.
    pub saved_options: SearchOptions,
    pub saved_upcoming: UpcomingOptions,
    pub families: Vec<String>,
    pub votes_last_day: usize,
    pub bet_every: usize,
    pub has_upcoming_games: bool,
    pub revision: u64,
}

pub fn discover_options(saved: SearchOptions) -> SearchOptions {
    SearchOptions {
        limit: None,
        filters: FilterOptions {
            without_voted: true,
            ..saved.filters
        },
        ..saved
    }
}

pub fn upcoming_options(saved: UpcomingOptions) -> UpcomingOptions {
    UpcomingOptions {
        limit: None,
        ..saved
    }
}

pub(crate) fn family_options(saved: &SearchOptions, family: &str) -> SearchOptions {
    SearchOptions {
        family: Some(family.to_string()),
        signals_only: false,
        ..saved.clone()
    }
}

pub(crate) fn upcoming_family_options(saved: &UpcomingOptions, family: &str) -> UpcomingOptions {
    UpcomingOptions {
        family: Some(family.to_string()),
        signals_only: false,
        ..saved.clone()
    }
}

/// The game shown, from either side.
#[derive(Debug, Clone, Copy)]
pub enum Shown<'a> {
    Released(&'a RecommendedGame),
    Upcoming(&'a RecommendedUpcoming),
}

impl<'a> Shown<'a> {
    pub fn id(self) -> AppId {
        match self {
            Shown::Released(game) => game.id,
            Shown::Upcoming(game) => game.id,
        }
    }

    pub fn name(self) -> &'a str {
        match self {
            Shown::Released(game) => &game.name,
            Shown::Upcoming(game) => &game.name,
        }
    }

    pub fn store_url(self) -> &'a str {
        match self {
            Shown::Released(game) => &game.store_url,
            Shown::Upcoming(game) => &game.store_url,
        }
    }

    pub fn tags(self) -> &'a [String] {
        match self {
            Shown::Released(game) => &game.tags,
            Shown::Upcoming(game) => &game.tags,
        }
    }

    pub fn bet(self) -> bool {
        matches!(self, Shown::Released(game) if game.bet)
    }

    pub fn has_reviews(self) -> bool {
        matches!(self, Shown::Released(game) if game.reviews.total > 0)
    }

    /// The name of the game it is similar to, its id and how you know it.
    pub fn similar(self) -> (Option<&'a str>, Option<AppId>, Option<&'a KnownFrom>) {
        match self {
            Shown::Released(game) => (
                game.similar_to.as_deref(),
                game.similar_to_id,
                game.similar_to_known_from.as_ref(),
            ),
            Shown::Upcoming(game) => (
                game.similar_to.as_deref(),
                game.similar_to_id,
                game.similar_to_known_from.as_ref(),
            ),
        }
    }
}

pub trait Listed {
    fn id(&self) -> AppId;
    fn similar_to_id(&self) -> Option<AppId>;
}

impl Listed for RecommendedGame {
    fn id(&self) -> AppId {
        self.id
    }

    fn similar_to_id(&self) -> Option<AppId> {
        self.similar_to_id
    }
}

impl Listed for RecommendedUpcoming {
    fn id(&self) -> AppId {
        self.id
    }

    fn similar_to_id(&self) -> Option<AppId> {
        self.similar_to_id
    }
}

/// The games to load ahead: the next ones, those around the game shown, and the games the next
/// ones are similar to.
pub fn ahead_ids<G: Listed, C>(
    queue: &Queue<G, C>,
    ahead: usize,
    behind: usize,
) -> (Vec<AppId>, Vec<AppId>, Vec<AppId>) {
    let ids = |games: &[G]| -> Vec<AppId> { games.iter().map(Listed::id).collect() };
    let similar = queue
        .upcoming(ahead)
        .iter()
        .filter_map(Listed::similar_to_id)
        .collect();

    (
        ids(queue.upcoming(ahead)),
        ids(queue.around(behind, ahead)),
        similar,
    )
}

/// A creator you like of an upcoming game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Creator<'a> {
    Series(&'a str),
    Developer(&'a str),
}

/// Why an upcoming game came up: the series first, then the developer.
pub fn liked_creators<'a>(
    developer: Option<&'a str>,
    franchise: Option<&'a str>,
) -> Vec<Creator<'a>> {
    franchise
        .map(Creator::Series)
        .into_iter()
        .chain(developer.map(Creator::Developer))
        .collect()
}

#[cfg(test)]
mod tests {
    use gamepalate_core::game::{Price, ReleasePrecision, Reviews};

    use super::*;

    #[test]
    fn the_saved_filters_always_leave_out_the_voted_games() {
        let mut saved = SearchOptions {
            limit: Some(5),
            family: Some("Puzzle".to_string()),
            ..SearchOptions::default()
        };
        saved.filters.max_price_cents = Some(1500);

        let options = discover_options(saved);

        assert!(options.filters.without_voted);
        assert_eq!(options.limit, None);
        assert_eq!(options.family.as_deref(), Some("Puzzle"));
        assert_eq!(options.filters.max_price_cents, Some(1500));
    }

    #[test]
    fn opening_from_a_family_keeps_the_other_filters() {
        let saved = SearchOptions {
            signals_only: true,
            filters: FilterOptions {
                max_price_cents: Some(1500),
                ..FilterOptions::default()
            },
            ..SearchOptions::default()
        };

        let options = family_options(&saved, "misteri");

        assert_eq!(options.family.as_deref(), Some("misteri"));
        assert!(!options.signals_only);
        assert_eq!(options.filters.max_price_cents, Some(1500));
    }

    #[test]
    fn an_upcoming_game_has_no_bet_and_no_reviews() {
        let game = coming(7);
        let released = released(1);

        assert!(!Shown::Upcoming(&game).bet());
        assert!(!Shown::Upcoming(&game).has_reviews());
        assert!(Shown::Released(&released).has_reviews());
    }

    #[test]
    fn an_upcoming_game_lists_the_creators_you_like_series_first() {
        assert_eq!(
            liked_creators(Some("Studio"), Some("Saga")),
            [Creator::Series("Saga"), Creator::Developer("Studio")]
        );
        assert_eq!(
            liked_creators(Some("Studio"), None),
            [Creator::Developer("Studio")]
        );
        assert!(liked_creators(None, None).is_empty());
    }

    fn released(id: u32) -> RecommendedGame {
        RecommendedGame {
            position: id as usize,
            id: AppId(id),
            name: format!("Game {id}"),
            price: Price {
                original_cents: 999,
                discount: None,
            },
            store_url: String::new(),
            from_family: None,
            affinity: 1.0,
            tags: Vec::new(),
            similar_to: None,
            similar_to_id: None,
            similar_to_known_from: None,
            similar_to_multiplier: None,
            quality: 1.0,
            reviews: Reviews {
                total: 100,
                positive: 90,
            },
            in_wishlist: false,
            relevance: 1.0,
            bet: true,
        }
    }

    fn coming(id: u32) -> RecommendedUpcoming {
        RecommendedUpcoming {
            position: 1,
            id: AppId(id),
            name: format!("Game {id}"),
            price: None,
            release_date: None,
            release_precision: ReleasePrecision::None,
            store_url: String::new(),
            from_family: None,
            affinity: 1.0,
            tags: Vec::new(),
            similar_to: None,
            similar_to_id: None,
            similar_to_known_from: None,
            similar_to_multiplier: None,
            in_wishlist: false,
            is_early_access: false,
            liked_developer: None,
            liked_franchise: None,
        }
    }
}
