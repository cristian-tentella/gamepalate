use std::{
    collections::{BTreeSet, HashMap, HashSet},
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use gamepalate_core::{
    explanation::KnownFrom,
    filters::{Blame, FilterOptions, Loosening, LooseningKind},
    ids::AppId,
    lists::ListId,
    search::{Continuation, NEW_DAYS, RUNNING_LOW, Recommendation, RecommendedGame, SearchOptions},
    upcoming::{RecommendedUpcoming, UpcomingList, UpcomingOptions},
    votes::VoteKind,
};

use crate::{
    ListError, NoteError, PlayedElsewhereError, RecommendError, SaveChange, SaveError, VoteError,
    discover_queue::Queue, note_text,
};

// One counter for the whole process: a Discover put aside and a new one get the same answers.
// It numbers the searches and the changes to Save.
static SEARCHES: AtomicU64 = AtomicU64::new(0);

/// What Discover opens with, already read from the facade.
#[derive(Debug, Clone)]
pub struct DiscoverStart {
    pub options: SearchOptions,
    pub new: SearchOptions,
    pub upcoming: UpcomingOptions,
    /// The saved options, which differ from the ones above when a family was asked for.
    pub saved_options: SearchOptions,
    pub saved_new: SearchOptions,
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

/// The options New starts from the first time: those of Released, with the minimum reviews
/// of New and no release years (scheda 83).
pub fn new_options(released: &SearchOptions) -> SearchOptions {
    SearchOptions {
        filters: FilterOptions {
            min_reviews: Some(NEW_MIN_REVIEWS),
            release_from_year: None,
            release_to_year: None,
            released_within_days: None,
            ..released.filters.clone()
        },
        ..released.clone()
    }
}

/// The saved options of New, or a copy of those of Released while there are none.
pub(crate) fn saved_new_options(
    saved: Option<SearchOptions>,
    released: &SearchOptions,
) -> SearchOptions {
    match saved {
        Some(saved) => without_window(discover_options(saved)),
        None => new_options(released),
    }
}

/// The options of New as they are kept: the window is added when it searches.
pub(crate) fn without_window(options: SearchOptions) -> SearchOptions {
    SearchOptions {
        filters: FilterOptions {
            released_within_days: None,
            ..options.filters
        },
        ..options
    }
}

// What a search of New asks for: the last `NEW_DAYS` days, whatever the years say.
fn within_window(options: &SearchOptions) -> SearchOptions {
    SearchOptions {
        filters: FilterOptions {
            release_from_year: None,
            release_to_year: None,
            released_within_days: Some(NEW_DAYS),
            ..options.filters.clone()
        },
        ..options.clone()
    }
}

/// The minimum reviews New starts with: a game just out has few.
pub const NEW_MIN_REVIEWS: u32 = 100;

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
    Upcoming {
        search: u64,
        options: UpcomingOptions,
    },
    UpcomingAfter {
        search: u64,
        options: UpcomingOptions,
        shown: HashSet<AppId>,
    },
    SaveOptions(ListOptions),
    Vote {
        id: AppId,
        kind: VoteKind,
        bet: bool,
        note: Option<String>,
    },
    /// Changes the note of the vote of a game saved here.
    SetNote {
        id: AppId,
        note: Option<String>,
    },
    /// Marks the game played elsewhere; `name` comes back with the answer.
    Played {
        id: AppId,
        name: String,
    },
    UndoPlayed {
        id: AppId,
    },
    Save(Saving),
    CreateList {
        id: AppId,
        name: String,
    },
}

/// A change to Save on its way.
#[derive(Debug, Clone, PartialEq)]
pub struct Saving {
    pub number: u64,
    pub id: AppId,
    pub change: SaveChange,
    pub bet: bool,
    pub note: Option<String>,
    /// The lists of the game saved here before the change, to go back to if it fails.
    pub before: Option<BTreeSet<ListId>>,
}

/// What the facade gives back for a `Request`.
#[derive(Debug, Clone)]
pub enum Answer {
    Released(ListAnswer<Recommendation>),
    Upcoming(ListAnswer<UpcomingList>),
    OptionsSaved(Result<(), Arc<io::Error>>),
    Voted {
        kind: VoteKind,
        result: Result<(), Arc<VoteError>>,
        votes_last_day: usize,
    },
    /// The answer says whether the game was played elsewhere before.
    Played {
        name: String,
        result: Result<bool, Arc<PlayedElsewhereError>>,
    },
    PlayedUndone(Result<(), Arc<PlayedElsewhereError>>),
    Saved {
        save: Saving,
        /// The lists of the game after the change, None when it is not saved.
        result: Result<Option<BTreeSet<ListId>>, Arc<SaveError>>,
        votes_last_day: usize,
    },
    ListCreated {
        id: AppId,
        result: Result<ListId, Arc<ListError>>,
    },
    NoteSet(Result<(), Arc<NoteError>>),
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

impl<P> ListAnswer<P> {
    pub fn search(&self) -> u64 {
        match self {
            ListAnswer::First { search, .. } | ListAnswer::Next { search, .. } => *search,
        }
    }
}

/// The options of one list, where the side matters: to save them, or to show them in the panel.
#[derive(Debug, Clone, PartialEq)]
pub enum ListOptions {
    Released(SearchOptions),
    New(SearchOptions),
    Upcoming(UpcomingOptions),
}

/// What the view has to say or do after a step; the words are its own.
#[derive(Debug, Clone)]
pub enum Event {
    /// The search failed and the options went back to the ones before.
    RolledBack(RecommendError),
    ShowOptions(ListOptions),
    PageFailed(RecommendError),
    OptionsNotSaved(Arc<io::Error>),
    /// The side changed: the filters panel closes.
    ClosePanel,
    /// A vote other than Later was given.
    Voted {
        name: String,
        kind: VoteKind,
    },
    MarkedPlayed,
    PlayedSaved {
        name: String,
        can_undo: bool,
    },
    PlayedUndone,
    /// Save changed on the game shown; a newly saved game also moves on and closes the menu.
    SaveChanged {
        name: String,
        change: SaveChange,
        newly_saved: bool,
    },
    ListCreated,
    ListRefused(Arc<ListError>),
    ActionFailed(ActionError),
}

/// Why an action on the game shown did not go through.
#[derive(Debug, Clone)]
pub enum ActionError {
    Vote(Arc<VoteError>),
    Played(Arc<PlayedElsewhereError>),
    Save(Arc<SaveError>),
    Note(Arc<NoteError>),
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
    fn family(options: &mut Self::Options) -> &mut Option<String>;
    fn found(page: Self::Page) -> Found<Self>;
}

/// A page, as the list reads it.
pub struct Found<S: Listing> {
    pub games: Vec<S::Game>,
    pub continuation: S::Continuation,
    pub empty_because: Option<Blame>,
    /// The games that pass the filters and no page before showed, this page included. Upcoming
    /// has no such count: 0.
    pub left: usize,
    pub loosenings: Vec<Loosening>,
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

    fn family(options: &mut SearchOptions) -> &mut Option<String> {
        &mut options.family
    }

    fn found(page: Recommendation) -> Found<Released> {
        Found {
            games: page.games,
            continuation: page.continuation,
            empty_because: page.empty_because,
            left: page.left,
            loosenings: page.loosenings,
        }
    }
}

/// The released games that came out in the last `NEW_DAYS` days. It searches as Released does,
/// with its own options and the window added to each request; the answers come back as
/// `Answer::Released`, and the number of the search says which list they belong to.
pub struct New;

impl Listing for New {
    type Options = SearchOptions;
    type Game = RecommendedGame;
    type Continuation = Continuation;
    type Page = Recommendation;

    fn find(search: u64, options: &SearchOptions) -> Request {
        Request::Recommend {
            search,
            options: within_window(options),
        }
    }

    fn more(search: u64, options: &SearchOptions, continuation: &Continuation) -> Request {
        Request::RecommendAfter {
            search,
            options: within_window(options),
            continuation: continuation.clone(),
        }
    }

    // The sort goes back to the default too.
    fn reset(_: &SearchOptions) -> SearchOptions {
        new_options(&discover_options(SearchOptions::default()))
    }

    fn list_options(options: &SearchOptions) -> ListOptions {
        ListOptions::New(options.clone())
    }

    fn family(options: &mut SearchOptions) -> &mut Option<String> {
        &mut options.family
    }

    fn found(page: Recommendation) -> Found<New> {
        Found {
            games: page.games,
            continuation: page.continuation,
            empty_because: page.empty_because,
            left: page.left,
            loosenings: page.loosenings,
        }
    }
}

/// The games of the catalog still to come out.
pub struct Upcoming;

impl Listing for Upcoming {
    type Options = UpcomingOptions;
    type Game = RecommendedUpcoming;
    type Continuation = HashSet<AppId>;
    type Page = UpcomingList;

    fn find(search: u64, options: &UpcomingOptions) -> Request {
        Request::Upcoming {
            search,
            options: options.clone(),
        }
    }

    fn more(search: u64, options: &UpcomingOptions, shown: &HashSet<AppId>) -> Request {
        Request::UpcomingAfter {
            search,
            options: options.clone(),
            shown: shown.clone(),
        }
    }

    // The sort stays.
    fn reset(options: &UpcomingOptions) -> UpcomingOptions {
        UpcomingOptions {
            sort: options.sort,
            ..UpcomingOptions::default()
        }
    }

    fn list_options(options: &UpcomingOptions) -> ListOptions {
        ListOptions::Upcoming(options.clone())
    }

    fn family(options: &mut UpcomingOptions) -> &mut Option<String> {
        &mut options.family
    }

    fn found(page: UpcomingList) -> Found<Upcoming> {
        Found {
            games: page.games,
            continuation: page.shown,
            empty_because: None,
            left: 0,
            loosenings: Vec::new(),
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
    // From the last page that came, None before the first
    left: Option<usize>,
    loosenings: Vec<Loosening>,
    state: ListState<S::Game, S::Continuation>,
}

/// A page of a list that its search takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    First,
    Next,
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
            left: None,
            loosenings: Vec::new(),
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

    /// The games that pass the filters and no page showed yet, this page included; None until
    /// the first page comes.
    pub fn left(&self) -> Option<usize> {
        self.left
    }

    /// The ways to widen the filters, from the last page.
    pub fn loosenings(&self) -> &[Loosening] {
        &self.loosenings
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

    // A family that is gone gives way to the saved one, which follows renames. It is not a
    // change of the options: nothing to undo or save.
    fn keep_family(&mut self, families: &[String], saved: Option<String>) {
        let family = S::family(&mut self.options);
        if family.as_ref().is_some_and(|name| !families.contains(name)) {
            *family = saved.filter(|name| families.contains(name));
        }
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

    // What `answer` will do with a page: Some when it takes it.
    fn arrival(&self, answer: &ListAnswer<S::Page>) -> Option<Arrival> {
        match answer {
            ListAnswer::First { search, result } if *search == self.search => {
                result.is_ok().then_some(Arrival::First)
            }
            ListAnswer::Next { search, result } if *search == self.search => {
                (result.is_ok() && !self.updating && self.queue().is_some())
                    .then_some(Arrival::Next)
            }
            _ => None,
        }
    }

    fn owns(&self, search: u64) -> bool {
        self.search == search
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
                self.left = Some(found.left);
                self.loosenings = found.loosenings;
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
                        self.left = Some(found.left);
                        self.loosenings = found.loosenings;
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

/// The three sets of games of Discover: the catalog, the games of the catalog that came out
/// lately, and the games still to come out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Released,
    New,
    Upcoming,
}

/// What the player can do with the game shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Vote(VoteKind),
    Later,
    Played,
    Save,
}

/// Upcoming has only Would try and Not for me.
pub fn acts_on(side: Side, action: Action) -> bool {
    side != Side::Upcoming
        || matches!(
            action,
            Action::Vote(VoteKind::WouldTry | VoteKind::NotForMe)
        )
}

/// What `DiscoverModel` receives from the view.
#[derive(Debug, Clone)]
pub enum Input {
    Side(Side),
    /// Searches only when the options differ from the ones of now.
    Change(ListOptions),
    /// The Search of the filters panel.
    Search(ListOptions),
    /// Reset, Undo and Previous act on the side shown.
    Reset,
    Undo,
    Previous,
    /// Closes the page at the end of Released, until the next search of Released.
    KeepGoing,
    /// A way to widen the filters of Released, from the page at the end.
    Loosen(LooseningKind),
    /// The actions on the game shown; Save and the new list name the game of the menu.
    Vote(VoteKind),
    Later,
    Played,
    UndoPlayed,
    /// The note of the game shown, as written; empty takes it away.
    Note(String),
    Save {
        id: AppId,
        change: SaveChange,
    },
    CreateList {
        id: AppId,
        name: String,
    },
    Answer(Answer),
    /// Another page takes the place of Discover, with the facade at this revision.
    Left {
        revision: u64,
    },
    /// Back on Discover, with what the facade has now: `Gamepalate::discover_start(None)`.
    Returned(Box<DiscoverStart>),
    /// A new facade took the place of the one at the revision `old`.
    Replaced {
        old: Option<u64>,
        revision: u64,
        has_upcoming_games: bool,
    },
}

/// Why the side shown has no games, and whether its last change can be undone.
#[derive(Debug, Clone, Copy)]
pub enum Empty<'a> {
    Released {
        because: Option<&'a Blame>,
        can_undo: bool,
    },
    /// The catalog has no upcoming games: they come with its next update.
    NoUpcomingGames,
    /// No upcoming game passes the filters.
    NoUpcomingMatch { can_undo: bool },
}

/// The page that takes the place of the game when Released is running low: how many games are
/// left, and where to find more.
#[derive(Debug, Clone, Copy)]
pub struct RunningLow<'a> {
    /// The games that pass the filters and no page showed yet; 0 when none does.
    pub left: usize,
    /// The games of New, None until its first page comes.
    pub new_games: Option<usize>,
    /// The ways to widen the filters, the biggest first.
    pub loosenings: &'a [Loosening],
}

// The page at the end of Released. The game shown stays when the list runs low in the middle of
// a session: the page comes with the next game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Closed,
    Coming,
    Open,
    // Keep going: closed until the next search of Released
    Kept,
}

/// The note of the game shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverNote<'a> {
    /// Written before the vote, and sent with it.
    Pending(&'a str),
    /// On the vote of a game saved here.
    Saved(&'a str),
}

#[derive(Debug, Clone, PartialEq)]
struct ShownNote {
    id: AppId,
    text: String,
    saved: bool,
}

/// Discover without its view: the three lists and the one shown.
pub struct DiscoverModel {
    side: Side,
    released: ResultsModel<Released>,
    fresh: ResultsModel<New>,
    upcoming: ResultsModel<Upcoming>,
    // Upcoming is searched the first time it is shown, New too or when Released runs low
    upcoming_opened: bool,
    new_opened: bool,
    ending: Ending,
    // The side where each game was last given a vote, Later, Played or Save: the other of
    // Released and New does not show it from a page loaded before
    acted_on: HashMap<AppId, Side>,
    families: Vec<String>,
    votes_last_day: usize,
    bet_every: usize,
    has_upcoming_games: bool,
    // The revision of the facade when Discover left, None when it must renew anyway
    revision: Option<u64>,
    votes_this_session: usize,
    // The game marked played elsewhere that Undo gives back
    played: Option<AppId>,
    // The games saved here and their lists, so Back finds them as they were left
    saved: HashMap<AppId, BTreeSet<ListId>>,
    // The last change to Save of each game: only its answer has the lists of now
    saving: HashMap<AppId, u64>,
    // The note of the game shown: it goes with its vote, and is lost when another game is shown
    note: Option<ShownNote>,
}

impl DiscoverModel {
    /// Opens on Released, and searches only that.
    pub fn open(start: DiscoverStart) -> (DiscoverModel, Effects) {
        let mut model = DiscoverModel {
            side: Side::Released,
            released: ResultsModel::open(start.options, start.saved_options),
            fresh: ResultsModel::open(start.new, start.saved_new),
            upcoming: ResultsModel::open(start.upcoming, start.saved_upcoming),
            upcoming_opened: false,
            new_opened: false,
            ending: Ending::Closed,
            acted_on: HashMap::new(),
            families: start.families,
            votes_last_day: start.votes_last_day,
            bet_every: start.bet_every,
            has_upcoming_games: start.has_upcoming_games,
            revision: None,
            votes_this_session: 0,
            played: None,
            saved: HashMap::new(),
            saving: HashMap::new(),
            note: None,
        };
        let effects = model.released.find();

        (model, effects)
    }

    pub fn update(&mut self, input: Input) -> Effects {
        let effects = self.step(input);
        let shown = self.current().map(|game| game.id());
        if self
            .note
            .as_ref()
            .is_some_and(|note| Some(note.id) != shown)
        {
            self.note = None;
        }
        effects
    }

    fn step(&mut self, input: Input) -> Effects {
        match input {
            Input::Side(side) => self.choose_side(side),
            Input::Change(ListOptions::Released(options)) => self.released.change(options),
            Input::Change(ListOptions::New(options)) => self.fresh.change(options),
            Input::Change(ListOptions::Upcoming(options)) => self.upcoming.change(options),
            Input::Search(ListOptions::Released(options)) => self.released.search(options),
            Input::Search(ListOptions::New(options)) => self.fresh.search(options),
            Input::Search(ListOptions::Upcoming(options)) => self.upcoming.search(options),
            Input::Reset => match self.side {
                Side::Released => self.released.reset(),
                Side::New => self.fresh.reset(),
                Side::Upcoming => self.upcoming.reset(),
            },
            Input::Undo => match self.side {
                Side::Released => self.released.undo(),
                Side::New => self.fresh.undo(),
                Side::Upcoming => self.upcoming.undo(),
            },
            // With the page at the end shown there is no game to go back from.
            Input::Previous => {
                if self.running_low().is_none() {
                    match self.side {
                        Side::Released => self.released.previous(),
                        Side::New => self.fresh.previous(),
                        Side::Upcoming => self.upcoming.previous(),
                    }
                }
                Effects::none()
            }
            Input::KeepGoing => {
                if self.ending == Ending::Open {
                    self.ending = Ending::Kept;
                }
                Effects::none()
            }
            Input::Loosen(kind) => self.loosen(kind),
            Input::Vote(VoteKind::Later) | Input::Later => self.later(),
            Input::Vote(kind) => self.vote(kind),
            Input::Played => self.mark_played(),
            Input::UndoPlayed => match self.played.take() {
                Some(id) => Effects::request(Request::UndoPlayed { id }),
                None => Effects::none(),
            },
            Input::Note(text) => self.write_note(&text),
            Input::Save { id, change } => self.save(id, change),
            Input::CreateList { id, name } => {
                if self.shown_for(Action::Save).map(Shown::id) == Some(id) {
                    Effects::request(Request::CreateList { id, name })
                } else {
                    Effects::none()
                }
            }
            Input::Answer(Answer::Voted {
                kind,
                result,
                votes_last_day,
            }) => match result {
                Ok(()) => {
                    if kind != VoteKind::Later {
                        self.count_vote(votes_last_day);
                    }
                    Effects::none()
                }
                Err(error) => Effects::event(Event::ActionFailed(ActionError::Vote(error))),
            },
            Input::Answer(Answer::NoteSet(result)) => match result {
                Ok(()) => Effects::none(),
                Err(error) => Effects::event(Event::ActionFailed(ActionError::Note(error))),
            },
            Input::Answer(Answer::Played { name, result }) => self.played_saved(name, result),
            Input::Answer(Answer::PlayedUndone(result)) => Effects::event(match result {
                Ok(()) => Event::PlayedUndone,
                Err(error) => Event::ActionFailed(ActionError::Played(error)),
            }),
            Input::Answer(Answer::Saved {
                save,
                result,
                votes_last_day,
            }) => self.save_done(save, result, votes_last_day),
            Input::Answer(Answer::ListCreated { id, result }) => match result {
                Ok(list) => {
                    Effects::event(Event::ListCreated).and(self.save(id, SaveChange::AddTo(list)))
                }
                Err(error) => Effects::event(Event::ListRefused(error)),
            },
            Input::Answer(Answer::Released(answer)) => {
                if self.fresh.owns(answer.search()) {
                    self.fresh_answer(answer)
                } else {
                    self.released_answer(answer)
                }
            }
            Input::Answer(Answer::Upcoming(answer)) => self.upcoming.answer(answer),
            Input::Answer(Answer::OptionsSaved(result)) => options_saved(result),
            Input::Left { revision } => {
                self.revision = Some(revision);
                Effects::none()
            }
            Input::Returned(now) => self.returned(*now),
            Input::Replaced {
                old,
                revision,
                has_upcoming_games,
            } => {
                // The revisions of two facades do not compare with each other.
                let unchanged = self.revision.is_some() && self.revision == old;
                self.revision = unchanged.then_some(revision);
                self.has_upcoming_games = has_upcoming_games;
                Effects::none()
            }
        }
    }

    pub fn side(&self) -> Side {
        self.side
    }

    pub fn released(&self) -> &ResultsModel<Released> {
        &self.released
    }

    pub fn fresh(&self) -> &ResultsModel<New> {
        &self.fresh
    }

    pub fn upcoming(&self) -> &ResultsModel<Upcoming> {
        &self.upcoming
    }

    pub fn families(&self) -> &[String] {
        &self.families
    }

    pub fn votes_last_day(&self) -> usize {
        self.votes_last_day
    }

    pub fn bet_every(&self) -> usize {
        self.bet_every
    }

    pub fn votes_this_session(&self) -> usize {
        self.votes_this_session
    }

    /// The lists of a game saved here, None when it is not.
    pub fn saved_lists(&self, id: AppId) -> Option<&BTreeSet<ListId>> {
        self.saved.get(&id)
    }

    /// The note of the game shown, if it has one.
    pub fn note(&self) -> Option<DiscoverNote<'_>> {
        let note = self.note.as_ref()?;
        Some(match note.saved {
            true => DiscoverNote::Saved(&note.text),
            false => DiscoverNote::Pending(&note.text),
        })
    }

    /// The game shown, from the side shown; none while the page at the end takes its place.
    pub fn current(&self) -> Option<Shown<'_>> {
        self.listed().filter(|_| self.running_low().is_none())
    }

    // The game of the list of the side shown, hidden by the page at the end or not.
    fn listed(&self) -> Option<Shown<'_>> {
        match self.side {
            Side::Released => self.released.current().map(Shown::Released),
            Side::New => self.fresh.current().map(Shown::Released),
            Side::Upcoming => self.upcoming.current().map(Shown::Upcoming),
        }
    }

    /// The page that takes the place of the game when Released runs low (scheda 83): fewer than
    /// `RUNNING_LOW` games pass the filters and no page showed. None when the game is shown:
    /// before the list runs low, after Keep going, on another side, or when there is no way to
    /// find more.
    pub fn running_low(&self) -> Option<RunningLow<'_>> {
        if self.side != Side::Released || self.ending != Ending::Open {
            return None;
        }
        self.released.queue()?;
        let left = self.released.left()?;
        let new_games = self.fresh.left();
        let new_has_games = match new_games {
            Some(games) => games > 0,
            None => !matches!(self.fresh.state(), ListState::Failed(_)),
        };
        let loosenings = self.released.loosenings();

        (new_has_games || !loosenings.is_empty()).then_some(RunningLow {
            left,
            new_games,
            loosenings,
        })
    }

    /// The `ahead_ids` of the side shown, None without a list.
    pub fn ahead_ids(
        &self,
        ahead: usize,
        behind: usize,
    ) -> Option<(Vec<AppId>, Vec<AppId>, Vec<AppId>)> {
        match self.side {
            Side::Released => self
                .released
                .queue()
                .map(|queue| ahead_ids(queue, ahead, behind)),
            Side::New => self
                .fresh
                .queue()
                .map(|queue| ahead_ids(queue, ahead, behind)),
            Side::Upcoming => self
                .upcoming
                .queue()
                .map(|queue| ahead_ids(queue, ahead, behind)),
        }
    }

    pub fn empty(&self) -> Empty<'_> {
        match self.side {
            Side::Released => Empty::Released {
                because: self.released.empty_because(),
                can_undo: self.released.can_undo(),
            },
            // New says it as Released does, with its own filter to blame.
            Side::New => Empty::Released {
                because: self.fresh.empty_because(),
                can_undo: self.fresh.can_undo(),
            },
            Side::Upcoming if !self.has_upcoming_games => Empty::NoUpcomingGames,
            Side::Upcoming => Empty::NoUpcomingMatch {
                can_undo: self.upcoming.can_undo(),
            },
        }
    }

    // The game shown, when its side takes the action.
    fn shown_for(&self, action: Action) -> Option<Shown<'_>> {
        self.current().filter(|_| acts_on(self.side, action))
    }

    // Moves on from the game acted on to the next of the side shown.
    fn advance(&mut self) -> Effects {
        if let Some(id) = self.listed().map(Shown::id) {
            self.acted_on.insert(id, self.side);
        }
        let effects = self.advance_list();
        if self.side == Side::Released && self.ending == Ending::Coming {
            self.ending = Ending::Open;
        }

        effects.and(self.skip_acted_on())
    }

    fn advance_list(&mut self) -> Effects {
        match self.side {
            Side::Released => self.released.advance(),
            Side::New => self.fresh.advance(),
            Side::Upcoming => self.upcoming.advance(),
        }
    }

    // A game that got a vote on the other of Released and New comes up in a page loaded before
    // that: it is passed over.
    fn skip_acted_on(&mut self) -> Effects {
        let mut effects = Effects::none();
        while let Some(id) = self.listed().map(Shown::id) {
            let elsewhere = self.acted_on.get(&id).is_some_and(|side| {
                *side != self.side && matches!(side, Side::Released | Side::New)
            });
            if !elsewhere || self.side == Side::Upcoming {
                break;
            }
            effects = effects.and(self.advance_list());
            if self.listed().map(Shown::id) == Some(id) {
                break;
            }
        }
        effects
    }

    fn released_answer(&mut self, answer: ListAnswer<Recommendation>) -> Effects {
        let arrival = self.released.arrival(&answer);
        let mut effects = self.released.answer(answer);
        let low = self.released.left().is_some_and(|left| left < RUNNING_LOW);
        match (arrival, self.ending) {
            (Some(Arrival::First), _) => {
                self.ending = if low { Ending::Open } else { Ending::Closed };
            }
            (Some(Arrival::Next), Ending::Closed) if low => self.ending = Ending::Coming,
            _ => {}
        }
        // New is searched once, ahead of time, so the page at the end can count its games.
        if low && !self.new_opened {
            self.new_opened = true;
            effects = effects.and(self.fresh.find());
        }
        if self.side == Side::Released {
            effects = effects.and(self.skip_acted_on());
        }
        effects
    }

    fn fresh_answer(&mut self, answer: ListAnswer<Recommendation>) -> Effects {
        let effects = self.fresh.answer(answer);
        if self.side == Side::New {
            effects.and(self.skip_acted_on())
        } else {
            effects
        }
    }

    // Widens the filters of Released by one of the steps the page offers, as the panel would.
    fn loosen(&mut self, kind: LooseningKind) -> Effects {
        if !self
            .released
            .loosenings()
            .iter()
            .any(|step| step.kind == kind)
        {
            return Effects::none();
        }
        let mut options = self.released.options().clone();
        match kind {
            LooseningKind::MinReviews(reviews) => options.filters.min_reviews = Some(reviews),
            LooseningKind::MinPositivePercent(percent) => {
                options.filters.min_positive_percent = Some(percent);
            }
            LooseningKind::AnyReleaseYear => {
                options.filters.release_from_year = None;
                options.filters.release_to_year = None;
            }
        }

        self.released.search(options)
    }

    // A game with a vote here sends its note at once; any other keeps it for its vote.
    fn write_note(&mut self, text: &str) -> Effects {
        let Some(id) = self.current().map(|game| game.id()) else {
            return Effects::none();
        };
        let note = note_text(text);
        let saved = self.saved.contains_key(&id);
        self.note = note.clone().map(|text| ShownNote { id, text, saved });
        if saved {
            Effects::request(Request::SetNote { id, note })
        } else {
            Effects::none()
        }
    }

    // The note to send with the vote of the game `id`; one already on the vote stays there.
    fn take_note(&mut self, id: AppId) -> Option<String> {
        let note = self.note.take_if(|note| note.id == id)?;
        (!note.saved).then_some(note.text)
    }

    fn vote(&mut self, kind: VoteKind) -> Effects {
        let Some(game) = self.shown_for(Action::Vote(kind)) else {
            return Effects::none();
        };
        let (id, name, bet) = (game.id(), game.name().to_string(), game.bet());
        if kind != VoteKind::WouldTry {
            self.saved.remove(&id);
        }

        let note = self.take_note(id);

        Effects::request(Request::Vote {
            id,
            kind,
            bet,
            note,
        })
        .and(Effects::event(Event::Voted { name, kind }))
        .and(self.advance())
    }

    fn later(&mut self) -> Effects {
        let Some(game) = self.shown_for(Action::Later) else {
            return Effects::none();
        };
        let (id, bet) = (game.id(), game.bet());
        self.saved.remove(&id);
        let note = self.take_note(id);

        Effects::request(Request::Vote {
            id,
            kind: VoteKind::Later,
            bet,
            note,
        })
        .and(self.advance())
    }

    fn mark_played(&mut self) -> Effects {
        let Some(game) = self.shown_for(Action::Played) else {
            return Effects::none();
        };
        let (id, name) = (game.id(), game.name().to_string());
        self.played = Some(id);
        self.saved.remove(&id);
        self.note = None;

        Effects::request(Request::Played { id, name })
            .and(Effects::event(Event::MarkedPlayed))
            .and(self.advance())
    }

    fn played_saved(
        &mut self,
        name: String,
        result: Result<bool, Arc<PlayedElsewhereError>>,
    ) -> Effects {
        match result {
            Ok(before) => {
                self.votes_this_session += 1;
                // Already played elsewhere: there is nothing to undo.
                if before {
                    self.played = None;
                }
                Effects::event(Event::PlayedSaved {
                    name,
                    can_undo: !before,
                })
            }
            Err(error) => {
                self.played = None;
                Effects::event(Event::ActionFailed(ActionError::Played(error)))
            }
        }
    }

    // A game that is saved moves on to the next, as a vote does; one that had it already stays.
    fn save(&mut self, id: AppId, change: SaveChange) -> Effects {
        let Some(game) = self.shown_for(Action::Save).filter(|game| game.id() == id) else {
            return Effects::none();
        };
        let (name, bet) = (game.name().to_string(), game.bet());
        let before = self.saved.get(&id).cloned();
        let newly_saved = moves_on(before.as_ref(), change);
        let note = if newly_saved {
            self.take_note(id)
        } else {
            None
        };
        change_saved(&mut self.saved, id, change);
        let number = SEARCHES.fetch_add(1, Ordering::Relaxed) + 1;
        self.saving.insert(id, number);
        let effects = Effects::request(Request::Save(Saving {
            number,
            id,
            change,
            bet,
            note,
            before,
        }))
        .and(Effects::event(Event::SaveChanged {
            name,
            change,
            newly_saved,
        }));
        if newly_saved {
            effects.and(self.advance())
        } else {
            effects
        }
    }

    fn save_done(
        &mut self,
        save: Saving,
        result: Result<Option<BTreeSet<ListId>>, Arc<SaveError>>,
        votes_last_day: usize,
    ) -> Effects {
        let latest = self.saving.get(&save.id) == Some(&save.number);
        match result {
            Ok(lists) => {
                if moves_on(save.before.as_ref(), save.change) {
                    self.count_vote(votes_last_day);
                }
                // An older answer would undo a change still on its way.
                if latest {
                    set_saved(&mut self.saved, save.id, lists);
                }
                Effects::none()
            }
            Err(error) => {
                set_saved(&mut self.saved, save.id, save.before);
                Effects::event(Event::ActionFailed(ActionError::Save(error)))
            }
        }
    }

    fn count_vote(&mut self, votes_last_day: usize) {
        self.votes_this_session += 1;
        self.votes_last_day = votes_last_day;
    }

    // Each list keeps its games and the one shown.
    fn choose_side(&mut self, side: Side) -> Effects {
        self.side = side;
        let find = match side {
            Side::New if !self.new_opened => {
                self.new_opened = true;
                self.fresh.find()
            }
            Side::Upcoming if !self.upcoming_opened => {
                self.upcoming_opened = true;
                self.upcoming.find()
            }
            Side::Released | Side::New | Side::Upcoming => Effects::none(),
        };

        Effects::event(Event::ClosePanel)
            .and(find)
            .and(self.skip_acted_on())
    }

    // The games start again from the first, and the game shown stays until they are ready.
    fn returned(&mut self, now: DiscoverStart) -> Effects {
        self.has_upcoming_games = now.has_upcoming_games;
        if self.revision == Some(now.revision) {
            return Effects::none();
        }
        self.revision = Some(now.revision);
        self.released
            .keep_family(&now.families, now.saved_options.family);
        self.fresh.keep_family(&now.families, now.saved_new.family);
        self.upcoming
            .keep_family(&now.families, now.saved_upcoming.family);
        self.families = now.families;
        self.votes_last_day = now.votes_last_day;
        let upcoming = if self.upcoming_opened {
            self.upcoming.find()
        } else {
            Effects::none()
        };
        let fresh = if self.new_opened {
            self.fresh.find()
        } else {
            Effects::none()
        };

        self.released.find().and(upcoming).and(fresh)
    }
}

/// A game moves on when it is saved, with a list or without; a change to a game that has
/// it already, or one that takes it off, stays on the game.
fn moves_on(lists_before: Option<&BTreeSet<ListId>>, change: SaveChange) -> bool {
    lists_before.is_none() && change.saves()
}

// The change as the facade will give it back, so Back and the menu show it at once.
fn change_saved(saved: &mut HashMap<AppId, BTreeSet<ListId>>, id: AppId, change: SaveChange) {
    match change {
        SaveChange::Save => {
            saved.entry(id).or_default();
        }
        SaveChange::Unsave => {
            saved.remove(&id);
        }
        SaveChange::AddTo(list) => {
            saved.entry(id).or_default().insert(list);
        }
        SaveChange::RemoveFrom(list) => {
            if let Some(lists) = saved.get_mut(&id) {
                lists.remove(&list);
            }
        }
    }
}

fn set_saved(
    saved: &mut HashMap<AppId, BTreeSet<ListId>>,
    id: AppId,
    lists: Option<BTreeSet<ListId>>,
) {
    match lists {
        Some(lists) => saved.insert(id, lists),
        None => saved.remove(&id),
    };
}

#[cfg(test)]
mod tests {
    use gamepalate_core::{
        catalog::Freshness,
        game::{Price, ReleasePrecision, Reviews},
        region::Region,
        search::{SearchError, SortBy},
        timestamp::Timestamp,
        upcoming::UpcomingSort,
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
    fn a_discover_put_aside_and_a_new_one_never_share_a_search() {
        let mut put_aside = opened();
        let mut new = opened();
        let aside = searched(&put_aside.find());
        let search = searched(&new.find());

        new.answer(first(aside, page(1..=3)));

        assert_ne!(aside, search);
        assert!(matches!(new.state(), ListState::Loading));
    }

    #[test]
    fn released_says_which_filter_left_it_empty() {
        let blame = Blame {
            filter: "max_price",
            discarded: 12,
        };
        let empty = Recommendation {
            empty_because: Some(blame),
            games: Vec::new(),
            ..page(1..=1)
        };

        let model = shown_with(empty);

        assert_eq!(model.current().map(|game| game.id), None);
        assert_eq!(model.empty_because().map(|blame| blame.discarded), Some(12));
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

    #[test]
    fn discover_opens_on_released_and_searches_only_that() {
        let (model, effects) = DiscoverModel::open(start());

        assert_eq!(model.side(), Side::Released);
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Recommend { .. }]
        ));
    }

    #[test]
    fn upcoming_is_searched_the_first_time_it_is_shown() {
        let (mut model, _) = DiscoverModel::open(start());

        let effects = model.update(Input::Side(Side::Upcoming));
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Upcoming { .. }]
        ));
        assert!(matches!(effects.events.as_slice(), [Event::ClosePanel]));
        model.update(Input::Side(Side::Released));
        let effects = model.update(Input::Side(Side::Upcoming));

        assert!(effects.requests.is_empty());
    }

    #[test]
    fn upcoming_and_back_finds_released_on_the_game_it_left() {
        let mut model = discover();
        model.released.advance();

        let effects = model.update(Input::Side(Side::Upcoming));
        assert!(model.current().is_none());
        answer_upcoming(&mut model, &effects, upcoming_page(7..=8));
        assert_eq!(model.current().map(Shown::id), Some(AppId(7)));

        model.update(Input::Side(Side::Released));
        assert_eq!(model.current().map(Shown::id), Some(AppId(2)));
        model.update(Input::Side(Side::Upcoming));
        assert_eq!(model.current().map(Shown::id), Some(AppId(7)));
    }

    #[test]
    fn the_inputs_go_to_the_side_shown() {
        let mut model = on_upcoming(upcoming_page(7..=9));
        model.upcoming.advance();
        assert_eq!(
            model.ahead_ids(1, 1),
            Some((
                vec![AppId(8), AppId(9)],
                vec![AppId(7), AppId(8), AppId(9)],
                vec![]
            ))
        );

        model.update(Input::Previous);

        assert_eq!(model.current().map(Shown::id), Some(AppId(7)));
        assert_eq!(model.released.current().map(|game| game.id), Some(AppId(1)));
    }

    #[test]
    fn reset_of_upcoming_keeps_the_sort() {
        let mut model = on_upcoming(upcoming_page(7..=9));
        let options = UpcomingOptions {
            sort: UpcomingSort::ReleaseDate,
            signals_only: true,
            ..UpcomingOptions::default()
        };
        model.update(Input::Change(ListOptions::Upcoming(options)));

        let effects = model.update(Input::Reset);

        let defaults = UpcomingOptions {
            sort: UpcomingSort::ReleaseDate,
            ..UpcomingOptions::default()
        };
        assert_eq!(model.upcoming().options(), &defaults);
        assert!(matches!(
            effects.events.as_slice(),
            [Event::ShowOptions(ListOptions::Upcoming(options))] if *options == defaults
        ));
    }

    #[test]
    fn new_upcoming_options_are_saved_once_their_search_goes_well() {
        let mut model = on_upcoming(upcoming_page(7..=9));
        let options = UpcomingOptions {
            sort: UpcomingSort::ReleaseDate,
            ..UpcomingOptions::default()
        };

        let effects = model.update(Input::Change(ListOptions::Upcoming(options.clone())));
        let effects = answer_upcoming(&mut model, &effects, upcoming_page(1..=3));

        assert_eq!(
            effects.requests,
            [Request::SaveOptions(ListOptions::Upcoming(options))]
        );
    }

    #[test]
    fn an_empty_upcoming_list_says_whether_the_catalog_has_games_to_come() {
        let mut model = on_upcoming(UpcomingList {
            games: Vec::new(),
            ..upcoming_page(1..=1)
        });
        assert!(matches!(
            model.empty(),
            Empty::NoUpcomingMatch { can_undo: false }
        ));

        model.update(Input::Replaced {
            old: None,
            revision: 0,
            has_upcoming_games: false,
        });

        assert!(matches!(model.empty(), Empty::NoUpcomingGames));
    }

    #[test]
    fn returning_to_the_same_revision_asks_for_nothing() {
        let mut model = discover();
        model.update(Input::Left { revision: 3 });

        let effects = model.update(returned(3, &[]));

        assert!(effects.requests.is_empty());
    }

    #[test]
    fn returning_to_a_new_revision_searches_released_and_upcoming_once_opened() {
        let mut model = discover();
        model.update(Input::Left { revision: 3 });

        let effects = model.update(returned(4, &[]));

        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Recommend { .. }]
        ));
        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
        assert_eq!(model.votes_last_day(), 9);

        model.update(Input::Side(Side::Upcoming));
        model.update(Input::Left { revision: 4 });
        let effects = model.update(returned(5, &[]));

        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Recommend { .. }, Request::Upcoming { .. }]
        ));
    }

    #[test]
    fn a_family_that_is_gone_gives_way_to_the_saved_one() {
        for (families, expected) in [(&["saved"][..], Some("saved")), (&[][..], None)] {
            let saved = discover_options(SearchOptions::default());
            let (mut model, _) = DiscoverModel::open(DiscoverStart {
                options: family_options(&saved, "gone"),
                upcoming: upcoming_family_options(&UpcomingOptions::default(), "gone"),
                ..start()
            });
            model.update(Input::Left { revision: 1 });
            let Input::Returned(mut now) = returned(2, families) else {
                unreachable!();
            };
            now.saved_options = family_options(&saved, "saved");
            now.saved_upcoming = upcoming_family_options(&UpcomingOptions::default(), "saved");

            model.update(Input::Returned(now));

            assert_eq!(model.released().options().family.as_deref(), expected);
            assert_eq!(model.upcoming().options().family.as_deref(), expected);
        }
    }

    #[test]
    fn a_new_facade_keeps_nothing_changed_only_from_the_revision_it_replaced() {
        for (old, renews) in [(Some(3), false), (Some(4), true), (None, true)] {
            let mut model = discover();
            model.update(Input::Left { revision: 3 });

            model.update(Input::Replaced {
                old,
                revision: 0,
                has_upcoming_games: true,
            });
            let effects = model.update(returned(0, &[]));

            assert_eq!(!effects.requests.is_empty(), renews, "{old:?}");
        }
        let mut model = discover();
        model.update(Input::Left { revision: 3 });
        for old in [Some(2), Some(7)] {
            model.update(Input::Replaced {
                old,
                revision: 7,
                has_upcoming_games: true,
            });
        }
        assert!(!model.update(returned(7, &[])).requests.is_empty());
    }

    #[test]
    fn upcoming_takes_only_would_try_and_not_for_me() {
        let actions = [
            (Action::Vote(VoteKind::WouldTry), true),
            (Action::Vote(VoteKind::NotForMe), true),
            (Action::Vote(VoteKind::Later), false),
            (Action::Later, false),
            (Action::Played, false),
            (Action::Save, false),
        ];
        for (action, upcoming) in actions {
            assert_eq!(acts_on(Side::Upcoming, action), upcoming, "{action:?}");
            assert!(acts_on(Side::Released, action));
        }
    }

    #[test]
    fn a_vote_moves_on_and_counts_once_it_is_saved() {
        let mut model = discover();

        let effects = model.update(Input::Vote(VoteKind::NotForMe));

        assert_eq!(
            effects.requests,
            [Request::Vote {
                id: AppId(1),
                kind: VoteKind::NotForMe,
                bet: true,
                note: None,
            }]
        );
        assert!(matches!(effects.events.as_slice(), [Event::Voted { .. }]));
        assert_eq!(model.current().map(Shown::id), Some(AppId(2)));
        assert_eq!(model.votes_this_session(), 0);
        model.update(voted(VoteKind::NotForMe));
        assert_eq!(model.votes_this_session(), 1);
        assert_eq!(model.votes_last_day(), 5);
    }

    fn votes_with_note(effects: &Effects) -> Vec<Option<String>> {
        effects
            .requests
            .iter()
            .filter_map(|request| match request {
                Request::Vote { note, .. } => Some(note.clone()),
                Request::Save(save) => Some(save.note.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_note_written_before_the_vote_goes_with_it_and_not_to_the_next_game() {
        for input in [
            Input::Vote(VoteKind::WouldTry),
            Input::Vote(VoteKind::NotForMe),
            Input::Later,
        ] {
            let mut model = discover();
            assert!(
                model
                    .update(Input::Note(
                        "  wait   for
a sale "
                            .into()
                    ))
                    .requests
                    .is_empty()
            );
            assert_eq!(model.note(), Some(DiscoverNote::Pending("wait for a sale")));

            let effects = model.update(input.clone());

            assert_eq!(
                votes_with_note(&effects),
                [Some("wait for a sale".to_string())]
            );
            assert_eq!(model.current().map(Shown::id), Some(AppId(2)));
            assert_eq!(model.note(), None, "{input:?}");
            assert_eq!(
                votes_with_note(&model.update(Input::Vote(VoteKind::NotForMe))),
                [None]
            );
        }
    }

    #[test]
    fn a_note_goes_with_save_and_then_the_next_game_has_none() {
        let mut model = discover();
        model.update(Input::Note("a friend says act two".into()));

        let effects = save(&mut model, SaveChange::Save);

        assert_eq!(
            votes_with_note(&effects),
            [Some("a friend says act two".to_string())]
        );
        assert_eq!(model.note(), None);
    }

    #[test]
    fn a_note_is_lost_with_played_and_with_another_game_shown() {
        let mut model = discover();
        model.update(Input::Note("lost".into()));
        let effects = model.update(Input::Played);
        assert!(votes_with_note(&effects).is_empty());
        assert_eq!(model.note(), None);

        model.update(Input::Note("lost too".into()));
        model.update(Input::Previous);
        assert_eq!(model.note(), None);
        model.update(Input::Side(Side::Upcoming));
        assert_eq!(model.note(), None);
    }

    #[test]
    fn an_empty_note_takes_the_pending_note_away() {
        let mut model = discover();
        model.update(Input::Note("one".into()));
        model.update(Input::Note("  ".into()));

        assert_eq!(model.note(), None);
        assert_eq!(
            votes_with_note(&model.update(Input::Vote(VoteKind::WouldTry))),
            [None]
        );
    }

    #[test]
    fn a_note_written_on_a_saved_game_is_set_on_its_vote() {
        let mut model = discover();
        model.saved.insert(AppId(1), BTreeSet::new());

        let effects = model.update(Input::Note("later".into()));

        assert_eq!(
            effects.requests,
            [Request::SetNote {
                id: AppId(1),
                note: Some("later".to_string()),
            }]
        );
        assert_eq!(model.note(), Some(DiscoverNote::Saved("later")));
        let effects = model.update(Input::Note(String::new()));
        assert_eq!(
            effects.requests,
            [Request::SetNote {
                id: AppId(1),
                note: None,
            }]
        );
        assert_eq!(model.note(), None);
    }

    #[test]
    fn a_failed_note_is_an_event() {
        let mut model = discover();
        let effects = model.update(Input::Answer(Answer::NoteSet(Err(Arc::new(
            NoteError::NoVote,
        )))));
        assert!(matches!(
            effects.events.as_slice(),
            [Event::ActionFailed(ActionError::Note(_))]
        ));
    }

    #[test]
    fn only_a_would_try_leaves_the_game_saved() {
        for (kind, kept) in [(VoteKind::WouldTry, true), (VoteKind::NotForMe, false)] {
            let mut model = discover();
            model.saved.insert(AppId(1), BTreeSet::new());

            model.update(Input::Vote(kind));

            assert_eq!(model.saved_lists(AppId(1)).is_some(), kept, "{kind:?}");
        }
    }

    #[test]
    fn later_and_played_elsewhere_move_on_and_unsave_the_game() {
        for input in [Input::Later, Input::Played] {
            let mut model = discover();
            model.saved.insert(AppId(1), BTreeSet::new());

            let effects = model.update(input);

            assert_eq!(effects.requests.len(), 1);
            assert_eq!(model.saved_lists(AppId(1)), None);
            assert_eq!(model.current().map(Shown::id), Some(AppId(2)));
        }
        let mut model = discover();
        model.update(Input::Later);
        let effects = model.update(voted(VoteKind::Later));
        assert!(effects.events.is_empty());
        assert_eq!(model.votes_this_session(), 0);
    }

    #[test]
    fn played_elsewhere_can_be_undone_only_when_it_was_not_before() {
        for (before, undoes) in [(false, true), (true, false)] {
            let mut model = discover();
            model.update(Input::Played);

            let effects = model.update(played(Ok(before)));

            assert!(matches!(
                effects.events.as_slice(),
                [Event::PlayedSaved { can_undo, .. }] if *can_undo == undoes
            ));
            assert_eq!(model.votes_this_session(), 1);
            let requests = model.update(Input::UndoPlayed).requests;
            if undoes {
                assert_eq!(requests, [Request::UndoPlayed { id: AppId(1) }]);
            } else {
                assert!(requests.is_empty());
            }
        }
    }

    #[test]
    fn a_failed_played_elsewhere_has_nothing_to_undo() {
        let mut model = discover();
        model.update(Input::Played);
        let error = PlayedElsewhereError::InvalidAppId { id: 1 };

        let effects = model.update(played(Err(Arc::new(error))));

        assert!(matches!(
            effects.events.as_slice(),
            [Event::ActionFailed(ActionError::Played(_))]
        ));
        assert!(model.update(Input::UndoPlayed).requests.is_empty());
    }

    #[test]
    fn only_a_game_that_gets_the_save_moves_on() {
        let co_op = ListId(2);
        let none = BTreeSet::new();
        let in_co_op = BTreeSet::from([co_op]);

        assert!(moves_on(None, SaveChange::Save));
        assert!(moves_on(None, SaveChange::AddTo(co_op)));
        assert!(!moves_on(Some(&none), SaveChange::AddTo(co_op)));
        assert!(!moves_on(Some(&in_co_op), SaveChange::AddTo(ListId(5))));
        assert!(!moves_on(Some(&in_co_op), SaveChange::RemoveFrom(co_op)));
        assert!(!moves_on(Some(&in_co_op), SaveChange::Unsave));
    }

    #[test]
    fn back_finds_the_save_and_the_lists_as_they_were_left() {
        let (id, co_op, on_sale) = (AppId(1), ListId(2), ListId(5));
        let mut model = discover();

        let effects = save(&mut model, SaveChange::AddTo(co_op));
        assert_eq!(model.current().map(Shown::id), Some(AppId(2)));
        model.update(saved(&effects, Ok(Some([co_op].into()))));
        assert_eq!(model.votes_this_session(), 1);
        model.update(Input::Previous);
        let first = save(&mut model, SaveChange::AddTo(on_sale));
        assert_eq!(model.current().map(Shown::id), Some(id));
        let second = save(&mut model, SaveChange::RemoveFrom(co_op));
        model.update(saved(&first, Ok(Some([co_op, on_sale].into()))));
        assert_eq!(model.saved_lists(id), Some(&[on_sale].into()));
        model.update(saved(&second, Ok(Some([on_sale].into()))));

        assert_eq!(model.saved_lists(id), Some(&[on_sale].into()));
        assert_eq!(model.votes_this_session(), 1);
        let effects = save(&mut model, SaveChange::Unsave);
        model.update(saved(&effects, Ok(None)));
        assert_eq!(model.saved_lists(id), None);
    }

    #[test]
    fn a_failed_save_brings_back_the_lists_before() {
        let (id, co_op) = (AppId(1), ListId(2));
        let mut model = discover();
        model.saved.insert(id, [co_op].into());

        let effects = save(&mut model, SaveChange::Unsave);
        assert_eq!(model.saved_lists(id), None);
        let effects = model.update(saved(&effects, Err(Arc::new(SaveError::Owned))));

        assert_eq!(model.saved_lists(id), Some(&[co_op].into()));
        assert!(matches!(
            effects.events.as_slice(),
            [Event::ActionFailed(ActionError::Save(_))]
        ));
    }

    #[test]
    fn a_new_list_takes_the_game_shown_and_not_the_one_after_it() {
        let created = || {
            Input::Answer(Answer::ListCreated {
                id: AppId(1),
                result: Ok(ListId(3)),
            })
        };
        let mut model = discover();
        let effects = model.update(Input::CreateList {
            id: AppId(1),
            name: "Co-op".to_string(),
        });
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::CreateList { .. }]
        ));

        let effects = model.update(created());
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Save(Saving {
                change: SaveChange::AddTo(ListId(3)),
                ..
            })]
        ));

        let effects = model.update(created());
        assert!(effects.requests.is_empty());
        assert!(matches!(effects.events.as_slice(), [Event::ListCreated]));
    }

    #[test]
    fn a_list_that_cannot_be_made_saves_nothing() {
        let mut model = discover();

        let effects = model.update(Input::Answer(Answer::ListCreated {
            id: AppId(1),
            result: Err(Arc::new(ListError::Taken)),
        }));

        assert!(effects.requests.is_empty());
        assert!(matches!(effects.events.as_slice(), [Event::ListRefused(_)]));
        assert_eq!(model.saved_lists(AppId(1)), None);
    }

    #[test]
    fn upcoming_asks_for_nothing_with_later_played_and_save() {
        let mut model = on_upcoming(upcoming_page(7..=9));
        let inputs = [
            Input::Later,
            Input::Played,
            Input::Save {
                id: AppId(7),
                change: SaveChange::Save,
            },
            Input::CreateList {
                id: AppId(7),
                name: "Co-op".to_string(),
            },
        ];

        for input in inputs {
            assert!(model.update(input).requests.is_empty());
        }

        assert_eq!(model.current().map(Shown::id), Some(AppId(7)));
        model.update(Input::Vote(VoteKind::WouldTry));
        assert_eq!(model.current().map(Shown::id), Some(AppId(8)));
    }

    #[test]
    fn new_starts_from_released_with_its_own_minimum_reviews_and_no_years() {
        let mut released = discover_options(SearchOptions::default());
        released.filters.min_reviews = Some(400);
        released.filters.release_from_year = Some(2020);
        released.filters.release_to_year = Some(2024);
        released.filters.max_price_cents = Some(1500);
        released.sort = SortBy::Price;

        let options = new_options(&released);

        assert_eq!(options.filters.min_reviews, Some(NEW_MIN_REVIEWS));
        assert_eq!(options.filters.release_from_year, None);
        assert_eq!(options.filters.release_to_year, None);
        assert_eq!(options.filters.max_price_cents, Some(1500));
        assert!(options.filters.without_voted);
        assert_eq!(options.sort, SortBy::Price);
    }

    #[test]
    fn the_saved_options_of_new_win_over_the_copy_of_released() {
        let released = discover_options(SearchOptions::default());
        assert_eq!(saved_new_options(None, &released), new_options(&released));

        let mut saved = SearchOptions::default();
        saved.filters.min_reviews = Some(30);
        saved.filters.released_within_days = Some(5);
        saved.limit = Some(4);

        let options = saved_new_options(Some(saved), &released);

        assert_eq!(options.filters.min_reviews, Some(30));
        assert_eq!(options.filters.released_within_days, None);
        assert_eq!(options.limit, None);
        assert!(options.filters.without_voted);
    }

    #[test]
    fn reset_of_new_goes_back_to_100_reviews_and_the_default_sort() {
        let mut options = new_options(&discover_options(SearchOptions::default()));
        options.sort = SortBy::Price;
        options.filters.min_reviews = Some(30);
        let mut model = ResultsModel::<New>::open(options.clone(), options);

        let effects = model.reset();

        let defaults = new_options(&discover_options(SearchOptions::default()));
        assert_eq!(model.options(), &defaults);
        assert_eq!(defaults.filters.min_reviews, Some(100));
        assert!(matches!(
            effects.events.as_slice(),
            [Event::ShowOptions(ListOptions::New(options))] if *options == defaults
        ));
    }

    fn windowed(effects: &Effects) -> Vec<&SearchOptions> {
        effects
            .requests
            .iter()
            .filter_map(|request| match request {
                Request::Recommend { options, .. } | Request::RecommendAfter { options, .. }
                    if options.filters.released_within_days.is_some() =>
                {
                    Some(options)
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn new_is_searched_the_first_time_it_is_shown_with_the_window_and_no_years() {
        let mut new = new_options(&discover_options(SearchOptions::default()));
        new.filters.release_from_year = Some(2020);
        let (mut model, _) = DiscoverModel::open(DiscoverStart {
            new: new.clone(),
            saved_new: new,
            ..start()
        });

        let effects = model.update(Input::Side(Side::New));

        let [options] = windowed(&effects)[..] else {
            panic!("one search of New: {effects:?}");
        };
        assert_eq!(options.filters.released_within_days, Some(NEW_DAYS));
        assert_eq!(options.filters.release_from_year, None);
        assert_eq!(options.filters.min_reviews, Some(NEW_MIN_REVIEWS));
        assert!(matches!(effects.events.as_slice(), [Event::ClosePanel]));
        assert_eq!(model.fresh().options().filters.released_within_days, None);
        model.update(Input::Side(Side::Released));
        assert!(model.update(Input::Side(Side::New)).requests.is_empty());
    }

    #[test]
    fn the_answers_of_new_do_not_land_in_released() {
        let mut model = discover();
        let effects = model.update(Input::Side(Side::New));
        let search = searched(&effects);

        model.update(Input::Answer(Answer::Released(first(
            search,
            page(10..=12),
        ))));

        assert_eq!(model.current().map(Shown::id), Some(AppId(10)));
        assert_eq!(
            model.released().current().map(|game| game.id),
            Some(AppId(1))
        );
        model.update(Input::Side(Side::Released));
        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
    }

    #[test]
    fn the_options_of_new_are_saved_apart_and_without_the_window() {
        let mut model = discover();
        let effects = model.update(Input::Side(Side::New));
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            page(10..=12),
        ))));
        let released_before = model.released().options().clone();
        let mut options = model.fresh().options().clone();
        options.sort = SortBy::Price;

        let effects = model.update(Input::Change(ListOptions::New(options.clone())));
        let [window] = windowed(&effects)[..] else {
            panic!("one search of New");
        };
        assert_eq!(window.sort, SortBy::Price);
        let effects = model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            page(13..=14),
        ))));

        assert_eq!(
            effects.requests,
            [Request::SaveOptions(ListOptions::New(options))]
        );
        assert_eq!(model.released().options(), &released_before);
        model.update(Input::Undo);
        assert_eq!(model.fresh().options().sort, SortBy::default());
    }

    #[test]
    fn new_takes_every_action_released_does() {
        for action in [
            Action::Vote(VoteKind::WouldTry),
            Action::Vote(VoteKind::NotForMe),
            Action::Vote(VoteKind::Later),
            Action::Later,
            Action::Played,
            Action::Save,
        ] {
            assert!(acts_on(Side::New, action), "{action:?}");
        }
    }

    #[test]
    fn a_vote_on_new_moves_on_in_new_only() {
        let mut model = on_new(page(10..=12));

        let effects = model.update(Input::Vote(VoteKind::WouldTry));

        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Vote { id: AppId(10), .. }]
        ));
        assert_eq!(model.current().map(Shown::id), Some(AppId(11)));
        assert_eq!(
            model.released().current().map(|game| game.id),
            Some(AppId(1))
        );
    }

    #[test]
    fn a_game_voted_on_new_is_passed_over_in_released_and_the_other_way_round() {
        let mut model = discover();
        let effects = model.update(Input::Side(Side::New));
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            Recommendation {
                games: [2, 5].map(released).into(),
                ..page(1..=1)
            },
        ))));
        model.update(Input::Vote(VoteKind::NotForMe));
        assert_eq!(model.current().map(Shown::id), Some(AppId(5)));

        model.update(Input::Side(Side::Released));
        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
        model.update(Input::Later);
        assert_eq!(model.current().map(Shown::id), Some(AppId(3)));

        let effects = model.update(Input::Side(Side::New));
        assert_eq!(model.current().map(Shown::id), Some(AppId(5)));
        assert!(effects.requests.is_empty());
    }

    #[test]
    fn a_game_voted_on_released_is_passed_over_in_a_page_of_new_that_comes_later() {
        let mut model = discover();
        model.update(Input::Vote(VoteKind::NotForMe));
        let effects = model.update(Input::Side(Side::New));
        let search = searched(&effects);

        model.update(Input::Answer(Answer::Released(first(
            search,
            Recommendation {
                games: [1, 5].map(released).into(),
                ..page(1..=1)
            },
        ))));

        assert_eq!(model.current().map(Shown::id), Some(AppId(5)));
    }

    #[test]
    fn a_game_voted_in_a_list_still_shows_when_it_goes_back_in_it() {
        let mut model = discover();
        model.update(Input::Vote(VoteKind::NotForMe));

        model.update(Input::Previous);

        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
    }

    #[test]
    fn new_with_nothing_says_which_filter_left_it_empty() {
        let mut model = discover();
        let effects = model.update(Input::Side(Side::New));
        let blame = Blame {
            filter: "release date",
            discarded: 7,
        };
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            Recommendation {
                games: Vec::new(),
                empty_because: Some(blame),
                ..page(1..=1)
            },
        ))));

        assert!(matches!(
            model.empty(),
            Empty::Released { because: Some(blame), can_undo: false } if blame.discarded == 7
        ));
    }

    fn low_page(ids: std::ops::RangeInclusive<u32>, left: usize) -> Recommendation {
        Recommendation { left, ..page(ids) }
    }

    fn loosening(kind: LooseningKind, games: usize) -> Loosening {
        Loosening { kind, games }
    }

    // Opens Discover and answers Released with `page`, the New search that comes with it included.
    fn discover_with(page: Recommendation) -> (DiscoverModel, Effects) {
        let (mut model, effects) = DiscoverModel::open(start());
        let effects = model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            page,
        ))));
        (model, effects)
    }

    fn on_new(page: Recommendation) -> DiscoverModel {
        let mut model = discover();
        let effects = model.update(Input::Side(Side::New));
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            page,
        ))));
        model
    }

    fn answer_new(model: &mut DiscoverModel, effects: &Effects, page: Recommendation) -> Effects {
        let [options] = windowed(effects)[..] else {
            panic!("a search of New: {effects:?}");
        };
        let search = effects
            .requests
            .iter()
            .find_map(|request| match request {
                Request::Recommend {
                    search,
                    options: found,
                } if found == options => Some(*search),
                _ => None,
            })
            .expect("a search of New");
        model.update(Input::Answer(Answer::Released(first(search, page))))
    }

    #[test]
    fn released_running_low_searches_new_once_and_ahead_of_time() {
        let (mut model, effects) = discover_with(low_page(1..=3, 109));

        assert_eq!(windowed(&effects).len(), 1);
        assert_eq!(model.side(), Side::Released);
        model.update(Input::KeepGoing);
        model.update(Input::Vote(VoteKind::NotForMe));
        let effects = model.update(Input::Vote(VoteKind::NotForMe));
        let effects = model.update(Input::Answer(Answer::Released(next(
            more(&effects),
            Ok(low_page(4..=5, 100)),
        ))));
        assert!(windowed(&effects).is_empty());
        assert!(model.update(Input::Side(Side::New)).requests.is_empty());
    }

    #[test]
    fn released_with_200_games_left_does_not_search_new() {
        let (model, effects) = discover_with(low_page(1..=3, RUNNING_LOW));

        assert!(windowed(&effects).is_empty());
        assert!(model.running_low().is_none());
        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
    }

    #[test]
    fn the_page_at_the_end_takes_the_place_of_the_game_under_200_and_says_what_is_left() {
        let mut page = low_page(1..=3, 109);
        page.loosenings = vec![
            loosening(LooseningKind::MinReviews(200), 1058),
            loosening(LooseningKind::MinPositivePercent(80), 536),
        ];

        let (mut model, effects) = discover_with(page);

        let low = model.running_low().expect("the page");
        assert_eq!(low.left, 109);
        assert_eq!(low.new_games, None);
        assert_eq!(low.loosenings.len(), 2);
        assert_eq!(low.loosenings[0].games, 1058);
        assert!(model.current().is_none());
        answer_new(&mut model, &effects, low_page(10..=12, 128));
        assert_eq!(model.running_low().and_then(|low| low.new_games), Some(128));
        assert_eq!(model.current().map(Shown::id), None);
    }

    #[test]
    fn the_page_at_the_end_is_not_for_new_or_upcoming() {
        let (mut model, _) = discover_with(low_page(1..=3, 109));
        assert!(model.running_low().is_some());

        model.update(Input::Side(Side::New));
        assert!(model.running_low().is_none());
        model.update(Input::Side(Side::Upcoming));
        assert!(model.running_low().is_none());
        model.update(Input::Side(Side::Released));
        assert!(model.running_low().is_some());
    }

    #[test]
    fn a_list_that_runs_low_in_the_middle_keeps_the_game_shown_until_it_is_voted() {
        let (mut model, _) = discover_with(page(1..=2));
        let effects = model.update(Input::Vote(VoteKind::NotForMe));
        let search = more(&effects);

        let effects = model.update(Input::Answer(Answer::Released(next(
            search,
            Ok(low_page(3..=4, 150)),
        ))));

        assert_eq!(windowed(&effects).len(), 1);
        assert!(model.running_low().is_none());
        assert_eq!(model.current().map(Shown::id), Some(AppId(2)));
        model.update(Input::Vote(VoteKind::NotForMe));
        let low = model
            .running_low()
            .expect("the page comes with the next game");
        assert_eq!(low.left, 150);
        assert!(model.current().is_none());
    }

    #[test]
    fn previous_does_nothing_while_the_page_is_shown() {
        let (mut model, _) = discover_with(page(1..=2));
        let effects = model.update(Input::Vote(VoteKind::NotForMe));
        let search = more(&effects);
        model.update(Input::Answer(Answer::Released(next(
            search,
            Ok(low_page(3..=4, 150)),
        ))));
        model.update(Input::Vote(VoteKind::NotForMe));
        assert!(model.running_low().is_some());

        model.update(Input::Previous);
        model.update(Input::KeepGoing);

        assert_eq!(model.current().map(Shown::id), Some(AppId(3)));
    }

    #[test]
    fn keep_going_closes_the_page_until_the_next_search_of_released() {
        let (mut model, _) = discover_with(low_page(1..=3, 109));

        let effects = model.update(Input::KeepGoing);

        assert!(effects.requests.is_empty() && effects.events.is_empty());
        assert!(model.running_low().is_none());
        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
        // The votes go on as always and the pages that come do not bring it back.
        model.update(Input::Vote(VoteKind::NotForMe));
        let effects = model.update(Input::Vote(VoteKind::NotForMe));
        model.update(Input::Vote(VoteKind::NotForMe));
        model.update(Input::Answer(Answer::Released(next(
            more(&effects),
            Ok(low_page(4..=5, 80)),
        ))));
        assert!(model.running_low().is_none());
        assert_eq!(model.current().map(Shown::id), Some(AppId(4)));

        let mut options = model.released().options().clone();
        options.sort = SortBy::Price;
        let effects = model.update(Input::Change(ListOptions::Released(options)));
        assert!(model.running_low().is_none());
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            low_page(6..=7, 70),
        ))));
        assert!(model.running_low().is_some());
    }

    #[test]
    fn undo_and_reset_search_and_so_bring_the_page_back() {
        for input in [Input::Undo, Input::Reset] {
            let (mut model, _) = discover_with(low_page(1..=3, 109));
            let mut options = model.released().options().clone();
            options.sort = SortBy::Price;
            let effects = model.update(Input::Change(ListOptions::Released(options)));
            model.update(Input::Answer(Answer::Released(first(
                searched(&effects),
                low_page(4..=6, 109),
            ))));
            model.update(Input::KeepGoing);
            assert!(model.running_low().is_none());

            let effects = model.update(input);
            model.update(Input::Answer(Answer::Released(first(
                searched(&effects),
                low_page(7..=9, 109),
            ))));

            assert!(model.running_low().is_some());
        }
    }

    #[test]
    fn keep_going_without_the_page_does_not_stay_for_the_next_one() {
        let mut model = discover();
        model.update(Input::KeepGoing);
        let mut options = model.released().options().clone();
        options.sort = SortBy::Price;
        let effects = model.update(Input::Change(ListOptions::Released(options)));

        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            low_page(4..=5, 10),
        ))));

        assert!(model.running_low().is_some());
    }

    fn steps() -> Vec<Loosening> {
        vec![
            loosening(LooseningKind::MinReviews(200), 1058),
            loosening(LooseningKind::MinPositivePercent(80), 536),
            loosening(LooseningKind::AnyReleaseYear, 20),
        ]
    }

    // Discover on filters with release years, running low with `steps`.
    fn low_with_years(steps: Vec<Loosening>) -> (DiscoverModel, SearchOptions) {
        let mut before = discover_options(SearchOptions::default());
        before.filters.release_from_year = Some(2024);
        before.filters.release_to_year = Some(2026);
        let (mut model, effects) = DiscoverModel::open(DiscoverStart {
            options: before.clone(),
            saved_options: before.clone(),
            ..start()
        });
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            Recommendation {
                loosenings: steps,
                ..low_page(1..=3, 109)
            },
        ))));
        (model, before)
    }

    #[test]
    fn apply_searches_with_the_widened_filters_saves_them_and_undo_goes_back() {
        let (mut model, before) = low_with_years(steps());

        let effects = model.update(Input::Loosen(LooseningKind::MinReviews(200)));

        let [Request::Recommend { options, search }] = effects.requests.as_slice() else {
            panic!("one search: {effects:?}");
        };
        let mut widened = before.clone();
        widened.filters.min_reviews = Some(200);
        assert_eq!(options, &widened);
        assert_eq!(model.released().options(), &widened);
        assert!(model.running_low().is_some());
        let effects = model.update(Input::Answer(Answer::Released(first(
            *search,
            low_page(4..=6, 1167),
        ))));
        assert_eq!(
            effects.requests,
            [Request::SaveOptions(ListOptions::Released(widened))]
        );
        assert!(model.running_low().is_none());
        assert_eq!(model.current().map(Shown::id), Some(AppId(4)));

        let effects = model.update(Input::Undo);

        assert_eq!(model.released().options(), &before);
        assert!(matches!(
            effects.requests.as_slice(),
            [Request::Recommend { .. }]
        ));
    }

    #[test]
    fn each_step_of_the_page_changes_only_its_filter() {
        let (mut model, before) = low_with_years(steps());
        model.update(Input::Loosen(LooseningKind::MinPositivePercent(80)));
        let mut expected = before.clone();
        expected.filters.min_positive_percent = Some(80);
        assert_eq!(model.released().options(), &expected);

        let (mut model, before) = low_with_years(steps());
        model.update(Input::Loosen(LooseningKind::AnyReleaseYear));
        let mut expected = before;
        expected.filters.release_from_year = None;
        expected.filters.release_to_year = None;
        assert_eq!(model.released().options(), &expected);
    }

    #[test]
    fn a_step_the_page_does_not_offer_is_not_applied() {
        let (mut model, _) = discover_with(low_page(1..=3, 109));

        let effects = model.update(Input::Loosen(LooseningKind::MinReviews(200)));

        assert!(effects.requests.is_empty());
        assert!(!model.released().can_undo());
    }

    #[test]
    fn with_no_way_to_find_more_there_is_no_page() {
        let (mut model, effects) = discover_with(low_page(1..=3, 109));
        assert!(model.running_low().is_some());

        answer_new(&mut model, &effects, low_page(1..=1, 0));

        assert!(model.running_low().is_none());
        assert_eq!(model.current().map(Shown::id), Some(AppId(1)));
    }

    #[test]
    fn with_nothing_left_and_no_way_the_list_is_empty_as_before() {
        let blame = Blame {
            filter: "max_price",
            discarded: 12,
        };
        let empty = Recommendation {
            games: Vec::new(),
            empty_because: Some(blame),
            ..low_page(1..=1, 0)
        };
        let (mut model, effects) = discover_with(empty);
        assert!(model.running_low().is_some());

        answer_new(&mut model, &effects, low_page(1..=1, 0));

        assert!(model.running_low().is_none());
        assert!(matches!(
            model.empty(),
            Empty::Released { because: Some(blame), .. } if blame.discarded == 12
        ));
    }

    #[test]
    fn with_nothing_left_but_a_way_the_page_says_so() {
        let mut page = Recommendation {
            games: Vec::new(),
            ..low_page(1..=1, 0)
        };
        page.loosenings = vec![loosening(LooseningKind::MinPositivePercent(80), 12)];

        let (model, _) = discover_with(page);

        assert_eq!(model.running_low().map(|low| low.left), Some(0));
    }

    #[test]
    fn a_failed_search_of_new_leaves_the_page_without_its_row() {
        let mut page = low_page(1..=3, 109);
        page.loosenings = vec![loosening(LooseningKind::MinReviews(200), 5)];
        let (mut model, effects) = discover_with(page);
        let search = effects
            .requests
            .iter()
            .find_map(|request| match request {
                Request::Recommend { search, options }
                    if options.filters.released_within_days.is_some() =>
                {
                    Some(*search)
                }
                _ => None,
            })
            .expect("a search of New");

        model.update(Input::Answer(Answer::Released(failed(search))));

        assert_eq!(model.running_low().map(|low| low.loosenings.len()), Some(1));
        assert_eq!(model.running_low().and_then(|low| low.new_games), None);
    }

    #[test]
    fn returning_to_a_new_revision_searches_new_too_once_it_was_opened() {
        let (mut model, _) = discover_with(low_page(1..=3, 109));
        model.update(Input::Left { revision: 3 });

        let effects = model.update(returned(4, &[]));

        assert_eq!(effects.requests.len(), 2);
        assert_eq!(windowed(&effects).len(), 1);
    }

    #[test]
    fn a_family_that_is_gone_gives_way_in_new_too() {
        let saved = discover_options(SearchOptions::default());
        let (mut model, _) = DiscoverModel::open(DiscoverStart {
            new: family_options(&new_options(&saved), "gone"),
            ..start()
        });
        model.update(Input::Left { revision: 1 });
        let Input::Returned(mut now) = returned(2, &["saved"]) else {
            unreachable!();
        };
        now.saved_new = family_options(&new_options(&saved), "saved");

        model.update(Input::Returned(now));

        assert_eq!(model.fresh().options().family.as_deref(), Some("saved"));
    }

    fn voted(kind: VoteKind) -> Input {
        Input::Answer(Answer::Voted {
            kind,
            result: Ok(()),
            votes_last_day: 5,
        })
    }

    fn played(result: Result<bool, Arc<PlayedElsewhereError>>) -> Input {
        Input::Answer(Answer::Played {
            name: "Game 1".to_string(),
            result,
        })
    }

    fn save(model: &mut DiscoverModel, change: SaveChange) -> Effects {
        model.update(Input::Save {
            id: AppId(1),
            change,
        })
    }

    fn saved(effects: &Effects, result: Result<Option<BTreeSet<ListId>>, Arc<SaveError>>) -> Input {
        let save = effects
            .requests
            .iter()
            .find_map(|request| match request {
                Request::Save(save) => Some(save.clone()),
                _ => None,
            })
            .expect("a save");
        Input::Answer(Answer::Saved {
            save,
            result,
            votes_last_day: 5,
        })
    }

    fn start() -> DiscoverStart {
        let options = discover_options(SearchOptions::default());
        let new = new_options(&options);
        DiscoverStart {
            options: options.clone(),
            new: new.clone(),
            upcoming: UpcomingOptions::default(),
            saved_options: options,
            saved_new: new,
            saved_upcoming: UpcomingOptions::default(),
            families: Vec::new(),
            votes_last_day: 0,
            bet_every: 10,
            has_upcoming_games: true,
            revision: 0,
        }
    }

    fn returned(revision: u64, families: &[&str]) -> Input {
        Input::Returned(Box::new(DiscoverStart {
            families: families.iter().map(ToString::to_string).collect(),
            votes_last_day: 9,
            revision,
            ..start()
        }))
    }

    fn discover() -> DiscoverModel {
        let (mut model, effects) = DiscoverModel::open(start());
        model.update(Input::Answer(Answer::Released(first(
            searched(&effects),
            page(1..=3),
        ))));
        model
    }

    fn on_upcoming(page: UpcomingList) -> DiscoverModel {
        let mut model = discover();
        let effects = model.update(Input::Side(Side::Upcoming));
        answer_upcoming(&mut model, &effects, page);
        model
    }

    fn answer_upcoming(
        model: &mut DiscoverModel,
        effects: &Effects,
        page: UpcomingList,
    ) -> Effects {
        let search = effects
            .requests
            .iter()
            .find_map(|request| match request {
                Request::Upcoming { search, .. } => Some(*search),
                _ => None,
            })
            .expect("a search");
        model.update(Input::Answer(Answer::Upcoming(ListAnswer::First {
            search,
            result: Ok(page),
        })))
    }

    fn upcoming_page(ids: std::ops::RangeInclusive<u32>) -> UpcomingList {
        UpcomingList {
            shown: ids.clone().map(AppId).collect(),
            games: ids.map(coming).collect(),
            family: None,
        }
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
            left: 1000,
            loosenings: Vec::new(),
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
