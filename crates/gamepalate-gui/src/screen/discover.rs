pub(crate) mod filters;
mod queue;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gamepalate_app::{
    AppId, Blame, Continuation, FilterOptions, Gamepalate, KnownFrom, ListId, RecommendError,
    Recommendation, RecommendedGame, RecommendedUpcoming, SaveChange, SearchOptions, TrailerPlace,
    UpcomingList, UpcomingOptions, VoteKind,
};
use iced::{
    Center, Element, Event, Fill, Length, Size, Subscription, Task, event,
    keyboard::{self, Key, key::Named},
    mouse, padding,
    widget::{
        Column, button, column, container, mouse_area, opaque, pick_list, responsive, row,
        scrollable, space, stack, text, tooltip,
    },
};

use self::{
    filters::{Action, Panel, Sort, Source, UpcomingOrder},
    queue::Queue,
};
use super::{
    Toasts,
    game::{self, Link, Pick, VOTE_HEIGHT},
    save_menu::{self, NO_LISTS, SaveMenu},
    sentence,
    showcase::{self, Showcase},
};
use crate::{font, format, style};

static SEARCHES: AtomicU64 = AtomicU64::new(0);
const FROM_MAX_WIDTH: f32 = 240.0;
const SUMMARY_CHARS: usize = 60;
const COMPACT_WIDTH: f32 = 1100.0;
const FLASH_DURATION: Duration = Duration::from_millis(600);
const SIDE_WIDTH: f32 = 360.0;
const MIN_SHOT_WIDTH: f32 = 480.0;
const CARD_SPACING: f32 = 32.0;
const INFO_SPACING: f32 = 14.0;
const TITLE_SPACING: f32 = 12.0;
const HEADER_SPACING: f32 = 16.0;
// Between the figures and the small lines about the game.
const FACTS_SPACING: f32 = 16.0;
const SIMILAR_SIZE: f32 = 17.0;
// Between the parts of the column: what the game is, why it's here, what you can open.
const GROUP_SPACING: f32 = 24.0;
const THUMBNAIL_WIDTH: f32 = 144.0;
const SIMILAR_LINE_HEIGHT: f32 = 1.1;
const SIMILAR_GAP: f32 = 12.0;
const SCROLLBAR_GAP: f32 = 12.0;
const GAME_PADDING: f32 = 16.0;
const FILTERS_HEIGHT: f32 = 34.0;
// The gap between the controls of the filters bar, and the one inside a label and its control
const BAR_SPACING: f32 = 12.0;
const LABEL_SPACING: f32 = 6.0;
const FILTERS_PADDING: f32 = 8.0;
const VOTES_PADDING: f32 = 10.0;
const SEPARATOR: f32 = 1.0;
const HINT_WIDTH: f32 = 200.0;
const MEDIA_BELOW: f32 = 80.0;
const SIDE_HEIGHT: f32 = 560.0;
const STACKED_BELOW: f32 = 440.0;
const STACKED_TOP: f32 = 24.0;
const SKELETON_LINE: f32 = 12.0;
const SKELETON_TITLE: f32 = 26.0;
const SKELETON_FIGURE: f32 = 34.0;

pub struct Discover {
    gamepalate: Arc<Gamepalate>,
    options: SearchOptions,
    sources: Vec<Source>,
    panel: Panel,
    panel_open: bool,
    undo: Option<SearchOptions>,
    searches: u64,
    updating: bool,
    empty_because: Option<Blame>,
    votes_this_session: usize,
    votes_last_day: usize,
    bet_every: usize,
    toasts: Toasts,
    played: Option<AppId>,
    /// The games saved here and their lists, so Back finds them as they were left.
    saved: HashMap<AppId, BTreeSet<ListId>>,
    save_menu: SaveMenu,
    flash: Option<Flash>,
    timers_started: u64,
    showcase: Showcase,
    state: State,
    side: Side,
    upcoming: Upcoming,
}

/// The two sets of games of Discover: the catalog, and the games still to come out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Released,
    Upcoming,
}

type UpcomingState = State<RecommendedUpcoming, HashSet<AppId>>;

/// Upcoming, with its own options and games, so Released goes on from where it was left.
struct Upcoming {
    options: UpcomingOptions,
    panel: Panel,
    undo: Option<UpcomingOptions>,
    searches: u64,
    updating: bool,
    // None until the side is first shown
    state: Option<UpcomingState>,
}

struct Flash {
    id: u64,
    pick: Pick,
}

#[derive(Clone, Debug)]
pub enum Message {
    Recommended(u64, Result<Recommendation, RecommendError>),
    MoreRecommended(u64, Result<Recommendation, RecommendError>),
    Upcoming(u64, Result<UpcomingList, RecommendError>),
    MoreUpcoming(u64, Result<UpcomingList, RecommendError>),
    Side(Side),
    Source(Source),
    Sort(Sort),
    UpcomingOrder(UpcomingOrder),
    Filters(filters::Message),
    ToggleFilters,
    CloseFilters,
    ResetFilters,
    UndoFilters,
    FiltersSaved(Result<(), String>),
    Previous,
    Later,
    LaterSaved(Result<(), String>),
    Vote(Pick),
    VoteSaved(Result<(), String>),
    Played,
    PlayedSaved(String, Result<bool, String>),
    Save,
    SaveMenu(save_menu::Message),
    /// The game, its lists before the change, whether it was newly saved, and the result.
    SaveDone(AppId, Option<BTreeSet<ListId>>, bool, Result<(), String>),
    ListCreated(AppId, Result<ListId, String>),
    Undo,
    Undone(Result<(), String>),
    Open(Link),
    HideToast(u64),
    EndFlash(u64),
    Showcase(showcase::Message),
    OpenSimilar(AppId),
}

enum State<G = RecommendedGame, C = Continuation> {
    Loading,
    Ready(Queue<G, C>),
    Failed(String),
}

impl Discover {
    pub fn new(gamepalate: &Arc<Gamepalate>) -> (Discover, Task<Message>) {
        Discover::opened(gamepalate, None)
    }

    pub fn from_family(gamepalate: &Arc<Gamepalate>, family: String) -> (Discover, Task<Message>) {
        Discover::opened(gamepalate, Some(family))
    }

    fn opened(gamepalate: &Arc<Gamepalate>, family: Option<String>) -> (Discover, Task<Message>) {
        let saved = saved_options(gamepalate);
        let options = match &family {
            Some(family) => family_options(&saved, family),
            None => saved.clone(),
        };
        let panel = Panel::new(
            gamepalate.tag_names(),
            &gamepalate.config_filters(),
            format::currency_symbol(gamepalate.currency()),
            &options,
        );
        let changed = options != saved;
        let saved_upcoming = saved_upcoming(gamepalate);
        let upcoming_options = match &family {
            Some(family) => UpcomingOptions {
                family: Some(family.clone()),
                signals_only: false,
                ..saved_upcoming.clone()
            },
            None => saved_upcoming.clone(),
        };
        let upcoming_changed = upcoming_options != saved_upcoming;
        let upcoming = Upcoming {
            panel: Panel::new(
                gamepalate.tag_names(),
                &gamepalate.config_filters(),
                format::currency_symbol(gamepalate.currency()),
                &filters::upcoming_search(&upcoming_options),
            )
            .for_upcoming(),
            options: upcoming_options,
            undo: upcoming_changed.then_some(saved_upcoming),
            searches: 0,
            updating: upcoming_changed,
            state: None,
        };
        let mut discover = Discover {
            gamepalate: Arc::clone(gamepalate),
            options,
            sources: filters::sources(gamepalate.family_names()),
            panel,
            panel_open: false,
            undo: changed.then_some(saved),
            searches: 0,
            updating: changed,
            empty_because: None,
            votes_this_session: 0,
            votes_last_day: gamepalate.votes_in_last_day(),
            bet_every: gamepalate.bet_every(),
            toasts: Toasts::default(),
            played: None,
            saved: HashMap::new(),
            save_menu: SaveMenu::new(gamepalate),
            flash: None,
            timers_started: 0,
            showcase: Showcase::new(gamepalate, showcase::Thumbnails::LARGE),
            state: State::Loading,
            side: Side::Released,
            upcoming,
        };
        let task = discover.recommend();

        (discover, task)
    }

    pub fn use_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) {
        self.gamepalate = Arc::clone(gamepalate);
        self.save_menu = SaveMenu::new(gamepalate);
    }

    /// Votes, corrections or families changed on another page: the games start again from the
    /// first, and the game shown stays until they are ready. A family that is gone gives way to
    /// the saved choice, which follows renames.
    pub fn renew(&mut self) -> Task<Message> {
        let families = self.gamepalate.family_names();
        if let Some(family) = &self.options.family
            && !families.contains(family)
        {
            self.options.family = saved_options(&self.gamepalate)
                .family
                .filter(|saved| families.contains(saved));
        }
        if let Some(family) = &self.upcoming.options.family
            && !families.contains(family)
        {
            self.upcoming.options.family = saved_upcoming(&self.gamepalate)
                .family
                .filter(|saved| families.contains(saved));
        }
        self.sources = filters::sources(families);
        self.votes_last_day = self.gamepalate.votes_in_last_day();
        let upcoming = if self.upcoming.state.is_some() {
            self.find_upcoming()
        } else {
            Task::none()
        };
        Task::batch([self.recommend(), upcoming])
    }

    pub fn resized(&mut self) {
        self.showcase.resized();
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        if self.showcase.is_open() {
            if matches!(message, Message::CloseFilters) {
                return self.update(Message::Showcase(showcase::Message::Close));
            }
            if stopped_by_popup(&message) {
                return Task::none();
            }
        }
        if self.panel_open && acts_on_the_game(&message) {
            return Task::none();
        }
        if stops_the_trailer(&message) {
            self.showcase.stop_trailer();
        }
        let task = self.handle(message);
        self.save_menu.keep_for(self.current().map(Shown::id));
        let has_reviews = self.current().is_some_and(Shown::has_reviews);
        self.showcase
            .follow(self.current().map(Shown::id), has_reviews);

        Task::batch([task, self.load()])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            message if !acts_on(self.side, &message) => {}
            Message::Recommended(search, _) | Message::MoreRecommended(search, _)
                if search != self.searches => {}
            Message::Upcoming(search, _) | Message::MoreUpcoming(search, _)
                if search != self.upcoming.searches => {}
            Message::Upcoming(_, Ok(list)) => {
                let save = if std::mem::take(&mut self.upcoming.updating) {
                    self.save_upcoming()
                } else {
                    Task::none()
                };
                let mut queue = Queue::new(list.games, list.shown);
                let load = queue.wants_next();
                self.upcoming.state = Some(State::Ready(queue));
                return Task::batch([save, self.load_more_upcoming_if(load)]);
            }
            Message::Upcoming(_, Err(error)) => {
                let upcoming = &mut self.upcoming;
                let updating = std::mem::take(&mut upcoming.updating);
                let shown = matches!(upcoming.state, Some(State::Ready(_)));
                let previous = upcoming.undo.take().filter(|_| updating && shown);
                let Some(previous) = previous else {
                    upcoming.state = Some(State::Failed(error.to_string()));
                    return Task::none();
                };
                upcoming.options = previous;
                upcoming
                    .panel
                    .show(&filters::upcoming_search(&upcoming.options));
                let load = match &mut upcoming.state {
                    Some(State::Ready(queue)) => {
                        queue.failed();
                        queue.wants_next()
                    }
                    _ => false,
                };
                return Task::batch([
                    self.show_toast(error.to_string()),
                    self.load_more_upcoming_if(load),
                ]);
            }
            Message::MoreUpcoming(..) if self.upcoming.updating => {}
            Message::MoreUpcoming(_, result) => {
                if let Some(State::Ready(queue)) = &mut self.upcoming.state {
                    match result {
                        Ok(list) => queue.receive(list.games, list.shown),
                        Err(error) => {
                            queue.failed();
                            return self.show_toast(error.to_string());
                        }
                    }
                    if queue.wants_next() {
                        return self.load_more_upcoming();
                    }
                }
            }
            Message::Side(side) => {
                self.panel_open = false;
                if choose_side(&mut self.side, &mut self.upcoming.state, side) {
                    return self.find_upcoming();
                }
            }
            Message::Previous if self.side == Side::Upcoming => {
                if let Some(State::Ready(queue)) = &mut self.upcoming.state {
                    queue.back();
                }
            }
            Message::Recommended(_, Ok(recommendation)) => {
                let save = if std::mem::take(&mut self.updating) {
                    self.save_filters()
                } else {
                    Task::none()
                };
                self.empty_because = recommendation.empty_because;
                let mut queue = Queue::new(recommendation.games, recommendation.continuation);
                let load = queue.wants_next();
                self.state = State::Ready(queue);
                return Task::batch([save, self.load_more_if(load)]);
            }
            Message::Recommended(_, Err(error)) => {
                let updating = std::mem::take(&mut self.updating);
                let shown = matches!(self.state, State::Ready(_));
                let previous = self.undo.take().filter(|_| updating && shown);
                let Some(previous) = previous else {
                    self.state = State::Failed(error.to_string());
                    return Task::none();
                };
                self.options = previous;
                self.panel.show(&self.options);
                let load = match &mut self.state {
                    State::Ready(queue) => {
                        queue.failed();
                        queue.wants_next()
                    }
                    State::Loading | State::Failed(_) => false,
                };
                return Task::batch([self.show_toast(error.to_string()), self.load_more_if(load)]);
            }
            Message::MoreRecommended(..) if self.updating => {}
            Message::MoreRecommended(_, result) => {
                if let State::Ready(queue) = &mut self.state {
                    match result {
                        Ok(recommendation) => {
                            queue.receive(recommendation.games, recommendation.continuation)
                        }
                        Err(error) => {
                            queue.failed();
                            return self.show_toast(error.to_string());
                        }
                    }
                    if queue.wants_next() {
                        return self.load_more();
                    }
                }
            }
            Message::Previous => {
                if let State::Ready(queue) = &mut self.state {
                    queue.back();
                }
            }
            Message::Later => {
                if let Some(id) = self.current().map(Shown::id) {
                    self.saved.remove(&id);
                }
                let save = self.current().map(|game| {
                    let gamepalate = Arc::clone(&self.gamepalate);
                    let (id, bet) = (game.id(), game.bet());
                    Task::perform(
                        async move {
                            gamepalate
                                .vote(id, VoteKind::Later, bet, false)
                                .map_err(|error| error.to_string())
                        },
                        Message::LaterSaved,
                    )
                });
                return Task::batch(save.into_iter().chain([self.advance()]));
            }
            Message::LaterSaved(Ok(())) => {}
            Message::LaterSaved(Err(error)) => return self.show_toast(error),
            Message::Vote(pick) => {
                if let (Some(game), Some(kind)) = (self.current(), pick.ballot()) {
                    let text = format::voted(game.name(), pick);
                    let gamepalate = Arc::clone(&self.gamepalate);
                    let (id, bet) = (game.id(), game.bet());
                    if kind != VoteKind::WouldTry {
                        self.saved.remove(&id);
                    }
                    let save = Task::perform(
                        async move {
                            gamepalate
                                .vote(id, kind, bet, false)
                                .map_err(|error| error.to_string())
                        },
                        Message::VoteSaved,
                    );
                    return Task::batch([
                        save,
                        self.show_toast(text),
                        self.flash(pick),
                        self.advance(),
                    ]);
                }
            }
            Message::VoteSaved(Ok(())) => {
                self.votes_this_session += 1;
                self.votes_last_day = self.gamepalate.votes_in_last_day();
            }
            Message::VoteSaved(Err(error)) => return self.show_toast(error),
            Message::Played => {
                if let Some(game) = self.current() {
                    let (id, name) = (game.id(), game.name().to_string());
                    let gamepalate = Arc::clone(&self.gamepalate);
                    self.played = Some(id);
                    self.saved.remove(&id);
                    let save = Task::perform(
                        async move {
                            gamepalate
                                .set_played_elsewhere(id, true)
                                .map_err(|error| sentence(&error.to_string()))
                        },
                        move |result| Message::PlayedSaved(name.clone(), result),
                    );
                    return Task::batch([save, self.flash(Pick::Played), self.advance()]);
                }
            }
            Message::PlayedSaved(name, Ok(before)) => {
                self.votes_this_session += 1;
                if before {
                    self.played = None;
                }
                let text = format::elsewhere_text(&name, true);
                return self.toasts.show(text, !before, Message::HideToast);
            }
            Message::PlayedSaved(_, Err(error)) => {
                self.played = None;
                return self.show_toast(error);
            }
            Message::Save => {
                if let Some(id) = self.current().map(Shown::id) {
                    self.save_menu.open(&self.gamepalate, id);
                }
            }
            Message::SaveMenu(message) => {
                let Some(id) = self.save_menu.game() else {
                    return Task::none();
                };
                let lists = self.saved.get(&id);
                let (action, task) =
                    self.save_menu
                        .update(message, lists.is_some(), lists.unwrap_or(&NO_LISTS));
                let task = task.map(Message::SaveMenu);
                return match action {
                    Some(save_menu::Action::Save(change)) => {
                        Task::batch([task, self.change_saved(id, change)])
                    }
                    Some(save_menu::Action::Create(name)) => {
                        let gamepalate = Arc::clone(&self.gamepalate);
                        let create = Task::perform(
                            async move {
                                gamepalate
                                    .create_list(&name)
                                    .map_err(|error| sentence(&error.to_string()))
                            },
                            move |result| Message::ListCreated(id, result),
                        );
                        Task::batch([task, create])
                    }
                    None => task,
                };
            }
            Message::ListCreated(id, Ok(list)) => {
                self.save_menu.created(&self.gamepalate);
                if self.current().is_some_and(|game| game.id() == id) {
                    return self.change_saved(id, SaveChange::AddTo(list));
                }
            }
            Message::ListCreated(_, Err(error)) => self.save_menu.refused(error),
            Message::SaveDone(_, _, true, Ok(())) => {
                self.votes_this_session += 1;
                self.votes_last_day = self.gamepalate.votes_in_last_day();
            }
            Message::SaveDone(_, _, false, Ok(())) => {}
            Message::SaveDone(id, before, _, Err(error)) => {
                match before {
                    Some(lists) => self.saved.insert(id, lists),
                    None => self.saved.remove(&id),
                };
                return self.show_toast(error);
            }
            Message::Undo => {
                if let Some(id) = self.played.take() {
                    let gamepalate = Arc::clone(&self.gamepalate);
                    return Task::perform(
                        async move {
                            gamepalate
                                .set_played_elsewhere(id, false)
                                .map(|_| ())
                                .map_err(|error| sentence(&error.to_string()))
                        },
                        Message::Undone,
                    );
                }
            }
            Message::Undone(Ok(())) => return self.show_toast("Undone".to_string()),
            Message::Undone(Err(error)) => return self.show_toast(error),
            Message::Open(link) => {
                if let Some(game) = self.current() {
                    game::open(link, game.name(), game.store_url());
                }
            }
            Message::OpenSimilar(_) => {}
            Message::Source(source) if self.side == Side::Upcoming => {
                let search = filters::upcoming_search(&self.upcoming.options);
                let options = filters::with_search(
                    &self.upcoming.options,
                    filters::with_source(&search, source),
                );
                return self.search_upcoming_if_changed(options);
            }
            Message::Source(source) => {
                let options = filters::with_source(&self.options, source);
                return self.search_if_changed(options);
            }
            Message::UpcomingOrder(UpcomingOrder(sort)) => {
                let options = UpcomingOptions {
                    sort,
                    ..self.upcoming.options.clone()
                };
                return self.search_upcoming_if_changed(options);
            }
            Message::Sort(Sort(sort)) => {
                let options = SearchOptions {
                    sort,
                    ..self.options.clone()
                };
                return self.search_if_changed(options);
            }
            Message::Filters(message) => return self.change_filters(message),
            Message::ToggleFilters if self.panel_open => self.panel_open = false,
            Message::ToggleFilters if self.side == Side::Upcoming => {
                self.panel_open = true;
                let search = filters::upcoming_search(&self.upcoming.options);
                self.upcoming.panel.show(&search);
            }
            Message::ToggleFilters => {
                self.panel_open = true;
                self.panel.show(&self.options);
            }
            Message::CloseFilters => self.panel_open = false,
            Message::ResetFilters if self.side == Side::Upcoming => {
                let defaults = UpcomingOptions {
                    sort: self.upcoming.options.sort,
                    ..UpcomingOptions::default()
                };
                if defaults != self.upcoming.options {
                    self.upcoming
                        .panel
                        .show(&filters::upcoming_search(&defaults));
                    return self.search_upcoming(defaults);
                }
            }
            Message::UndoFilters if self.side == Side::Upcoming => {
                if let Some(previous) = self.upcoming.undo.clone() {
                    self.upcoming
                        .panel
                        .show(&filters::upcoming_search(&previous));
                    return self.search_upcoming(previous);
                }
            }
            Message::ResetFilters => {
                let defaults = discover_options(SearchOptions::default());
                if defaults != self.options {
                    self.panel.show(&defaults);
                    return self.search(defaults);
                }
            }
            Message::UndoFilters => {
                if let Some(previous) = self.undo.clone() {
                    self.panel.show(&previous);
                    return self.search(previous);
                }
            }
            Message::FiltersSaved(Ok(())) => {}
            Message::FiltersSaved(Err(error)) => return self.show_toast(error),
            Message::EndFlash(id) => {
                if self.flash.as_ref().is_some_and(|flash| flash.id == id) {
                    self.flash = None;
                }
            }
            Message::HideToast(id) => self.toasts.hide(id),
            Message::Showcase(message) => {
                return self.showcase.update(message).map(Message::Showcase);
            }
        }

        Task::none()
    }

    pub fn subscription(&self, keys: bool) -> Subscription<Message> {
        let trailer = self.showcase.subscription().map(Message::Showcase);
        if !keys {
            return trailer;
        }
        if self.save_menu.is_open() {
            return Subscription::batch([save_menu::keys().map(Message::SaveMenu), trailer]);
        }
        Subscription::batch([
            keyboard::listen().filter_map(key_message),
            event::listen_with(escape_message),
            trailer,
        ])
    }

    pub fn place_trailers(&mut self, place: TrailerPlace) -> Task<Message> {
        self.showcase.place_trailers(place).map(Message::Showcase)
    }

    /// Leaving Discover, or covering it with a game or the search, stops the trailer.
    pub fn stop_trailer(&mut self) {
        self.showcase.stop_trailer();
    }

    /// The videos of the About sheet stop while something covers Discover or it is set aside.
    pub fn cover(&mut self, covered: bool) {
        self.showcase.cover(covered);
    }

    pub fn view(&self, scale: f32) -> Element<'_, Message> {
        stack![responsive(move |size| self.screen(size, scale))]
            .push(self.showcase.zoom().map(|zoom| zoom.map(Message::Showcase)))
            .push(
                self.current()
                    .and_then(|game| self.showcase.popup(game.name()))
                    .map(|popup| popup.map(Message::Showcase)),
            )
            .into()
    }

    fn screen(&self, size: Size, scale: f32) -> Element<'_, Message> {
        let game_size = Size::new(
            size.width - 2.0 * GAME_PADDING,
            size.height
                - FILTERS_HEIGHT
                - VOTE_HEIGHT
                - 2.0 * VOTES_PADDING
                - 2.0 * SEPARATOR
                - 2.0 * GAME_PADDING,
        );
        let layout = Layout::new(game_size, showcase::max_screenshot_width(scale));
        let (left, right) = bar_edges(size.width, layout.width());
        let upcoming = self.side == Side::Upcoming;
        let search = match self.side {
            Side::Released => self.options.clone(),
            Side::Upcoming => filters::upcoming_search(&self.upcoming.options),
        };
        let updating = if upcoming {
            self.upcoming.updating
        } else {
            self.updating
        };
        let summary = if updating {
            Some("Updating…".to_string())
        } else {
            format::filters(&search, self.gamepalate.currency())
        };
        let arrow = if self.panel_open { '▴' } else { '▾' };
        let sort: Element<'_, Message> = if upcoming {
            pick_list(
                filters::UPCOMING_ORDERS,
                Some(UpcomingOrder(self.upcoming.options.sort)),
                Message::UpcomingOrder,
            )
            .text_size(font::NOTE_SIZE)
            .padding([4, 8])
            .style(style::dropdown)
            .menu_style(style::menu)
            .into()
        } else {
            let (sorts, sort) = filters::sorts(&self.options);
            pick_list(sorts, Some(sort), Message::Sort)
                .text_size(font::NOTE_SIZE)
                .padding([4, 8])
                .style(style::dropdown)
                .menu_style(style::menu)
                .into()
        };
        let sides = game::segmented(vec![
            ("Released", !upcoming, Message::Side(Side::Released)),
            ("Upcoming", upcoming, Message::Side(Side::Upcoming)),
        ]);
        let from = row![
            text("From").size(font::NOTE_SIZE).style(style::muted),
            container(
                pick_list(
                    self.sources.as_slice(),
                    Some(filters::source(&search)),
                    Message::Source
                )
                .text_size(font::NOTE_SIZE)
                .padding([4, 8])
                .style(style::dropdown)
                .menu_style(style::menu)
            )
            .max_width(FROM_MAX_WIDTH),
        ]
        .spacing(LABEL_SPACING)
        .align_y(Center);
        // The Filters button has no box until the pointer is on it, so its own padding counts as
        // space: what is left of the bar gap is what it takes to keep the gaps even to the eye.
        let tail = row![
            sort,
            button(text!("Filters (Ctrl+F) {arrow}").size(font::NOTE_SIZE))
                .padding([4.0, FILTERS_PADDING])
                .style(style::text_button)
                .on_press(Message::ToggleFilters),
        ]
        .push(
            container(summary.map(|summary| {
                let line = |line: String| {
                    text(line)
                        .size(font::NOTE_SIZE)
                        .style(style::muted)
                        .wrapping(text::Wrapping::None)
                };
                match format::short_filters(&summary, SUMMARY_CHARS) {
                    Some(short) => tooltip(
                        line(short),
                        container(text(summary).size(font::NOTE_SIZE))
                            .padding([6, 10])
                            .max_width(SIDE_WIDTH)
                            .style(style::popup),
                        tooltip::Position::Bottom,
                    )
                    .into(),
                    None => Element::from(line(summary)),
                }
            }))
            .width(Fill)
            .clip(true),
        )
        .spacing(BAR_SPACING - FILTERS_PADDING)
        .align_y(Center)
        .width(Fill);
        let line = row![sides, from, tail]
            .push(tooltip(
                text(format::votes_this_session(self.votes_this_session))
                    .size(font::NOTE_SIZE)
                    .style(style::muted)
                    .wrapping(text::Wrapping::None),
                container(text(format::votes_last_day(self.votes_last_day)).size(font::NOTE_SIZE))
                    .padding([6, 10])
                    .style(style::popup),
                tooltip::Position::Bottom,
            ))
            .spacing(BAR_SPACING)
            .align_y(Center);
        let filters = container(line)
            .padding(padding::left(left).right(right))
            .width(Fill)
            .height(FILTERS_HEIGHT)
            .align_y(Center);
        let panel = if upcoming {
            &self.upcoming.panel
        } else {
            &self.panel
        };
        let popup = self.panel_open.then(|| {
            let panel = container(scrollable(panel.view().map(Message::Filters)).spacing(8))
                .padding(20)
                .style(style::popup);
            stack![
                opaque(
                    mouse_area(space().width(Fill).height(Fill)).on_press(Message::CloseFilters)
                ),
                container(opaque(panel)).padding(padding::top(8).left(left)),
            ]
        });
        let toast = self.toasts.view(Message::Undo);
        let game = container(self.game(layout, game_size.height, scale))
            .padding(GAME_PADDING)
            .width(Fill)
            .height(Fill)
            .clip(true);
        let shown = match self.side {
            Side::Released => matches!(self.state, State::Ready(_)),
            Side::Upcoming => matches!(self.upcoming.state, Some(State::Ready(_))),
        };
        let veil = (updating && shown).then(|| {
            container(text("Updating…").style(style::muted))
                .center(Fill)
                .style(style::veil)
        });
        let main = stack![game].push(veil).push(toast);
        let votes = container(
            container(self.vote_row(size.width - left - right, layout)).height(VOTE_HEIGHT),
        )
        .padding(
            padding::top(VOTES_PADDING)
                .bottom(VOTES_PADDING)
                .left(left)
                .right(right),
        )
        .width(Fill);

        let below = stack![column![main, style::separator(), votes]].push(popup);

        column![filters, style::separator(), below].into()
    }

    fn vote_row(&self, width: f32, layout: Layout) -> Element<'_, Message> {
        let compact = width < COMPACT_WIDTH;
        let available = match layout {
            Layout::Beside(shot_width) => shot_width,
            Layout::Stacked(_) => width - game::LINKS_WIDTH,
        };
        let save_space = game::SAVE_SPACE;
        let vote_width = game::vote_width(
            available,
            save_space + if compact { 0.0 } else { HINT_WIDTH },
        );
        let game = self.current();
        let released = self.side == Side::Released;
        let hints = (!compact).then(|| {
            let moves: Element<'_, Message> = if released {
                game::moves(
                    game.is_some().then_some(Message::Later),
                    Some(Message::Previous),
                )
                .into()
            } else {
                game::key_button("⌫", "Back", font::BAR_SIZE, Some(Message::Previous))
            };
            row![style::divider(), moves]
                .spacing(game::ACTION_SPACING)
                .align_y(Center)
        });
        let flashed = self.flash.as_ref().map(|flash| flash.pick);
        let would_try_hours = if released {
            self.gamepalate.would_try_hours()
        } else {
            self.gamepalate.upcoming_would_try_hours()
        };
        let elsewhere_hours = self.gamepalate.elsewhere_hours();
        let votes = game::vote_buttons(
            |key, pick| {
                let message = match pick {
                    Pick::Played => Message::Played,
                    pick => Message::Vote(pick),
                };
                game::vote_button(
                    key,
                    pick,
                    game::tip(pick, would_try_hours, elsewhere_hours),
                    compact,
                    vote_width,
                    game.is_some().then_some(message),
                    flashed == Some(pick),
                )
            },
            released,
            released.then(|| {
                let lists = game.and_then(|game| self.saved.get(&game.id()));
                self.save_menu.save(
                    lists.is_some(),
                    lists.unwrap_or(&NO_LISTS),
                    game.is_some().then_some(Message::Save),
                    Message::SaveMenu,
                )
            }),
        )
        .push(hints);
        let links = game::links(|link| game.is_some().then_some(Message::Open(link)));
        let (votes, spacing) = match layout {
            Layout::Beside(shot_width) => (votes.width(shot_width), CARD_SPACING),
            Layout::Stacked(_) => (votes.width(Fill), 8.0),
        };

        row![votes, links]
            .spacing(spacing)
            .height(Fill)
            .align_y(Center)
            .into()
    }

    /// Saves the change to Save on `id`, the game shown. A game that is saved moves on to
    /// the next, as a vote does; a game that had it already stays.
    fn change_saved(&mut self, id: AppId, change: SaveChange) -> Task<Message> {
        let Some(game) = self.current().filter(|game| game.id() == id) else {
            return Task::none();
        };
        let (bet, name) = (game.bet(), game.name().to_string());
        let before = self.saved.get(&id).cloned();
        let newly_saved = moves_on(before.as_ref(), change);
        let text = match change {
            SaveChange::Save | SaveChange::Unsave => format::save_toast(&name, change.saves()),
            SaveChange::AddTo(list) => format::list_toast(self.save_menu.name(list), true),
            SaveChange::RemoveFrom(list) => format::list_toast(self.save_menu.name(list), false),
        };
        change_saved_lists(&mut self.saved, id, change);
        let gamepalate = Arc::clone(&self.gamepalate);
        let save = Task::perform(
            async move {
                gamepalate
                    .save(id, change, bet, false)
                    .map_err(|error| error.to_string())
            },
            move |result| Message::SaveDone(id, before.clone(), newly_saved, result),
        );
        let toast = self.show_toast(text);
        if !newly_saved {
            return Task::batch([save, toast]);
        }
        self.save_menu.close();
        Task::batch([
            save,
            toast,
            self.flash(Pick::Vote(VoteKind::WouldTry)),
            self.advance(),
        ])
    }

    fn advance(&mut self) -> Task<Message> {
        if self.side == Side::Upcoming {
            let load = match &mut self.upcoming.state {
                Some(State::Ready(queue)) => queue.advance(),
                _ => false,
            };
            return self.load_more_upcoming_if(load);
        }
        let load = match &mut self.state {
            State::Ready(queue) => queue.advance(),
            State::Loading | State::Failed(_) => false,
        };

        self.load_more_if(load)
    }

    fn load_more_if(&self, load: bool) -> Task<Message> {
        if load { self.load_more() } else { Task::none() }
    }

    fn recommend(&mut self) -> Task<Message> {
        self.searches = SEARCHES.fetch_add(1, Ordering::Relaxed) + 1;
        let search = self.searches;
        let gamepalate = Arc::clone(&self.gamepalate);
        let options = self.options.clone();

        Task::perform(
            async move { gamepalate.recommend(&options) },
            move |result| Message::Recommended(search, result),
        )
    }

    fn search(&mut self, options: SearchOptions) -> Task<Message> {
        self.undo = Some(std::mem::replace(&mut self.options, options));
        self.updating = true;
        self.recommend()
    }

    fn search_if_changed(&mut self, options: SearchOptions) -> Task<Message> {
        if options == self.options {
            Task::none()
        } else {
            self.search(options)
        }
    }

    fn change_filters(&mut self, message: filters::Message) -> Task<Message> {
        if self.side == Side::Upcoming {
            let search = filters::upcoming_search(&self.upcoming.options);
            return match self.upcoming.panel.update(&search, message) {
                Action::Stay => Task::none(),
                Action::Close => {
                    self.panel_open = false;
                    Task::none()
                }
                Action::Search(search) => {
                    self.panel_open = false;
                    let options = filters::with_search(&self.upcoming.options, search);
                    self.search_upcoming(options)
                }
            };
        }
        match self.panel.update(&self.options, message) {
            Action::Stay => Task::none(),
            Action::Close => {
                self.panel_open = false;
                Task::none()
            }
            Action::Search(options) => {
                self.panel_open = false;
                self.search(options)
            }
        }
    }

    fn save_filters(&self) -> Task<Message> {
        let gamepalate = Arc::clone(&self.gamepalate);
        let search = self.options.clone();

        Task::perform(
            async move {
                gamepalate
                    .change_gui_settings(|settings| settings.search = search)
                    .map_err(|error| error.to_string())
            },
            Message::FiltersSaved,
        )
    }

    fn load_more(&self) -> Task<Message> {
        let State::Ready(queue) = &self.state else {
            return Task::none();
        };
        let gamepalate = Arc::clone(&self.gamepalate);
        let options = self.options.clone();
        let continuation = queue.continuation().clone();
        let search = self.searches;

        Task::perform(
            async move { gamepalate.recommend_after(&options, &continuation) },
            move |result| Message::MoreRecommended(search, result),
        )
    }

    fn find_upcoming(&mut self) -> Task<Message> {
        self.upcoming.searches = SEARCHES.fetch_add(1, Ordering::Relaxed) + 1;
        let search = self.upcoming.searches;
        let gamepalate = Arc::clone(&self.gamepalate);
        let options = self.upcoming.options.clone();

        Task::perform(
            async move { gamepalate.upcoming(&options) },
            move |result| Message::Upcoming(search, result),
        )
    }

    fn search_upcoming(&mut self, options: UpcomingOptions) -> Task<Message> {
        self.upcoming.undo = Some(std::mem::replace(&mut self.upcoming.options, options));
        self.upcoming.updating = true;
        self.find_upcoming()
    }

    fn search_upcoming_if_changed(&mut self, options: UpcomingOptions) -> Task<Message> {
        if options == self.upcoming.options {
            Task::none()
        } else {
            self.search_upcoming(options)
        }
    }

    fn save_upcoming(&self) -> Task<Message> {
        let gamepalate = Arc::clone(&self.gamepalate);
        let upcoming = self.upcoming.options.clone();

        Task::perform(
            async move {
                gamepalate
                    .change_gui_settings(|settings| settings.upcoming = upcoming)
                    .map_err(|error| error.to_string())
            },
            Message::FiltersSaved,
        )
    }

    fn load_more_upcoming_if(&self, load: bool) -> Task<Message> {
        if load {
            self.load_more_upcoming()
        } else {
            Task::none()
        }
    }

    fn load_more_upcoming(&self) -> Task<Message> {
        let Some(State::Ready(queue)) = &self.upcoming.state else {
            return Task::none();
        };
        let gamepalate = Arc::clone(&self.gamepalate);
        let options = self.upcoming.options.clone();
        let shown = queue.continuation().clone();
        let search = self.upcoming.searches;

        Task::perform(
            async move { gamepalate.upcoming_after(&options, &shown) },
            move |result| Message::MoreUpcoming(search, result),
        )
    }

    fn show_toast(&mut self, text: String) -> Task<Message> {
        self.toasts.show(text, false, Message::HideToast)
    }

    fn flash(&mut self, pick: Pick) -> Task<Message> {
        let id = self.start_timer();
        self.flash = Some(Flash { id, pick });

        after(FLASH_DURATION, Message::EndFlash(id))
    }

    fn start_timer(&mut self) -> u64 {
        self.timers_started += 1;
        self.timers_started
    }

    fn load(&mut self) -> Task<Message> {
        let ids = match (self.side, &self.state, &self.upcoming.state) {
            (Side::Released, State::Ready(queue), _) => ahead_ids(queue),
            (Side::Upcoming, _, Some(State::Ready(queue))) => ahead_ids(queue),
            _ => return Task::none(),
        };
        let (ahead, nearby, similar) = ids;

        self.showcase
            .load(&ahead, &nearby, &similar)
            .map(Message::Showcase)
    }

    fn card<'a>(
        &'a self,
        waiting: bool,
        game: Shown<'a>,
        layout: Layout,
        height: f32,
        scale: f32,
    ) -> Element<'a, Message> {
        let (shot_width, shot_height) = layout.shot_size();
        let id = game.id();
        let content: Element<'a, Message> = match layout {
            Layout::Beside(_) => row![
                self.showcase
                    .media(id, shot_width, shot_height, scale)
                    .map(Message::Showcase),
                column![
                    self.summary(game, SIDE_WIDTH, true),
                    self.reasons(waiting, game, false)
                ]
                .spacing(GROUP_SPACING)
                .width(SIDE_WIDTH),
            ]
            .spacing(CARD_SPACING)
            .into(),
            Layout::Stacked(_) => {
                let header_width = ((shot_width - CARD_SPACING) / 2.0).min(SIDE_WIDTH);
                column![
                    row![
                        self.summary(game, header_width, false).width(header_width),
                        self.reasons(waiting, game, true).width(Fill),
                    ]
                    .spacing(CARD_SPACING),
                    self.showcase
                        .gallery(id, shot_width, shot_height, scale)
                        .map(Message::Showcase),
                ]
                .spacing(CARD_SPACING)
                .width(shot_width)
                .into()
            }
        };

        scrollable(
            container(content)
                .center_x(Fill)
                .padding(padding::right(SCROLLBAR_GAP).top(layout.top_space(height))),
        )
        .height(Fill)
        .into()
    }

    fn summary<'a>(
        &'a self,
        game: Shown<'a>,
        header_width: f32,
        beside: bool,
    ) -> Column<'a, Message> {
        let currency = self.gamepalate.currency();
        let figures: Element<'a, Message> = match game {
            Shown::Upcoming(game) => {
                game::coming(format::coming(game.release_date, game.release_precision))
            }
            Shown::Released(game) => {
                let reviews = game::reviews(
                    &game.reviews,
                    Message::Showcase(showcase::Message::ToggleReviews),
                );
                if beside {
                    let (shift, gap) = game::beside_reviews();
                    let price = game::price_row(&game.price, currency, gap);

                    row![
                        container(reviews).width(THUMBNAIL_WIDTH + SIMILAR_GAP),
                        container(price).padding(padding::top(shift)),
                    ]
                    .into()
                } else {
                    let price = game::price_row(&game.price, currency, game::PRICE_GAP);

                    column![reviews, price].spacing(INFO_SPACING).into()
                }
            }
        };

        column![
            game::with_bet(
                self.showcase
                    .header(game.id(), header_width, header_width * 215.0 / 460.0)
                    .map(Message::Showcase),
                game.bet().then_some(self.bet_every),
            ),
            column![column![game::title(game.name()), figures].spacing(TITLE_SPACING),]
                .push(
                    self.showcase
                        .facts(game.id(), game.tags())
                        .map(|facts| facts.map(Message::Showcase)),
                )
                .spacing(FACTS_SPACING),
        ]
        .spacing(HEADER_SPACING)
    }

    fn reasons<'a>(
        &'a self,
        waiting: bool,
        game: Shown<'a>,
        with_description: bool,
    ) -> Column<'a, Message> {
        let waiting = waiting.then(|| {
            text("Loading the next games…")
                .size(font::NOTE_SIZE)
                .style(style::muted)
        });

        column![]
            .push(self.similar(game))
            .push(self.why(game))
            .push(
                with_description
                    .then(|| self.showcase.description(game.id()))
                    .flatten()
                    .map(|description| description.map(Message::Showcase)),
            )
            .push(
                self.showcase
                    .more(game.id(), false)
                    .map(|more| more.map(Message::Showcase)),
            )
            .push(waiting)
            .spacing(GROUP_SPACING)
    }

    fn current(&self) -> Option<Shown<'_>> {
        shown(self.side, &self.state, &self.upcoming.state)
    }

    fn game(&self, layout: Layout, height: f32, scale: f32) -> Element<'_, Message> {
        let failed = |error: &str| -> Element<'_, Message> {
            column![
                text!("Error: {error}"),
                small_button("Reset filters", Message::ResetFilters),
            ]
            .spacing(12)
            .align_x(Center)
            .into()
        };
        let content: Element<'_, Message> = match (self.side, &self.upcoming.state) {
            (Side::Released, _) => match &self.state {
                State::Loading => skeleton(layout, height),
                State::Failed(error) => failed(error),
                State::Ready(queue) => match queue.current() {
                    None => self.empty(),
                    Some(game) => self.card(
                        queue.is_waiting(),
                        Shown::Released(game),
                        layout,
                        height,
                        scale,
                    ),
                },
            },
            (Side::Upcoming, None | Some(State::Loading)) => skeleton(layout, height),
            (Side::Upcoming, Some(State::Failed(error))) => failed(error),
            (Side::Upcoming, Some(State::Ready(queue))) => match queue.current() {
                None => self.empty(),
                Some(game) => self.card(
                    queue.is_waiting(),
                    Shown::Upcoming(game),
                    layout,
                    height,
                    scale,
                ),
            },
        };

        container(content).center(Fill).into()
    }

    fn empty(&self) -> Element<'_, Message> {
        let (text_line, undo) = match self.side {
            Side::Released => (
                format::empty_because(self.empty_because.as_ref()),
                self.undo.is_some(),
            ),
            Side::Upcoming => {
                let has_games = self.gamepalate.has_upcoming_games();
                if !has_games {
                    return text(upcoming_empty(has_games)).style(style::muted).into();
                }
                (
                    upcoming_empty(has_games).to_string(),
                    self.upcoming.undo.is_some(),
                )
            }
        };
        let buttons = row![small_button("Reset filters", Message::ResetFilters)]
            .push(undo.then(|| small_button("Undo last change", Message::UndoFilters)))
            .spacing(8);

        column![text(text_line).style(style::muted), buttons]
            .spacing(12)
            .align_x(Center)
            .into()
    }
}

impl Discover {
    fn similar<'a>(&self, game: Shown<'a>) -> Option<Element<'a, Message>> {
        let (similar_to, similar_to_id, known_from) = game.similar();
        similar_to.map(|name| {
            let label = column![
                text("Similar to").size(font::NOTE_SIZE).style(style::muted),
                text(name)
                    .size(SIMILAR_SIZE)
                    .font(font::SEMIBOLD)
                    .line_height(SIMILAR_LINE_HEIGHT),
            ]
            .push(
                known_from
                    .and_then(format::known_from)
                    .map(|line| text(line).size(font::NOTE_SIZE).style(style::muted)),
            )
            .spacing(showcase::LINE_SPACING);

            let similar = row![]
                .push(similar_to_id.map(|id| {
                    self.showcase
                        .thumbnail(id, THUMBNAIL_WIDTH, THUMBNAIL_WIDTH * 215.0 / 460.0)
                        .map(Message::Showcase)
                }))
                .push(label)
                .spacing(SIMILAR_GAP)
                .align_y(Center);

            match similar_to_id {
                Some(id) => mouse_area(similar)
                    .interaction(mouse::Interaction::Pointer)
                    .on_press(Message::OpenSimilar(id))
                    .into(),
                None => similar.into(),
            }
        })
    }

    fn why<'a>(&self, game: Shown<'a>) -> Option<Element<'a, Message>> {
        let lines = match game {
            Shown::Released(game) => vec![format::few_reviews(&game.reviews, game.quality)?],
            Shown::Upcoming(game) => liked_creators(
                game.liked_developer.as_deref(),
                game.liked_franchise.as_deref(),
            ),
        };
        if lines.is_empty() {
            return None;
        }

        Some(
            container(
                column![
                    text("Why this game")
                        .size(font::NOTE_SIZE)
                        .style(style::muted),
                ]
                .extend(
                    lines
                        .into_iter()
                        .map(|line| text(line).size(font::BAR_SIZE).into()),
                )
                .spacing(4),
            )
            .padding([10, 14])
            .width(Fill)
            .style(style::card)
            .into(),
        )
    }
}

fn small_button(label: &str, message: Message) -> Element<'_, Message> {
    button(text(label).size(font::NOTE_SIZE))
        .style(style::primary)
        .padding([4, 12])
        .on_press(message)
        .into()
}

/// The options of a Discover opened now from the start.
pub fn saved_options(gamepalate: &Gamepalate) -> SearchOptions {
    discover_options(gamepalate.gui_settings().search)
}

fn discover_options(saved: SearchOptions) -> SearchOptions {
    SearchOptions {
        limit: None,
        filters: FilterOptions {
            without_voted: true,
            ..saved.filters
        },
        ..saved
    }
}

fn saved_upcoming(gamepalate: &Gamepalate) -> UpcomingOptions {
    UpcomingOptions {
        limit: None,
        ..gamepalate.gui_settings().upcoming
    }
}

/// The game shown, from either side.
#[derive(Debug, Clone, Copy)]
enum Shown<'a> {
    Released(&'a RecommendedGame),
    Upcoming(&'a RecommendedUpcoming),
}

impl<'a> Shown<'a> {
    fn id(self) -> AppId {
        match self {
            Shown::Released(game) => game.id,
            Shown::Upcoming(game) => game.id,
        }
    }

    fn name(self) -> &'a str {
        match self {
            Shown::Released(game) => &game.name,
            Shown::Upcoming(game) => &game.name,
        }
    }

    fn store_url(self) -> &'a str {
        match self {
            Shown::Released(game) => &game.store_url,
            Shown::Upcoming(game) => &game.store_url,
        }
    }

    fn tags(self) -> &'a [String] {
        match self {
            Shown::Released(game) => &game.tags,
            Shown::Upcoming(game) => &game.tags,
        }
    }

    fn bet(self) -> bool {
        matches!(self, Shown::Released(game) if game.bet)
    }

    fn has_reviews(self) -> bool {
        matches!(self, Shown::Released(game) if game.reviews.total > 0)
    }

    /// The name of the game it is similar to, its id and how you know it.
    fn similar(self) -> (Option<&'a str>, Option<AppId>, Option<&'a KnownFrom>) {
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

trait Listed {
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

/// The games the showcase loads ahead: the next ones, those around the game shown, and the
/// games the next ones are similar to.
fn ahead_ids<G: Listed, C>(queue: &Queue<G, C>) -> (Vec<AppId>, Vec<AppId>, Vec<AppId>) {
    let ids = |games: &[G]| -> Vec<AppId> { games.iter().map(Listed::id).collect() };
    let similar = queue
        .upcoming(showcase::AHEAD)
        .iter()
        .filter_map(Listed::similar_to_id)
        .collect();

    (
        ids(queue.upcoming(showcase::AHEAD)),
        ids(queue.around(showcase::BEHIND, showcase::AHEAD)),
        similar,
    )
}

/// Shows `side`; true when its games are still to be asked for. Released keeps its games and
/// the one shown.
fn choose_side(shown: &mut Side, upcoming: &mut Option<UpcomingState>, side: Side) -> bool {
    *shown = side;
    if side == Side::Upcoming && upcoming.is_none() {
        *upcoming = Some(State::Loading);
        return true;
    }
    false
}

fn shown<'a>(
    side: Side,
    released: &'a State,
    upcoming: &'a Option<UpcomingState>,
) -> Option<Shown<'a>> {
    match (side, released, upcoming) {
        (Side::Released, State::Ready(queue), _) => queue.current().map(Shown::Released),
        (Side::Upcoming, _, Some(State::Ready(queue))) => queue.current().map(Shown::Upcoming),
        _ => None,
    }
}

/// Upcoming has only Would try and Not for me: Later, Played and Save do nothing there.
fn acts_on(side: Side, message: &Message) -> bool {
    side == Side::Released
        || !matches!(
            message,
            Message::Later | Message::Played | Message::Save | Message::SaveMenu(_)
        )
}

fn family_options(saved: &SearchOptions, family: &str) -> SearchOptions {
    SearchOptions {
        family: Some(family.to_string()),
        signals_only: false,
        ..saved.clone()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Layout {
    Beside(f32),
    Stacked(f32),
}

impl Layout {
    fn new(size: Size, max_shot: f32) -> Self {
        let width = size.width - SIDE_WIDTH - CARD_SPACING - SCROLLBAR_GAP;
        let beside = showcase::screenshot_width(
            width,
            size.height,
            showcase::SCREENSHOT_WIDTH,
            max_shot,
            showcase::Thumbnails::LARGE,
        )
        .max(MIN_SHOT_WIDTH);
        let stacked = (size.width - SCROLLBAR_GAP)
            .min(max_shot)
            .min((size.height - STACKED_BELOW) * 16.0 / 9.0);

        if stacked > beside {
            Self::Stacked(stacked)
        } else {
            Self::Beside(beside)
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Beside(shot_width) => shot_width + CARD_SPACING + SIDE_WIDTH,
            Self::Stacked(shot_width) => shot_width,
        }
    }

    fn shot_size(self) -> (f32, f32) {
        let (Self::Beside(width) | Self::Stacked(width)) = self;

        (width, width * 9.0 / 16.0)
    }

    fn top_space(self, height: f32) -> f32 {
        match self {
            Self::Beside(_) => {
                let (_, shot_height) = self.shot_size();
                let content = (shot_height + MEDIA_BELOW).max(SIDE_HEIGHT);
                ((height - content) / 2.0).max(0.0)
            }
            Self::Stacked(_) => STACKED_TOP,
        }
    }
}

fn bone<'a>(width: impl Into<Length>, height: f32) -> Element<'a, Message> {
    container(space().width(Fill).height(Fill))
        .width(width)
        .height(height)
        .style(style::skeleton)
        .into()
}

fn skeleton_text<'a>(width: f32) -> Column<'a, Message> {
    column![
        bone(width, SKELETON_LINE),
        bone(width, SKELETON_LINE),
        bone(width, SKELETON_LINE),
        bone(width * 0.6, SKELETON_LINE),
    ]
    .spacing(10)
}

// The header image, the name and the figures, as `Discover::summary` lays them out
fn skeleton_summary<'a>(width: f32) -> Column<'a, Message> {
    column![
        bone(width, width * 215.0 / 460.0),
        column![
            bone(width * 0.8, SKELETON_TITLE),
            row![
                bone(THUMBNAIL_WIDTH * 0.6, SKELETON_FIGURE),
                bone(THUMBNAIL_WIDTH * 0.7, SKELETON_FIGURE)
            ]
            .spacing(INFO_SPACING),
        ]
        .spacing(TITLE_SPACING),
    ]
    .spacing(HEADER_SPACING)
}

/// What the game looks like before it arrives, in the same places as the real page.
fn skeleton<'a>(layout: Layout, height: f32) -> Element<'a, Message> {
    let (shot_width, shot_height) = layout.shot_size();
    let content: Element<'a, Message> = match layout {
        Layout::Beside(_) => row![
            bone(shot_width, shot_height),
            skeleton_summary(SIDE_WIDTH)
                .push(skeleton_text(SIDE_WIDTH))
                .spacing(GROUP_SPACING)
                .width(SIDE_WIDTH),
        ]
        .spacing(CARD_SPACING)
        .into(),
        Layout::Stacked(_) => {
            let header_width = ((shot_width - CARD_SPACING) / 2.0).min(SIDE_WIDTH);
            column![
                row![
                    skeleton_summary(header_width),
                    skeleton_text(shot_width - header_width - CARD_SPACING),
                ]
                .spacing(CARD_SPACING),
                bone(shot_width, shot_height),
            ]
            .spacing(CARD_SPACING)
            .width(shot_width)
            .into()
        }
    };

    container(content)
        .center_x(Fill)
        .height(Fill)
        .padding(padding::right(SCROLLBAR_GAP).top(layout.top_space(height)))
        .into()
}

fn bar_edges(width: f32, content_width: f32) -> (f32, f32) {
    let start = GAME_PADDING + (width - 2.0 * GAME_PADDING - SCROLLBAR_GAP - content_width) / 2.0;
    let left = start.max(GAME_PADDING);

    (left, (width - left - content_width).max(GAME_PADDING))
}

/// A game moves on when it is saved, with a list or without; a change to a game that has
/// it already, or one that takes it off, stays on the game.
fn moves_on(lists_before: Option<&BTreeSet<ListId>>, change: SaveChange) -> bool {
    lists_before.is_none() && change.saves()
}

/// The games saved here after `change`, made as `Gamepalate::save` makes it.
fn change_saved_lists(saved: &mut HashMap<AppId, BTreeSet<ListId>>, id: AppId, change: SaveChange) {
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

fn after(duration: Duration, message: Message) -> Task<Message> {
    Task::perform(tokio::time::sleep(duration), move |_| message)
}

fn stopped_by_popup(message: &Message) -> bool {
    matches!(
        message,
        Message::Later
            | Message::Previous
            | Message::Vote(_)
            | Message::Played
            | Message::Save
            | Message::Open(_)
            | Message::ToggleFilters
    )
}

/// A vote or a skip moves on: the trailer stops even when the game stays.
fn stops_the_trailer(message: &Message) -> bool {
    matches!(
        message,
        Message::Later | Message::Vote(_) | Message::Played | Message::Save | Message::Side(_)
    )
}

fn acts_on_the_game(message: &Message) -> bool {
    matches!(
        message,
        Message::Later
            | Message::Previous
            | Message::Vote(_)
            | Message::Played
            | Message::Save
            | Message::Open(_)
            | Message::Showcase(
                showcase::Message::NextScreenshot
                    | showcase::Message::PreviousScreenshot
                    | showcase::Message::ToggleAbout
                    | showcase::Message::ToggleTags
                    | showcase::Message::ToggleReviews
                    | showcase::Message::PlayOrPause
                    | showcase::Message::SwitchMute
            )
    )
}

fn escape_message(event: Event, _: event::Status, _: iced::window::Id) -> Option<Message> {
    matches!(
        event,
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        })
    )
    .then_some(Message::CloseFilters)
}

fn key_message(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };

    if modifiers.command() {
        return match key.as_ref() {
            Key::Character("f" | "F") => Some(Message::ToggleFilters),
            Key::Character("z" | "Z") => Some(Message::Undo),
            _ => None,
        };
    }

    match key {
        Key::Named(Named::Space) => Some(Message::Later),
        Key::Named(Named::Backspace) => Some(Message::Previous),
        Key::Named(Named::ArrowUp) => Some(Message::Showcase(showcase::Message::ScrollUp)),
        Key::Named(Named::ArrowDown) => Some(Message::Showcase(showcase::Message::ScrollDown)),
        Key::Named(Named::ArrowRight) => Some(Message::Showcase(showcase::Message::NextScreenshot)),
        Key::Named(Named::ArrowLeft) => {
            Some(Message::Showcase(showcase::Message::PreviousScreenshot))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("p") => {
            Some(Message::Showcase(showcase::Message::PlayOrPause))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("m") => {
            Some(Message::Showcase(showcase::Message::SwitchMute))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("d") => {
            Some(Message::Showcase(showcase::Message::ToggleAbout))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("t") => {
            Some(Message::Showcase(showcase::Message::ToggleTags))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("r") => {
            Some(Message::Showcase(showcase::Message::ToggleReviews))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("k") => {
            Some(Message::Showcase(showcase::Message::ScrollUp))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("j") => {
            Some(Message::Showcase(showcase::Message::ScrollDown))
        }
        Key::Character(key) if game::save_key(key.as_str()) => Some(Message::Save),
        Key::Character(key) => game::pick_key(key.as_str())
            .map(|pick| match pick {
                Pick::Played => Message::Played,
                pick => Message::Vote(pick),
            })
            .or_else(|| game::link_key(key.as_str()).map(Message::Open)),
        Key::Named(_) | Key::Unidentified => None,
    }
}

/// Why an upcoming game came up: the series first, then the developer.
fn liked_creators(developer: Option<&str>, franchise: Option<&str>) -> Vec<String> {
    franchise
        .map(|name| format!("Series you like: {name}"))
        .into_iter()
        .chain(developer.map(|name| format!("Developer you like: {name}")))
        .collect()
}

/// Why Upcoming is empty. Without any upcoming game in the catalog no filter can help, so the
/// line says when they come instead of offering Reset filters.
fn upcoming_empty(has_games: bool) -> &'static str {
    if has_games {
        "No upcoming games match your filters"
    } else {
        "Upcoming games appear after the next catalog update"
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::{Location, Modifiers, key};

    use super::*;

    #[test]
    fn p_plays_or_pauses_the_trailer_and_m_mutes_it() {
        assert!(matches!(
            key_message(pressed(Key::Character("p".into()))),
            Some(Message::Showcase(showcase::Message::PlayOrPause))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("M".into()))),
            Some(Message::Showcase(showcase::Message::SwitchMute))
        ));
    }

    #[test]
    fn votes_with_one_and_two_and_marks_played_with_three() {
        assert!(matches!(
            key_message(pressed(Key::Character("1".into()))),
            Some(Message::Vote(Pick::Vote(VoteKind::WouldTry)))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("2".into()))),
            Some(Message::Vote(Pick::Vote(VoteKind::NotForMe)))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("3".into()))),
            Some(Message::Played)
        ));
        assert!(key_message(pressed(Key::Character("4".into()))).is_none());
    }

    #[test]
    fn opens_the_links_with_q_w_and_e_and_not_with_the_numbers() {
        assert!(matches!(
            key_message(pressed(Key::Character("q".into()))),
            Some(Message::Open(Link::Steam))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("W".into()))),
            Some(Message::Open(Link::Eneba))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("e".into()))),
            Some(Message::Open(Link::Hltb))
        ));
        for key in ["5", "6", "7"] {
            assert!(key_message(pressed(Key::Character(key.into()))).is_none());
        }
    }

    #[test]
    fn scrolls_the_description_with_the_arrows_and_j_k() {
        for (key, up) in [
            (Key::Named(Named::ArrowUp), true),
            (Key::Character("k".into()), true),
            (Key::Named(Named::ArrowDown), false),
            (Key::Character("j".into()), false),
        ] {
            let message = key_message(pressed(key));
            if up {
                assert!(matches!(
                    message,
                    Some(Message::Showcase(showcase::Message::ScrollUp))
                ));
            } else {
                assert!(matches!(
                    message,
                    Some(Message::Showcase(showcase::Message::ScrollDown))
                ));
            }
        }
    }

    #[test]
    fn opens_the_description_with_d() {
        for key in ["d", "D"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Showcase(showcase::Message::ToggleAbout))
            ));
        }
    }

    #[test]
    fn scrolls_the_screenshots_with_the_arrows() {
        assert!(matches!(
            key_message(pressed(Key::Named(Named::ArrowRight))),
            Some(Message::Showcase(showcase::Message::NextScreenshot))
        ));
        assert!(matches!(
            key_message(pressed(Key::Named(Named::ArrowLeft))),
            Some(Message::Showcase(showcase::Message::PreviousScreenshot))
        ));
    }

    #[test]
    fn space_passes_the_game_for_later_and_backspace_goes_back() {
        assert!(matches!(
            key_message(pressed(Key::Named(Named::Space))),
            Some(Message::Later)
        ));
        assert!(matches!(
            key_message(pressed(Key::Named(Named::Backspace))),
            Some(Message::Previous)
        ));
    }

    #[test]
    fn fits_the_screenshot_between_its_limits() {
        assert_eq!(
            Layout::new(Size::new(1160.0, 600.0), 1280.0).shot_size(),
            (756.0, 425.25)
        );
        assert_eq!(
            Layout::new(Size::new(2000.0, 627.5), 1280.0),
            Layout::Beside(1000.0)
        );
        assert_eq!(
            Layout::new(Size::new(3000.0, 1400.0), 1280.0),
            Layout::Beside(1280.0)
        );
        assert_eq!(
            Layout::new(Size::new(600.0, 600.0), 1280.0),
            Layout::Beside(MIN_SHOT_WIDTH)
        );
    }

    #[test]
    fn stacks_the_game_when_the_screenshot_gets_wider() {
        assert_eq!(
            Layout::new(Size::new(1248.0, 632.0), 1280.0),
            Layout::Beside(844.0)
        );
        assert_eq!(
            Layout::new(Size::new(1888.0, 864.0), 1280.0),
            Layout::Beside(1280.0)
        );
        assert_eq!(
            Layout::new(Size::new(2528.0, 1272.0), 1280.0),
            Layout::Beside(1280.0)
        );
        assert_eq!(
            Layout::new(Size::new(1248.0, 1272.0), 1280.0),
            Layout::Stacked(1236.0)
        );
        assert_eq!(
            Layout::new(Size::new(928.0, 890.0), 1280.0),
            Layout::Stacked(800.0)
        );
    }

    #[test]
    fn a_bigger_screenshot_keeps_the_game_beside_it() {
        assert_eq!(
            Layout::new(Size::new(2528.0, 1272.0), 1920.0),
            Layout::Beside(1920.0)
        );
    }

    #[test]
    fn the_bars_line_up_with_the_game() {
        assert_eq!(bar_edges(2560.0, 2312.0), (118.0, 130.0));
        assert_eq!(bar_edges(1280.0, 1236.0), (16.0, 28.0));
        assert_eq!(bar_edges(960.0, 916.0), (16.0, 28.0));
    }

    #[test]
    fn centers_the_game_beside_only_when_it_fits_and_starts_it_on_top_when_stacked() {
        assert_eq!(Layout::Beside(844.0).top_space(632.0), 36.0);
        assert_eq!(Layout::Beside(480.0).top_space(500.0), 0.0);
        assert_eq!(Layout::Stacked(1236.0).top_space(1272.0), 24.0);
        assert_eq!(Layout::Stacked(800.0).top_space(800.0), 24.0);
    }

    #[test]
    fn opens_the_filters_with_ctrl_f_and_closes_them_with_esc() {
        assert!(matches!(
            key_message(with_ctrl(Key::Character("f".into()))),
            Some(Message::ToggleFilters)
        ));
        assert!(key_message(with_ctrl(Key::Character("1".into()))).is_none());
        assert!(key_message(pressed(Key::Named(Named::Escape))).is_none());
    }

    #[test]
    fn esc_closes_even_from_inside_a_field() {
        let escape = Event::Keyboard(pressed(Key::Named(Named::Escape)));
        let other = Event::Keyboard(pressed(Key::Named(Named::Space)));

        assert!(matches!(
            escape_message(escape, event::Status::Captured, iced::window::Id::unique()),
            Some(Message::CloseFilters)
        ));
        assert!(
            escape_message(other, event::Status::Ignored, iced::window::Id::unique()).is_none()
        );
    }

    #[test]
    fn the_open_filters_stop_the_keys_of_the_game() {
        assert!(acts_on_the_game(&Message::Vote(Pick::Vote(
            VoteKind::WouldTry
        ))));
        assert!(acts_on_the_game(&Message::Later));
        assert!(acts_on_the_game(&Message::Showcase(
            showcase::Message::NextScreenshot
        )));
        assert!(!acts_on_the_game(&Message::CloseFilters));
        assert!(!acts_on_the_game(&Message::ToggleFilters));
    }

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
    fn opens_the_tags_with_t() {
        for key in ["t", "T"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Showcase(showcase::Message::ToggleTags))
            ));
        }
    }

    #[test]
    fn the_open_filters_stop_the_tags() {
        assert!(acts_on_the_game(&Message::Showcase(
            showcase::Message::ToggleTags
        )));
    }

    #[test]
    fn opens_the_reviews_with_r_unless_the_filters_are_open() {
        for key in ["r", "R"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Showcase(showcase::Message::ToggleReviews))
            ));
        }
        assert!(acts_on_the_game(&Message::Showcase(
            showcase::Message::ToggleReviews
        )));
        assert!(!stopped_by_popup(&Message::Showcase(
            showcase::Message::ToggleReviews
        )));
    }

    #[test]
    fn an_open_popup_stops_the_votes_and_the_next_game() {
        assert!(stopped_by_popup(&Message::Vote(Pick::Vote(
            VoteKind::WouldTry
        ))));
        assert!(stopped_by_popup(&Message::Later));
        assert!(stopped_by_popup(&Message::Previous));
        assert!(stopped_by_popup(&Message::Open(Link::Steam)));
        assert!(!stopped_by_popup(&Message::Showcase(
            showcase::Message::ToggleTags
        )));
    }

    #[test]
    fn a_vote_or_a_skip_stops_the_trailer() {
        assert!(stops_the_trailer(&Message::Later));
        assert!(stops_the_trailer(&Message::Vote(Pick::Played)));
        assert!(stops_the_trailer(&Message::Played));
        assert!(stops_the_trailer(&Message::Save));
        assert!(!stops_the_trailer(&Message::Previous));
        assert!(!stops_the_trailer(&Message::Showcase(
            showcase::Message::ToggleAbout
        )));
    }

    #[test]
    fn the_skeleton_follows_both_layouts() {
        for layout in [Layout::Beside(700.0), Layout::Stacked(900.0)] {
            let _: Element<'_, Message> = skeleton(layout, 600.0);
        }
    }

    #[test]
    fn s_opens_the_save_menu_in_either_case_and_ctrl_s_does_nothing() {
        for key in ["s", "S"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Save)
            ));
        }
        assert!(key_message(with_ctrl(Key::Character("s".into()))).is_none());
    }

    #[test]
    fn an_open_popup_or_panel_stops_the_save() {
        assert!(stopped_by_popup(&Message::Save));
        assert!(acts_on_the_game(&Message::Save));
    }

    #[test]
    fn space_is_a_later() {
        let space = key_message(pressed(Key::Named(Named::Space)));

        assert!(matches!(space, Some(Message::Later)));
    }

    #[test]
    fn upcoming_votes_with_one_and_two_only() {
        let key = |key: Key| key_message(pressed(key)).expect("a key of Discover");
        let would_try = key(Key::Character("1".into()));
        let not_for_me = key(Key::Character("2".into()));
        let played = key(Key::Character("3".into()));
        let later = key(Key::Named(Named::Space));
        let save = key(Key::Character("s".into()));

        assert!(acts_on(Side::Upcoming, &would_try));
        assert!(acts_on(Side::Upcoming, &not_for_me));
        assert!(!acts_on(Side::Upcoming, &played));
        assert!(!acts_on(Side::Upcoming, &later));
        assert!(!acts_on(Side::Upcoming, &save));
        for message in [played, later, save] {
            assert!(acts_on(Side::Released, &message));
        }
    }

    #[test]
    fn an_upcoming_game_says_which_creators_you_like_series_first() {
        assert_eq!(
            liked_creators(Some("Studio"), Some("Saga")),
            ["Series you like: Saga", "Developer you like: Studio"]
        );
        assert_eq!(
            liked_creators(Some("Studio"), None),
            ["Developer you like: Studio"]
        );
        assert!(liked_creators(None, None).is_empty());
    }

    #[test]
    fn an_upcoming_list_without_games_waits_for_the_update_not_for_the_filters() {
        assert_eq!(
            upcoming_empty(false),
            "Upcoming games appear after the next catalog update"
        );
        assert_eq!(upcoming_empty(true), "No upcoming games match your filters");
    }

    #[test]
    fn upcoming_and_back_finds_released_on_the_game_it_left() {
        let mut queue = Queue::new(released(1..=3), Continuation::default());
        queue.advance();
        let released = State::Ready(queue);
        let mut side = Side::Released;
        let mut upcoming = None;

        assert!(choose_side(&mut side, &mut upcoming, Side::Upcoming));
        assert!(shown(side, &released, &upcoming).is_none());
        upcoming = Some(State::Ready(Queue::new(
            vec![coming(7)],
            HashSet::from([AppId(7)]),
        )));
        assert_eq!(
            shown(side, &released, &upcoming).map(Shown::id),
            Some(AppId(7))
        );

        assert!(!choose_side(&mut side, &mut upcoming, Side::Released));
        assert_eq!(
            shown(side, &released, &upcoming).map(Shown::id),
            Some(AppId(2))
        );
        assert!(!choose_side(&mut side, &mut upcoming, Side::Upcoming));
        assert_eq!(
            shown(side, &released, &upcoming).map(Shown::id),
            Some(AppId(7))
        );
    }

    #[test]
    fn an_upcoming_game_has_no_bet_and_no_reviews() {
        let game = coming(7);

        assert!(!Shown::Upcoming(&game).bet());
        assert!(!Shown::Upcoming(&game).has_reviews());
        assert!(Shown::Released(&released(1..=1)[0]).has_reviews());
    }

    fn released(ids: std::ops::RangeInclusive<u32>) -> Vec<RecommendedGame> {
        ids.map(|id| RecommendedGame {
            position: id as usize,
            id: AppId(id),
            name: format!("Game {id}"),
            price: gamepalate_app::Price {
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
            reviews: gamepalate_app::Reviews {
                total: 100,
                positive: 90,
            },
            in_wishlist: false,
            relevance: 1.0,
            bet: true,
        })
        .collect()
    }

    fn coming(id: u32) -> RecommendedUpcoming {
        RecommendedUpcoming {
            position: 1,
            id: AppId(id),
            name: format!("Game {id}"),
            price: None,
            release_date: None,
            release_precision: gamepalate_app::ReleasePrecision::None,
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

    #[test]
    fn ignores_the_other_keys() {
        assert!(key_message(pressed(Key::Character("8".into()))).is_none());
        assert!(key_message(pressed(Key::Named(Named::Enter))).is_none());
    }

    fn pressed(key: Key) -> keyboard::Event {
        pressed_with(key, Modifiers::empty())
    }

    fn with_ctrl(key: Key) -> keyboard::Event {
        pressed_with(key, Modifiers::CTRL)
    }

    fn pressed_with(key: Key, modifiers: Modifiers) -> keyboard::Event {
        keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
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
        let (id, co_op, on_sale) = (AppId(10), ListId(2), ListId(5));
        let mut saved = HashMap::new();

        change_saved_lists(&mut saved, id, SaveChange::AddTo(co_op));
        change_saved_lists(&mut saved, id, SaveChange::AddTo(on_sale));
        assert_eq!(saved[&id], BTreeSet::from([co_op, on_sale]));
        change_saved_lists(&mut saved, id, SaveChange::RemoveFrom(co_op));
        change_saved_lists(&mut saved, id, SaveChange::RemoveFrom(on_sale));
        assert_eq!(saved[&id], BTreeSet::new());
        change_saved_lists(&mut saved, id, SaveChange::Unsave);
        assert!(!saved.contains_key(&id));
        change_saved_lists(&mut saved, id, SaveChange::Save);
        assert_eq!(saved[&id], BTreeSet::new());
    }
}
