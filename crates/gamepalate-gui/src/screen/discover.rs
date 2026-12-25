mod ending;
pub(crate) mod filters;

use std::{sync::Arc, time::Duration};

use gamepalate_app::{
    AppId, Gamepalate, LooseningKind, SaveChange, SearchOptions, TrailerPlace, UpcomingOptions,
    VoteKind,
    discover::{
        Action as GameAction, ActionError, Answer, Creator, DiscoverModel, DiscoverNote, Effects,
        Empty, Event as DiscoverEvent, Input, ListOptions, ListState, Shown, Side, acts_on,
        liked_creators,
    },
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

use self::filters::{Action, Panel, Sort, Source, UpcomingOrder};
use super::{
    Toasts,
    game::{self, Link, Pick, VOTE_HEIGHT},
    note_menu::{self, Current, NoteMenu},
    save_menu::{self, NO_LISTS, SaveMenu},
    sentence,
    showcase::{self, Showcase},
};
use crate::{font, format, style};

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
// Between the keys under the reasons, and between their lines when they wrap.
const MORE_SPACING: f32 = 18.0;
const MORE_LINE_SPACING: f32 = 8.0;
const HINT_WIDTH: f32 = 200.0;
const MEDIA_BELOW: f32 = 80.0;
const SIDE_HEIGHT: f32 = 488.0;
const STACKED_BELOW: f32 = 440.0;
const STACKED_TOP: f32 = 24.0;
const SKELETON_LINE: f32 = 12.0;
const SKELETON_TITLE: f32 = 26.0;
const SKELETON_FIGURE: f32 = 34.0;

pub struct Discover {
    gamepalate: Arc<Gamepalate>,
    pub(crate) model: DiscoverModel,
    sources: Vec<Source>,
    panel: Panel,
    upcoming_panel: Panel,
    pub(crate) panel_open: bool,
    pub(crate) toasts: Toasts,
    pub(crate) save_menu: SaveMenu,
    pub(crate) note_menu: NoteMenu,
    flash: Option<Flash>,
    timers_started: u64,
    pub(crate) showcase: Showcase,
}

struct Flash {
    id: u64,
    pick: Pick,
}

#[derive(Clone, Debug)]
pub enum Message {
    Answered(Answer),
    Side(Side),
    Source(Source),
    Sort(Sort),
    UpcomingOrder(UpcomingOrder),
    Filters(filters::Message),
    ToggleFilters,
    CloseFilters,
    ResetFilters,
    UndoFilters,
    KeepGoing,
    Loosen(LooseningKind),
    Previous,
    Later,
    Vote(Pick),
    Played,
    Save,
    SaveMenu(save_menu::Message),
    Note,
    NoteMenu(note_menu::Message),
    Undo,
    Open(Link),
    HideToast(u64),
    EndFlash(u64),
    Showcase(showcase::Message),
    OpenSimilar(AppId),
    /// The games like this one: the app opens them over the page.
    MoreLike,
}

impl Discover {
    pub fn new(gamepalate: &Arc<Gamepalate>) -> (Discover, Task<Message>) {
        Discover::opened(gamepalate, None)
    }

    pub fn from_family(gamepalate: &Arc<Gamepalate>, family: String) -> (Discover, Task<Message>) {
        Discover::opened(gamepalate, Some(family))
    }

    fn opened(gamepalate: &Arc<Gamepalate>, family: Option<String>) -> (Discover, Task<Message>) {
        let start = gamepalate.discover_start(family);
        let panel = |options: &SearchOptions| {
            Panel::new(
                gamepalate.tag_names(),
                &gamepalate.config_filters(),
                format::currency_symbol(gamepalate.currency()),
                gamepalate.has_playtimes(),
                options,
            )
        };
        let released_panel = panel(&start.options);
        let upcoming_panel = panel(&filters::upcoming_search(&start.upcoming)).for_upcoming();
        let sources = filters::sources(start.families.clone());
        let (model, effects) = DiscoverModel::open(start);
        let mut discover = Discover {
            gamepalate: Arc::clone(gamepalate),
            model,
            sources,
            panel: released_panel,
            upcoming_panel,
            panel_open: false,
            toasts: Toasts::default(),
            save_menu: SaveMenu::new(gamepalate),
            note_menu: NoteMenu::default(),
            flash: None,
            timers_started: 0,
            showcase: Showcase::new(gamepalate, showcase::Thumbnails::LARGE),
        };
        let task = discover.run(effects);

        (discover, task)
    }

    /// A new facade takes the place of the one at the revision `old`.
    pub fn use_gamepalate(
        &mut self,
        old: Option<u64>,
        gamepalate: &Arc<Gamepalate>,
    ) -> Task<Message> {
        let new_playtimes = !self.gamepalate.same_playtimes(gamepalate);
        self.panel.use_playtimes(gamepalate.has_playtimes());
        self.upcoming_panel
            .use_playtimes(gamepalate.has_playtimes());
        self.gamepalate = Arc::clone(gamepalate);
        self.showcase.use_gamepalate(gamepalate);
        self.save_menu = SaveMenu::new(gamepalate);
        let effects = self.model.update(Input::Replaced {
            old,
            revision: gamepalate.revision(),
            has_upcoming_games: gamepalate.has_upcoming_games(),
            new_playtimes,
        });
        self.run(effects)
    }

    /// Another page takes the place of Discover.
    pub fn leave(&mut self) {
        let revision = self.gamepalate.revision();
        self.model.update(Input::Left { revision });
    }

    /// Back on Discover: after a change on another page the games start again.
    pub fn come_back(&mut self) -> Task<Message> {
        let now = self.gamepalate.discover_start(None);
        let task = self.input(Input::Returned(Box::new(now)));
        self.sources = filters::sources(self.model.families().to_vec());
        task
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
        self.note_menu.keep_for(self.current().map(Shown::id));
        let has_reviews = self.current().is_some_and(Shown::has_reviews);
        self.showcase
            .follow(self.current().map(Shown::id), has_reviews);

        Task::batch([task, self.load()])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Answered(answer) => return self.input(Input::Answer(answer)),
            Message::Side(side) => return self.input(Input::Side(side)),
            Message::Previous => return self.input(Input::Previous),
            Message::Later => return self.input(Input::Later),
            Message::Vote(pick) => {
                if let Some(kind) = pick.ballot() {
                    return self.input(Input::Vote(kind));
                }
            }
            Message::Played => return self.input(Input::Played),
            Message::Undo => return self.input(Input::UndoPlayed),
            Message::ResetFilters => return self.input(Input::Reset),
            Message::UndoFilters => return self.input(Input::Undo),
            Message::KeepGoing => return self.input(Input::KeepGoing),
            Message::Loosen(kind) => return self.input(Input::Loosen(kind)),
            Message::Save => {
                if let Some(id) = self.current().map(Shown::id)
                    && acts_on(self.model.side(), GameAction::Save)
                {
                    self.note_menu.close();
                    self.save_menu.open(&self.gamepalate, id);
                }
            }
            Message::SaveMenu(message) => return self.change_save_menu(message),
            Message::Note => {
                if let Some(id) = self.current().map(Shown::id) {
                    self.save_menu.close();
                    let note = self.model.note().map(shown_note);
                    return self.note_menu.open(id, note).map(Message::NoteMenu);
                }
            }
            Message::NoteMenu(message) => {
                return match self.note_menu.update(message) {
                    Some(text) => self.input(Input::Note(text)),
                    None => Task::none(),
                };
            }
            Message::Open(link) => {
                if let Some(game) = self.current() {
                    game::open(link, game.name(), game.store_url());
                }
            }
            Message::OpenSimilar(_) | Message::MoreLike => {}
            Message::Source(source) => {
                let options = match self.model.side() {
                    Side::Released => ListOptions::Released(filters::with_source(
                        self.model.released().options(),
                        source,
                    )),
                    Side::Upcoming => {
                        let options = self.model.upcoming().options();
                        let search = filters::upcoming_search(options);
                        ListOptions::Upcoming(filters::with_search(
                            options,
                            filters::with_source(&search, source),
                        ))
                    }
                };
                return self.input(Input::Change(options));
            }
            Message::UpcomingOrder(UpcomingOrder(sort)) => {
                let options = UpcomingOptions {
                    sort,
                    ..self.model.upcoming().options().clone()
                };
                return self.input(Input::Change(ListOptions::Upcoming(options)));
            }
            Message::Sort(Sort(sort)) => {
                let options = SearchOptions {
                    sort,
                    ..self.model.released().options().clone()
                };
                return self.input(Input::Change(ListOptions::Released(options)));
            }
            Message::Filters(message) => return self.change_filters(message),
            Message::ToggleFilters if self.panel_open => self.panel_open = false,
            Message::ToggleFilters => {
                self.panel_open = true;
                let options = match self.model.side() {
                    Side::Released => {
                        ListOptions::Released(self.model.released().options().clone())
                    }
                    Side::Upcoming => {
                        ListOptions::Upcoming(self.model.upcoming().options().clone())
                    }
                };
                show_options(&mut self.panel, &mut self.upcoming_panel, &options);
            }
            Message::CloseFilters => self.panel_open = false,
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

    /// Gives `input` to the model, runs what it asks and shows what it says.
    fn input(&mut self, input: Input) -> Task<Message> {
        let effects = self.model.update(input);
        self.run(effects)
    }

    fn run(&mut self, effects: Effects) -> Task<Message> {
        let mut tasks: Vec<_> = effects
            .requests
            .into_iter()
            .map(|request| {
                let gamepalate = Arc::clone(&self.gamepalate);
                #[cfg(test)]
                super::later({
                    let (gamepalate, request) = (Arc::clone(&gamepalate), request.clone());
                    move || {
                        let answer = gamepalate.discover_answer(request);
                        crate::app::Message::Discover(Message::Answered(answer))
                    }
                });
                Task::perform(
                    async move { gamepalate.discover_answer(request) },
                    Message::Answered,
                )
            })
            .collect();
        // In order: a list just made is in the menu before the toast names it.
        for event in effects.events {
            tasks.push(self.react(event));
        }

        Task::batch(tasks)
    }

    fn react(&mut self, event: DiscoverEvent) -> Task<Message> {
        match event {
            DiscoverEvent::RolledBack(error) | DiscoverEvent::PageFailed(error) => {
                self.show_toast(error.to_string())
            }
            DiscoverEvent::ShowOptions(options) => {
                show_options(&mut self.panel, &mut self.upcoming_panel, &options);
                Task::none()
            }
            DiscoverEvent::OptionsNotSaved(error) => self.show_toast(error.to_string()),
            DiscoverEvent::ClosePanel => {
                self.panel_open = false;
                Task::none()
            }
            DiscoverEvent::Voted { name, kind } => {
                let pick = Pick::Vote(kind);
                Task::batch([
                    self.show_toast(format::voted(&name, pick)),
                    self.flash(pick),
                ])
            }
            DiscoverEvent::MarkedPlayed => self.flash(Pick::Played),
            DiscoverEvent::PlayedSaved { name, can_undo } => {
                let text = format::elsewhere_text(&name, true);
                self.toasts.show(text, can_undo, Message::HideToast)
            }
            DiscoverEvent::PlayedUndone => self.show_toast("Undone".to_string()),
            DiscoverEvent::SaveChanged {
                name,
                change,
                newly_saved,
            } => {
                let text = match change {
                    SaveChange::Save | SaveChange::Unsave => {
                        format::save_toast(&name, change.saves())
                    }
                    SaveChange::AddTo(list) => format::list_toast(self.save_menu.name(list), true),
                    SaveChange::RemoveFrom(list) => {
                        format::list_toast(self.save_menu.name(list), false)
                    }
                };
                let toast = self.show_toast(text);
                if !newly_saved {
                    return toast;
                }
                self.save_menu.close();
                Task::batch([toast, self.flash(Pick::Vote(VoteKind::WouldTry))])
            }
            DiscoverEvent::ListCreated => {
                self.save_menu.created(&self.gamepalate);
                Task::none()
            }
            DiscoverEvent::ListRefused(error) => {
                self.save_menu.refused(sentence(&error.to_string()));
                Task::none()
            }
            DiscoverEvent::ActionFailed(error) => self.show_toast(match error {
                ActionError::Vote(error) => error.to_string(),
                ActionError::Played(error) => sentence(&error.to_string()),
                ActionError::Save(error) => error.to_string(),
                ActionError::Note(error) => error.to_string(),
            }),
        }
    }

    fn change_save_menu(&mut self, message: save_menu::Message) -> Task<Message> {
        let Some(id) = self
            .save_menu
            .game()
            .filter(|_| acts_on(self.model.side(), GameAction::Save))
        else {
            return Task::none();
        };
        let lists = self.model.saved_lists(id);
        let (action, task) =
            self.save_menu
                .update(message, lists.is_some(), lists.unwrap_or(&NO_LISTS));
        let task = task.map(Message::SaveMenu);
        let input = match action {
            Some(save_menu::Action::Save(change)) => Input::Save { id, change },
            Some(save_menu::Action::Create(name)) => Input::CreateList { id, name },
            None => return task,
        };

        Task::batch([task, self.input(input)])
    }

    pub fn subscription(&self, keys: bool) -> Subscription<Message> {
        let trailer = self.showcase.subscription().map(Message::Showcase);
        if !keys {
            return trailer;
        }
        if self.save_menu.is_open() {
            return Subscription::batch([save_menu::keys().map(Message::SaveMenu), trailer]);
        }
        if self.note_menu.is_open() {
            return Subscription::batch([note_menu::keys().map(Message::NoteMenu), trailer]);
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
        let upcoming = self.model.side() == Side::Upcoming;
        let released_options = self.model.released().options();
        let upcoming_options = self.model.upcoming().options();
        let search = if upcoming {
            filters::upcoming_search(upcoming_options)
        } else {
            released_options.clone()
        };
        let updating = if upcoming {
            self.model.upcoming().is_updating()
        } else {
            self.model.released().is_updating()
        };
        let summary = if updating {
            Some("Updating…".to_string())
        } else {
            format::filters(
                &search,
                self.gamepalate.currency(),
                self.gamepalate.has_playtimes(),
            )
        };
        let arrow = if self.panel_open { '▴' } else { '▾' };
        let sort: Element<'_, Message> = if upcoming {
            pick_list(
                filters::UPCOMING_ORDERS,
                Some(UpcomingOrder(upcoming_options.sort)),
                Message::UpcomingOrder,
            )
            .text_size(font::NOTE_SIZE)
            .padding([4, 8])
            .style(style::dropdown)
            .menu_style(style::menu)
            .into()
        } else {
            let (sorts, sort) = filters::sorts(released_options);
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
                text(format::votes_this_session(self.model.votes_this_session()))
                    .size(font::NOTE_SIZE)
                    .style(style::muted)
                    .wrapping(text::Wrapping::None),
                container(
                    text(format::votes_last_day(self.model.votes_last_day())).size(font::NOTE_SIZE),
                )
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
            &self.upcoming_panel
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
        let shown = if upcoming {
            self.model.upcoming().queue().is_some()
        } else {
            self.model.released().queue().is_some()
        };
        let veil = (updating && shown).then(|| {
            container(text("Updating…").style(style::muted))
                .center(Fill)
                .style(style::veil)
        });
        let main = stack![game].push(veil).push(toast);
        // The page at the end has no game to vote on.
        let votes = self.model.running_low().is_none().then(|| {
            container(
                container(self.vote_row(size.width - left - right, layout)).height(VOTE_HEIGHT),
            )
            .padding(
                padding::top(VOTES_PADDING)
                    .bottom(VOTES_PADDING)
                    .left(left)
                    .right(right),
            )
            .width(Fill)
        });

        let below = stack![
            column![main]
                .push(votes.is_some().then(style::separator))
                .push(votes)
        ]
        .push(popup);

        column![filters, style::separator(), below].into()
    }

    fn vote_row(&self, width: f32, layout: Layout) -> Element<'_, Message> {
        let compact = width < COMPACT_WIDTH;
        let available = match layout {
            Layout::Beside(shot_width) => shot_width,
            Layout::Stacked(_) => width - game::LINKS_WIDTH,
        };
        let save_space = game::SAVE_SPACE + game::NOTE_SPACE;
        let vote_width = game::vote_width(
            available,
            save_space + if compact { 0.0 } else { HINT_WIDTH },
        );
        let game = self.current();
        let released = self.model.side() == Side::Released;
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
                let lists = game.and_then(|game| self.model.saved_lists(game.id()));
                self.save_menu.save(
                    lists.is_some(),
                    lists.unwrap_or(&NO_LISTS),
                    game.is_some().then_some(Message::Save),
                    Message::SaveMenu,
                )
            }),
            Some(self.note_button(game.map(Shown::id))),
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

    /// The note button of the game shown: always there, with the note the Model keeps for it.
    fn note_button(&self, game: Option<AppId>) -> Element<'_, Message> {
        let current = Current {
            text: self.model.note().map(shown_note),
            waits: game.is_none_or(|id| self.model.saved_lists(id).is_none()),
        };

        self.note_menu.note(
            current,
            game.is_some().then_some(Message::Note),
            Message::NoteMenu,
        )
    }

    fn change_filters(&mut self, message: filters::Message) -> Task<Message> {
        let action = match self.model.side() {
            Side::Released => self.panel.update(self.model.released().options(), message),
            Side::Upcoming => {
                let search = filters::upcoming_search(self.model.upcoming().options());
                self.upcoming_panel.update(&search, message)
            }
        };
        match action {
            Action::Stay => Task::none(),
            Action::Close => {
                self.panel_open = false;
                Task::none()
            }
            Action::Search(search) => {
                self.panel_open = false;
                let options = match self.model.side() {
                    Side::Released => ListOptions::Released(search),
                    Side::Upcoming => ListOptions::Upcoming(filters::with_search(
                        self.model.upcoming().options(),
                        search,
                    )),
                };
                self.input(Input::Search(options))
            }
        }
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
        let Some((ahead, nearby, similar)) =
            self.model.ahead_ids(showcase::AHEAD, showcase::BEHIND)
        else {
            return Task::none();
        };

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
                    self.showcase
                        .has_reviews(game.id)
                        .then_some(Message::Showcase(showcase::Message::ToggleReviews)),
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
                game.bet().then_some(self.model.bet_every()),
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

    fn reasons<'a>(&'a self, waiting: bool, game: Shown<'a>, stacked: bool) -> Column<'a, Message> {
        let waiting = waiting.then(|| {
            text("Loading the next games…")
                .size(font::NOTE_SIZE)
                .style(style::muted)
        });

        column![]
            .push(self.similar(game))
            .push(self.why(game))
            .push(
                stacked
                    .then(|| self.showcase.description(game.id()))
                    .flatten()
                    .map(|description| description.map(Message::Showcase)),
            )
            .push(self.more(game.id()))
            .push(waiting)
            .spacing(GROUP_SPACING)
    }

    /// The keys that have nothing of their own to sit beside. An upcoming game has no games like
    /// it.
    fn more(&self, id: AppId) -> Option<Element<'_, Message>> {
        let released = self.model.side() == Side::Released;

        self.showcase.has_details(id).then(|| key_line(released))
    }

    /// The game to show the likes of, unless something open has the keys. An upcoming game has
    /// none.
    pub fn more_like(&self) -> Option<AppId> {
        let busy = self.showcase.is_open()
            || self.panel_open
            || self.save_menu.is_open()
            || self.note_menu.is_open();
        if busy || self.model.side() == Side::Upcoming {
            return None;
        }
        self.current().map(Shown::id)
    }

    fn current(&self) -> Option<Shown<'_>> {
        self.model.current()
    }

    fn game(&self, layout: Layout, height: f32, scale: f32) -> Element<'_, Message> {
        if let Some(low) = self.model.running_low() {
            return ending::view(&low);
        }
        let content = match self.model.side() {
            Side::Released => self.list(self.model.released().state(), layout, height, scale),
            Side::Upcoming => self.list(self.model.upcoming().state(), layout, height, scale),
        };

        container(content).center(Fill).into()
    }

    // `state` is the one of the side shown.
    fn list<G, C>(
        &self,
        state: &ListState<G, C>,
        layout: Layout,
        height: f32,
        scale: f32,
    ) -> Element<'_, Message> {
        match state {
            ListState::Loading => skeleton(layout, height),
            ListState::Failed(error) => column![
                text!("Error: {error}"),
                small_button("Reset filters", Message::ResetFilters),
            ]
            .spacing(12)
            .align_x(Center)
            .into(),
            ListState::Ready(queue) => match self.current() {
                None => self.empty(),
                Some(game) => self.card(queue.is_waiting(), game, layout, height, scale),
            },
        }
    }

    fn empty(&self) -> Element<'_, Message> {
        let empty = self.model.empty();
        let line = text(empty_line(empty)).style(style::muted);
        let undo = match empty {
            Empty::Released { can_undo, .. } | Empty::NoUpcomingMatch { can_undo } => can_undo,
            Empty::NoUpcomingGames => return line.into(),
        };
        let buttons = row![small_button("Reset filters", Message::ResetFilters)]
            .push(undo.then(|| small_button("Undo last change", Message::UndoFilters)))
            .spacing(8);

        column![line, buttons].spacing(12).align_x(Center).into()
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
            Shown::Released(game) => vec![format::few_reviews(gamepalate_app::few_reviews(
                &game.reviews,
                game.quality,
            )?)],
            Shown::Upcoming(game) => creator_lines(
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

/// Description, Features and, with `more_like`, More like this, on two lines where one is short.
pub(super) fn key_line<'a>(more_like: bool) -> Element<'a, Message> {
    let sheets = [
        ("D", "Description", showcase::Message::ToggleAbout),
        ("F", "Features", showcase::Message::ToggleFeatureSheet),
    ];

    row(sheets.map(|(key, label, message)| {
        game::key_button(
            key,
            label,
            font::NOTE_SIZE,
            Some(Message::Showcase(message)),
        )
    }))
    .push(more_like.then(|| game::more_like_button(Message::MoreLike)))
    .spacing(MORE_SPACING)
    .align_y(Center)
    .wrap()
    .vertical_spacing(MORE_LINE_SPACING)
    .into()
}

fn small_button(label: &str, message: Message) -> Element<'_, Message> {
    button(text(label).size(font::NOTE_SIZE))
        .style(style::primary)
        .padding([4, 12])
        .on_press(message)
        .into()
}

fn show_options(released: &mut Panel, upcoming: &mut Panel, options: &ListOptions) {
    match options {
        ListOptions::Released(options) => released.show(options),
        ListOptions::Upcoming(options) => upcoming.show(&filters::upcoming_search(options)),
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

/// The text of the note of the game shown, written before the vote or on it.
fn shown_note(note: DiscoverNote<'_>) -> &str {
    match note {
        DiscoverNote::Pending(text) | DiscoverNote::Saved(text) => text,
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
            | Message::Note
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
            | Message::Note
            | Message::Open(_)
            | Message::Showcase(
                showcase::Message::NextScreenshot
                    | showcase::Message::PreviousScreenshot
                    | showcase::Message::ToggleAbout
                    | showcase::Message::ToggleTags
                    | showcase::Message::ToggleReviews
                    | showcase::Message::ToggleFeatureSheet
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
        Key::Character(key) if key.eq_ignore_ascii_case("f") => {
            Some(Message::Showcase(showcase::Message::ToggleFeatureSheet))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("k") => {
            Some(Message::Showcase(showcase::Message::ScrollUp))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("j") => {
            Some(Message::Showcase(showcase::Message::ScrollDown))
        }
        Key::Character(key) if key.eq_ignore_ascii_case("l") => Some(Message::MoreLike),
        Key::Character(key) if game::save_key(key.as_str()) => Some(Message::Save),
        Key::Character(key) if game::note_key(key.as_str()) => Some(Message::Note),
        Key::Character(key) => game::pick_key(key.as_str())
            .map(|pick| match pick {
                Pick::Played => Message::Played,
                pick => Message::Vote(pick),
            })
            .or_else(|| game::link_key(key.as_str()).map(Message::Open)),
        Key::Named(_) | Key::Unidentified => None,
    }
}

/// Why an upcoming game came up.
fn creator_lines(developer: Option<&str>, franchise: Option<&str>) -> Vec<String> {
    liked_creators(developer, franchise)
        .into_iter()
        .map(|creator| match creator {
            Creator::Series(name) => format!("Series you like: {name}"),
            Creator::Developer(name) => format!("Developer you like: {name}"),
        })
        .collect()
}

fn empty_line(empty: Empty) -> String {
    match empty {
        Empty::Released { because, .. } => format::empty_because(because),
        // Without any upcoming game in the catalog no filter can help, so the line says when
        // they come.
        Empty::NoUpcomingGames => "Upcoming games appear after the next catalog update".to_string(),
        Empty::NoUpcomingMatch { .. } => "No upcoming games match your filters".to_string(),
    }
}

#[cfg(test)]
impl Discover {
    pub fn seen(&self) -> super::Seen {
        super::Seen {
            facade: Arc::clone(&self.gamepalate),
            showcase: Some(self.showcase.facade()),
            playtime_rows: vec![self.panel.offers_playtime()],
            games: self
                .model
                .released()
                .queue()
                .into_iter()
                .flat_map(|queue| queue.around(100, 100))
                .map(|game| game.id)
                .collect(),
            selected: self.shown(),
        }
    }

    /// Searches again and waits for the answers.
    pub fn fill(&mut self) {
        let options = self.model.released().options().clone();
        let search = Input::Search(ListOptions::Released(options));
        for request in self.model.update(search).requests {
            let answer = self.gamepalate.discover_answer(request);
            let _task = self.update(Message::Answered(answer));
        }
    }

    pub fn shown(&self) -> Option<AppId> {
        self.current().map(Shown::id)
    }
}

#[cfg(test)]
mod tests {
    use iced::keyboard::{Location, Modifiers, key};

    use gamepalate_app::FilterOptions;

    use super::*;

    #[tokio::test]
    async fn the_playtime_shows_after_the_update_at_startup() {
        use crate::screen::showcase::testing::{GAME, data_folder, open, open_with_playtime};

        let dir = data_folder();
        let gamepalate = open(dir.path());
        let (mut page, _task) = Discover::opened(&gamepalate, None);
        assert_eq!(page.showcase.band(GAME), None);

        let _task = page.use_gamepalate(None, &open_with_playtime(dir.path()));

        assert_eq!(
            page.showcase.band(GAME),
            Some(gamepalate_app::PlaytimeBand::From20To50)
        );
    }

    #[tokio::test]
    async fn the_playtime_row_comes_with_the_table_after_the_update_at_startup() {
        use crate::screen::showcase::testing::{data_folder, open, open_with_playtime};

        let dir = data_folder();
        let gamepalate = open(dir.path());
        let (mut page, _task) = Discover::opened(&gamepalate, None);
        assert!(!page.panel.offers_playtime());

        let _task =
            page.use_gamepalate(Some(gamepalate.revision()), &open_with_playtime(dir.path()));

        assert!(page.panel.offers_playtime());
    }

    #[tokio::test]
    async fn another_table_makes_the_filtered_queue_again_but_the_same_files_keep_it() {
        use crate::screen::showcase::testing::{data_folder, open, open_with_median};

        let dir = data_folder();
        let first = open_with_median(dir.path(), 1785);
        let mut settings = first.gui_settings();
        settings.search.filters.playtime = vec![gamepalate_app::PlaytimeBand::From20To50];
        first
            .change_gui_settings(|saved| *saved = settings)
            .unwrap();
        let made_again = |page: &mut Discover, now: &Arc<Gamepalate>| {
            page.model.update(Input::Left {
                revision: first.revision(),
            });
            let _task = page.use_gamepalate(Some(first.revision()), now);
            let effects = page
                .model
                .update(Input::Returned(Box::new(now.discover_start(None))));
            !effects.requests.is_empty()
        };

        let (mut page, _task) = Discover::opened(&first, None);
        let same = open(dir.path());
        assert!(!made_again(&mut page, &same), "the same files keep it");

        let (mut page, _task) = Discover::opened(&first, None);
        let other = open_with_median(dir.path(), 2000);
        assert!(made_again(&mut page, &other), "another table, same size");
    }

    #[test]
    fn l_asks_for_the_games_like_this() {
        for key in ["l", "L"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::MoreLike)
            ));
        }
    }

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
        assert_eq!(Layout::Beside(844.0).top_space(632.0), 38.625);
        assert_eq!(Layout::Beside(480.0).top_space(500.0), 6.0);
        assert_eq!(Layout::Beside(480.0).top_space(480.0), 0.0);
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
    fn opens_the_features_with_f_like_the_other_sheets_and_the_filters_with_ctrl_f() {
        for key in ["f", "F"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Showcase(showcase::Message::ToggleFeatureSheet))
            ));
            assert!(matches!(
                key_message(with_ctrl(Key::Character(key.into()))),
                Some(Message::ToggleFilters)
            ));
        }
        // The open filters stop it, an open sheet gives it its place
        let features = Message::Showcase(showcase::Message::ToggleFeatureSheet);
        assert!(acts_on_the_game(&features));
        assert!(!stopped_by_popup(&features));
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
    fn n_opens_the_note_in_either_case_and_ctrl_n_does_nothing() {
        for key in ["n", "N"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Note)
            ));
        }
        assert!(key_message(with_ctrl(Key::Character("n".into()))).is_none());
    }

    #[test]
    fn an_open_popup_or_panel_stops_the_note() {
        assert!(stopped_by_popup(&Message::Note));
        assert!(acts_on_the_game(&Message::Note));
    }

    #[test]
    fn space_is_a_later() {
        let space = key_message(pressed(Key::Named(Named::Space)));

        assert!(matches!(space, Some(Message::Later)));
    }

    #[test]
    fn an_upcoming_game_says_which_creators_you_like_series_first() {
        assert_eq!(
            creator_lines(Some("Studio"), Some("Saga")),
            ["Series you like: Saga", "Developer you like: Studio"]
        );
        assert_eq!(
            creator_lines(Some("Studio"), None),
            ["Developer you like: Studio"]
        );
        assert!(creator_lines(None, None).is_empty());
    }

    #[test]
    fn an_upcoming_list_without_games_waits_for_the_update_not_for_the_filters() {
        assert_eq!(
            empty_line(Empty::NoUpcomingGames),
            "Upcoming games appear after the next catalog update"
        );
        assert_eq!(
            empty_line(Empty::NoUpcomingMatch { can_undo: false }),
            "No upcoming games match your filters"
        );
    }

    #[test]
    fn the_panel_of_each_side_shows_the_options_the_model_gives_back() {
        let panel = |options: &SearchOptions| {
            Panel::new(
                Vec::new(),
                &FilterOptions::default(),
                "€".to_string(),
                true,
                options,
            )
        };
        let plain = SearchOptions::default();
        let mut released = panel(&plain);
        let mut upcoming = panel(&plain).for_upcoming();
        let mut back = SearchOptions::default();
        back.filters.max_price_cents = Some(1500);

        show_options(
            &mut released,
            &mut upcoming,
            &ListOptions::Released(back.clone()),
        );
        show_options(
            &mut released,
            &mut upcoming,
            &ListOptions::Upcoming(UpcomingOptions {
                without_early_access: Some(true),
                ..UpcomingOptions::default()
            }),
        );

        let Action::Search(shown) = released.update(&plain, filters::Message::Done) else {
            panic!("the panel of Released shows the options");
        };
        assert_eq!(shown.filters.max_price_cents, Some(1500));
        let Action::Search(shown) = upcoming.update(&plain, filters::Message::Done) else {
            panic!("the panel of Upcoming shows the options");
        };
        assert_eq!(shown.filters.without_early_access, Some(true));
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
}
