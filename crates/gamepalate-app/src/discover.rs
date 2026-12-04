use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use gamepalate_core::{
    explanation::KnownFrom,
    filters::{Blame, FilterOptions},
    ids::AppId,
    search::{Continuation, Recommendation, RecommendedGame, SearchOptions},
    upcoming::{RecommendedUpcoming, UpcomingOptions},
};

use crate::{RecommendError, discover_queue::Queue};

// One counter for the whole process: a Discover put aside and a new one get the same answers.
static SEARCHES: AtomicU64 = AtomicU64::new(0);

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

/// What Discover asks the facade, with `Gamepalate::discover_answer`.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Recommend {
        search: u64,
        options: SearchOptions,
    },
    RecommendAfter {
        search: u64,
        options: SearchOptions,
        continuation: Continuation,
    },
    SaveOptions(ListOptions),
}

/// What the facade gives back for a `Request`.
#[derive(Debug, Clone)]
pub enum Answer {
    Released(ListAnswer<Recommendation>),
    OptionsSaved(Result<(), Arc<io::Error>>),
}

/// A page of a list, with the number of the search that asked for it.
#[derive(Debug, Clone)]
pub enum ListAnswer<P> {
    First {
        search: u64,
        result: Result<P, RecommendError>,
    },
    Next {
        search: u64,
        result: Result<P, RecommendError>,
    },
}

/// The options of one list, where the side matters: to save them, or to show them in the panel.
#[derive(Debug, Clone, PartialEq)]
pub enum ListOptions {
    Released(SearchOptions),
}

/// What the view has to say or do after a step; the words are its own.
#[derive(Debug, Clone)]
pub enum Event {
    /// The search failed and the options went back to the ones before.
    RolledBack(RecommendError),
    ShowOptions(ListOptions),
    PageFailed(RecommendError),
    OptionsNotSaved(Arc<io::Error>),
}

/// The requests to run and the events to show after one step.
#[derive(Debug, Clone, Default)]
pub struct Effects {
    pub requests: Vec<Request>,
    pub events: Vec<Event>,
}

impl Effects {
    pub fn none() -> Effects {
        Effects::default()
    }

    fn request(request: Request) -> Effects {
        Effects {
            requests: vec![request],
            events: Vec::new(),
        }
    }

    fn event(event: Event) -> Effects {
        Effects {
            requests: Vec::new(),
            events: vec![event],
        }
    }

    fn and(mut self, other: Effects) -> Effects {
        self.requests.extend(other.requests);
        self.events.extend(other.events);
        self
    }
}

/// The answer to saving the options of either list.
pub fn options_saved(result: Result<(), Arc<io::Error>>) -> Effects {
    match result {
        Ok(()) => Effects::none(),
        Err(error) => Effects::event(Event::OptionsNotSaved(error)),
    }
}

/// What changes between the two lists of Discover.
pub trait Listing: Sized {
    type Options: Clone + PartialEq;
    type Game;
    type Continuation: Clone;
    type Page;

    fn find(search: u64, options: &Self::Options) -> Request;
    fn more(search: u64, options: &Self::Options, continuation: &Self::Continuation) -> Request;
    /// The options of Reset filters.
    fn reset(options: &Self::Options) -> Self::Options;
    fn list_options(options: &Self::Options) -> ListOptions;
    fn found(page: Self::Page) -> Found<Self>;
}

/// A page, as the list reads it.
pub struct Found<S: Listing> {
    pub games: Vec<S::Game>,
    pub continuation: S::Continuation,
    pub empty_because: Option<Blame>,
}

/// The released games of the catalog.
pub struct Released;

impl Listing for Released {
    type Options = SearchOptions;
    type Game = RecommendedGame;
    type Continuation = Continuation;
    type Page = Recommendation;

    fn find(search: u64, options: &SearchOptions) -> Request {
        Request::Recommend {
            search,
            options: options.clone(),
        }
    }

    fn more(search: u64, options: &SearchOptions, continuation: &Continuation) -> Request {
        Request::RecommendAfter {
            search,
            options: options.clone(),
            continuation: continuation.clone(),
        }
    }

    // The sort goes back to the default too.
    fn reset(_: &SearchOptions) -> SearchOptions {
        discover_options(SearchOptions::default())
    }

    fn list_options(options: &SearchOptions) -> ListOptions {
        ListOptions::Released(options.clone())
    }

    fn found(page: Recommendation) -> Found<Released> {
        Found {
            games: page.games,
            continuation: page.continuation,
            empty_because: page.empty_because,
        }
    }
}

pub enum ListState<G, C> {
    Loading,
    Ready(Queue<G, C>),
    Failed(RecommendError),
}

/// One list of Discover: its games, its options with their undo, and the search they belong to.
pub struct ResultsModel<S: Listing> {
    options: S::Options,
    undo: Option<S::Options>,
    search: u64,
    // The options changed: saved when the search goes well, undone when it fails.
    updating: bool,
    empty_because: Option<Blame>,
    state: ListState<S::Game, S::Continuation>,
}

impl<S: Listing> ResultsModel<S> {
    /// A list on `options`; when they differ from the `saved` ones it counts as a change.
    pub fn open(options: S::Options, saved: S::Options) -> ResultsModel<S> {
        let changed = options != saved;
        ResultsModel {
            options,
            undo: changed.then_some(saved),
            search: 0,
            updating: changed,
            empty_because: None,
            state: ListState::Loading,
        }
    }

    pub fn options(&self) -> &S::Options {
        &self.options
    }

    pub fn can_undo(&self) -> bool {
        self.undo.is_some()
    }

    pub fn is_updating(&self) -> bool {
        self.updating
    }

    pub fn empty_because(&self) -> Option<&Blame> {
        self.empty_because.as_ref()
    }

    pub fn state(&self) -> &ListState<S::Game, S::Continuation> {
        &self.state
    }

    pub fn queue(&self) -> Option<&Queue<S::Game, S::Continuation>> {
        match &self.state {
            ListState::Ready(queue) => Some(queue),
            ListState::Loading | ListState::Failed(_) => None,
        }
    }

    pub fn current(&self) -> Option<&S::Game> {
        self.queue().and_then(Queue::current)
    }

    /// Searches again with the options of now.
    pub fn find(&mut self) -> Effects {
        self.search = SEARCHES.fetch_add(1, Ordering::Relaxed) + 1;
        Effects::request(S::find(self.search, &self.options))
    }

    /// Searches with `options`, and the options of now become the undo.
    pub fn search(&mut self, options: S::Options) -> Effects {
        self.undo = Some(std::mem::replace(&mut self.options, options));
        self.updating = true;
        self.find()
    }

    pub fn change(&mut self, options: S::Options) -> Effects {
        if options == self.options {
            Effects::none()
        } else {
            self.search(options)
        }
    }

    pub fn reset(&mut self) -> Effects {
        let defaults = S::reset(&self.options);
        if defaults == self.options {
            return Effects::none();
        }
        Effects::event(Event::ShowOptions(S::list_options(&defaults))).and(self.search(defaults))
    }

    pub fn undo(&mut self) -> Effects {
        let Some(previous) = self.undo.clone() else {
            return Effects::none();
        };
        Effects::event(Event::ShowOptions(S::list_options(&previous))).and(self.search(previous))
    }

    pub fn previous(&mut self) {
        if let ListState::Ready(queue) = &mut self.state {
            queue.back();
        }
    }

    /// Moves on to the next game.
    pub fn advance(&mut self) -> Effects {
        let load = match &mut self.state {
            ListState::Ready(queue) => queue.advance(),
            ListState::Loading | ListState::Failed(_) => false,
        };
        self.more_if(load)
    }

    pub fn answer(&mut self, answer: ListAnswer<S::Page>) -> Effects {
        match answer {
            ListAnswer::First { search, .. } | ListAnswer::Next { search, .. }
                if search != self.search =>
            {
                Effects::none()
            }
            ListAnswer::First {
                result: Ok(page), ..
            } => {
                let save = if std::mem::take(&mut self.updating) {
                    Effects::request(Request::SaveOptions(S::list_options(&self.options)))
                } else {
                    Effects::none()
                };
                let found = S::found(page);
                self.empty_because = found.empty_because;
                let mut queue = Queue::new(found.games, found.continuation);
                let load = queue.wants_next();
                self.state = ListState::Ready(queue);
                save.and(self.more_if(load))
            }
            ListAnswer::First {
                result: Err(error), ..
            } => self.failed(error),
            ListAnswer::Next { .. } if self.updating => Effects::none(),
            ListAnswer::Next { result, .. } => {
                let ListState::Ready(queue) = &mut self.state else {
                    return Effects::none();
                };
                match result {
                    Ok(page) => {
                        let found = S::found(page);
                        queue.receive(found.games, found.continuation);
                    }
                    Err(error) => {
                        queue.failed();
                        return Effects::event(Event::PageFailed(error));
                    }
                }
                let load = queue.wants_next();
                self.more_if(load)
            }
        }
    }

    // With a list already shown, a search that changed the options goes back to the ones before.
    fn failed(&mut self, error: RecommendError) -> Effects {
        let updating = std::mem::take(&mut self.updating);
        let shown = matches!(self.state, ListState::Ready(_));
        let previous = self.undo.take().filter(|_| updating && shown);
        let Some(previous) = previous else {
            self.state = ListState::Failed(error);
            return Effects::none();
        };
        self.options = previous;
        let load = match &mut self.state {
            ListState::Ready(queue) => {
                queue.failed();
                queue.wants_next()
            }
            ListState::Loading | ListState::Failed(_) => false,
        };
        Effects {
            requests: Vec::new(),
            events: vec![
                Event::ShowOptions(S::list_options(&self.options)),
                Event::RolledBack(error),
            ],
        }
        .and(self.more_if(load))
    }

    fn more_if(&self, load: bool) -> Effects {
        match &self.state {
            ListState::Ready(queue) if load => {
                Effects::request(S::more(self.search, &self.options, queue.continuation()))
            }
            _ => Effects::none(),
        }
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_core::{
        catalog::Freshness,
        game::{Price, ReleasePrecision, Reviews},
        region::Region,
        search::{SearchError, SortBy},
        timestamp::Timestamp,
    };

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

    #[test]
    fn an_answer_to_an_old_search_changes_nothing() {
        let mut model = opened();
        let old = searched(&model.find());
        let search = searched(&model.find());

        let effects = model.answer(first(old, page(1..=3)));

        assert!(matches!(model.state(), ListState::Loading));
        assert!(effects.requests.is_empty());
        model.answer(first(search, page(1..=3)));
        assert_eq!(model.current().map(|game| game.id), Some(AppId(1)));
    }

    #[test]
    fn the_same_options_ask_for_nothing() {
        let mut model = shown();

        let effects = model.change(model.options().clone());

        assert!(effects.requests.is_empty());
        assert!(!model.can_undo());
    }

    #[test]
    fn new_options_are_saved_once_their_search_goes_well() {
        let mut model = shown();
        let options = sorted(SortBy::Price);

        let effects = model.change(options.clone());
        assert!(!saves(&effects));
        let effects = model.answer(first(searched(&effects), page(4..=6)));

        assert_eq!(
            effects.requests,
            [Request::SaveOptions(ListOptions::Released(options))]
        );
        assert!(!model.is_updating());
        assert!(model.can_undo());
    }

    #[test]
    fn a_failed_search_brings_back_the_options_before() {
        let mut model = shown();
        let before = model.options().clone();

        let effects = model.change(sorted(SortBy::Price));
        let effects = model.answer(failed(searched(&effects)));

        assert_eq!(model.options(), &before);
        assert!(!model.can_undo());
        assert!(matches!(
            effects.events.as_slice(),
            [Event::ShowOptions(ListOptions::Released(options)), Event::RolledBack(_)]
                if *options == before
        ));
        assert_eq!(model.current().map(|game| game.id), Some(AppId(1)));
    }

    #[test]
    fn after_a_failed_search_the_list_asks_again_for_the_page_it_was_waiting_for() {
        let mut model = opened();
        let effects = model.find();
        let effects = model.answer(first(searched(&effects), page(1..=1)));
        model.advance();
        let effects = model.answer(next(more(&effects), Err(error())));
        assert!(effects.requests.is_empty());

        let effects = model.change(sorted(SortBy::Price));
        let effects = model.answer(failed(searched(&effects)));

        assert!(matches!(
            effects.requests.as_slice(),
            [Request::RecommendAfter { .. }]
        ));
    }

    #[test]
    fn a_failed_search_without_a_list_shown_fails_the_list() {
        let mut model = opened();
        let effects = model.change(sorted(SortBy::Price));

        let effects = model.answer(failed(searched(&effects)));

        assert!(matches!(model.state(), ListState::Failed(_)));
        assert!(effects.events.is_empty());
        assert_eq!(model.options(), &sorted(SortBy::Price));
    }

    #[test]
    fn the_next_pages_wait_until_the_options_are_found() {
        let mut model = shown_with(page(1..=2));
        let effects = model.advance();
        let search = more(&effects);
        model.change(sorted(SortBy::Price));

        let effects = model.answer(next(search, Ok(page(3..=4))));

        assert!(effects.requests.is_empty());
        assert_eq!(model.queue().map(|queue| queue.upcoming(5).len()), Some(1));
    }

    #[test]
    fn a_failed_page_says_so() {
        let mut model = shown_with(page(1..=2));
        let effects = model.advance();

        let effects = model.answer(next(more(&effects), Err(error())));

        assert!(matches!(effects.events.as_slice(), [Event::PageFailed(_)]));
    }

    #[test]
    fn reset_goes_back_to_the_defaults_sort_included() {
        let mut model =
            ResultsModel::<Released>::open(sorted(SortBy::Price), sorted(SortBy::Price));

        let effects = model.reset();

        let defaults = discover_options(SearchOptions::default());
        assert_eq!(model.options(), &defaults);
        assert!(matches!(
            effects.events.as_slice(),
            [Event::ShowOptions(ListOptions::Released(options))] if *options == defaults
        ));
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Recommend { .. }]
        ));
        assert!(model.reset().requests.is_empty());
    }

    #[test]
    fn undo_searches_with_the_options_before_and_swaps_them() {
        let mut model = shown();
        let before = model.options().clone();
        model.change(sorted(SortBy::Price));

        let effects = model.undo();

        assert_eq!(model.options(), &before);
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Recommend { options, .. }] if *options == before
        ));
        model.undo();
        assert_eq!(model.options(), &sorted(SortBy::Price));
    }

    #[test]
    fn moving_on_from_the_last_game_asks_for_the_next_page() {
        let mut model = shown_with(page(1..=2));

        let effects = model.advance();

        assert_eq!(model.current().map(|game| game.id), Some(AppId(2)));
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::RecommendAfter { .. }]
        ));
    }

    #[test]
    fn previous_goes_back_to_the_game_before() {
        let mut model = shown();
        model.advance();

        model.previous();

        assert_eq!(model.current().map(|game| game.id), Some(AppId(1)));
    }

    #[test]
    fn opening_on_a_family_undoes_to_the_saved_options_and_saves_the_new_ones() {
        let saved = discover_options(SearchOptions::default());
        let options = family_options(&saved, "misteri");
        let mut model = ResultsModel::<Released>::open(options.clone(), saved.clone());
        assert!(model.can_undo());

        let effects = model.find();
        let effects = model.answer(first(searched(&effects), page(1..=3)));

        assert_eq!(
            effects.requests,
            [Request::SaveOptions(ListOptions::Released(options))]
        );
        model.undo();
        assert_eq!(model.options(), &saved);
    }

    #[test]
    fn a_saved_options_error_is_an_event() {
        let effects = options_saved(Err(Arc::new(io::Error::other("disk full"))));

        assert!(matches!(
            effects.events.as_slice(),
            [Event::OptionsNotSaved(_)]
        ));
        assert!(options_saved(Ok(())).events.is_empty());
    }

    fn opened() -> ResultsModel<Released> {
        let options = discover_options(SearchOptions::default());
        ResultsModel::open(options.clone(), options)
    }

    fn shown() -> ResultsModel<Released> {
        shown_with(page(1..=3))
    }

    fn shown_with(page: Recommendation) -> ResultsModel<Released> {
        let mut model = opened();
        let effects = model.find();
        model.answer(first(searched(&effects), page));
        model
    }

    fn sorted(sort: SortBy) -> SearchOptions {
        SearchOptions {
            sort,
            ..discover_options(SearchOptions::default())
        }
    }

    fn searched(effects: &Effects) -> u64 {
        effects
            .requests
            .iter()
            .find_map(|request| match request {
                Request::Recommend { search, .. } => Some(*search),
                _ => None,
            })
            .expect("a search")
    }

    fn more(effects: &Effects) -> u64 {
        effects
            .requests
            .iter()
            .find_map(|request| match request {
                Request::RecommendAfter { search, .. } => Some(*search),
                _ => None,
            })
            .expect("a next page")
    }

    fn saves(effects: &Effects) -> bool {
        effects
            .requests
            .iter()
            .any(|request| matches!(request, Request::SaveOptions(_)))
    }

    fn first(search: u64, page: Recommendation) -> ListAnswer<Recommendation> {
        ListAnswer::First {
            search,
            result: Ok(page),
        }
    }

    fn failed(search: u64) -> ListAnswer<Recommendation> {
        ListAnswer::First {
            search,
            result: Err(error()),
        }
    }

    fn next(
        search: u64,
        result: Result<Recommendation, RecommendError>,
    ) -> ListAnswer<Recommendation> {
        ListAnswer::Next { search, result }
    }

    fn error() -> RecommendError {
        RecommendError(SearchError::EmptySignalsProfile)
    }

    fn page(ids: std::ops::RangeInclusive<u32>) -> Recommendation {
        Recommendation {
            games: ids.map(released).collect(),
            family: None,
            saved_signals_from: Timestamp(0),
            freshness: Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            stale_prices: false,
            empty_because: None,
            without_vote_model: false,
            continuation: Continuation::default(),
        }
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
