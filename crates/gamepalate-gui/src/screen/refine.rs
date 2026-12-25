use std::{
    collections::{BTreeSet, HashMap},
    fmt,
    sync::Arc,
};

use gamepalate_app::{
    AppId, BuyOrder, BuySettings, FilterOptions, Gamepalate, ListId, PlayOrder, PlaySettings,
    RefineGame, RefineList, RefineLists, RefineMode, RefineSettings, RefineShow, SaveChange,
    SearchOptions, TrailerPlace,
};
use iced::{
    Center, Element, Event, Fill, Size, Subscription, Task, event,
    keyboard::{self, Key, key::Named},
    widget::{
        Id, button, column, container, image, pick_list, responsive, row, scrollable::Viewport,
        sensor, space, text, text::Wrapping, tooltip,
    },
};

use super::{
    Toasts,
    discover::filters::{self, Action, Panel},
    game::{self, Link, Pick},
    game_list::{self, GameList, Layout, PageKey, Step},
    library::handle,
    note_menu::{self, Current, NoteMenu},
    save_menu::{self, SaveMenu},
    sentence,
    showcase::{self, Showcase, images::Images},
};
use crate::{font, format, style};

const MODES: [RefineMode; 2] = [RefineMode::Play, RefineMode::Buy];
const PLAY_ORDERS: [Order; 2] = [
    Order::Play(PlayOrder::BestMatch),
    Order::Play(PlayOrder::Positive),
];
const BUY_ORDERS: [Order; 4] = [
    Order::Buy(BuyOrder::BestMatch),
    Order::Buy(BuyOrder::Price),
    Order::Buy(BuyOrder::Discount),
    Order::Buy(BuyOrder::Newest),
];
const LIST: Id = Id::new("refine-list");
// The summary of the filters fits the list on one line.
const SUMMARY_CHARS: usize = 46;
const NO_PLAY: &str = "No games you haven't played";
const NO_BUY: &str = "No Would try or wishlist games you don't own";

/// Refine: the games you own and haven't played, or the ones you would buy, to pick the next.
pub struct Refine {
    gamepalate: Arc<Gamepalate>,
    pub(crate) mode: RefineMode,
    play: Side,
    buy: Side,
    play_order: PlayOrder,
    buy_order: BuyOrder,
    /// Include your wishlist, in Buy.
    wishlist: bool,
    pub(crate) panel_open: bool,
    tools_height: f32,
    pub(crate) list: GameList<AppId>,
    capsules: Images<image::Allocation, AppId>,
    toasts: Toasts,
    played: Option<AppId>,
    /// The game hidden last in Play, which Undo shows again.
    hidden: Option<AppId>,
    save_menu: SaveMenu,
    note_menu: NoteMenu,
    showcase: Showcase,
}

/// A mode: its list as the facade made it, where each game of it is, and its filters.
struct Side {
    list: RefineList,
    position: HashMap<AppId, usize>,
    filters: FilterOptions,
    panel: Panel,
}

/// An order of the menu: `pick_list` wants `Display`, which the orders of the file cannot have.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Order {
    Play(PlayOrder),
    Buy(BuyOrder),
}

#[derive(Clone, Debug)]
pub enum Message {
    Mode(RefineMode),
    Order(Order),
    Filters(filters::Message),
    ToggleFilters,
    CloseFilters,
    ResetFilters,
    ToolsMeasured(Size),
    Select(usize),
    Previous,
    Next,
    Scrolled(Viewport),
    Matched(RefineMode),
    Vote(Pick),
    VoteSaved(Result<(), String>),
    Save,
    SaveMenu(save_menu::Message),
    Note,
    NoteMenu(note_menu::Message),
    ListCreated(AppId, Result<ListId, String>),
    Played,
    PlayedSaved(AppId, String, Result<bool, String>),
    Undo,
    Undone(Result<(), String>),
    Play,
    ShowInLibrary,
    Hide,
    HideSaved(AppId, String, Result<bool, String>),
    OpenInSteam,
    SettingsSaved(Result<(), String>),
    Open(Link),
    HideToast(u64),
    Showcase(showcase::Message),
    /// The games like the selected one: the app opens them over the page.
    MoreLike,
    CapsuleLoaded(AppId, Option<image::Handle>),
    CapsuleAllocated(AppId, Option<image::Allocation>),
}

impl Refine {
    pub fn new(gamepalate: &Arc<Gamepalate>) -> (Refine, Task<Message>) {
        let saved = gamepalate.gui_settings().refine;
        let panel = || {
            Panel::new(
                gamepalate.tag_names(),
                &FilterOptions::default(),
                format::currency_symbol(gamepalate.currency()),
                gamepalate.has_playtimes(),
                &SearchOptions::default(),
            )
            .without_bets()
        };
        let mut refine = Refine {
            gamepalate: Arc::clone(gamepalate),
            mode: opening_mode(saved.mode),
            play: Side::new(saved.play.filters, panel().for_owned()),
            buy: Side::new(saved.buy.filters, panel()),
            play_order: saved.play.order,
            buy_order: saved.buy.order,
            wishlist: saved.buy.wishlist,
            panel_open: false,
            tools_height: 0.0,
            list: GameList::new(LIST, game_list::ROW_HEIGHT),
            capsules: Images::with_capacity(game_list::PICTURES_KEPT),
            toasts: Toasts::default(),
            played: None,
            hidden: None,
            save_menu: SaveMenu::new(gamepalate),
            note_menu: NoteMenu::default(),
            showcase: Showcase::new(gamepalate, showcase::Thumbnails::SMALL),
        };
        let errors: Vec<String> = refine.reload();
        refine.list.set_lines(refine.shown_rows());
        let mut tasks = vec![refine.load(), refine.find_matches()];
        for error in errors {
            tasks.push(refine.show_toast(error));
        }
        let task = Task::batch(tasks);

        (refine, task)
    }

    /// A new facade with another table of playtimes: the lists are made again, with the same game
    /// selected if it is still there.
    pub fn use_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) -> Task<Message> {
        self.gamepalate = Arc::clone(gamepalate);
        for side in [&mut self.play, &mut self.buy] {
            side.panel.use_playtimes(gamepalate.has_playtimes());
        }
        self.showcase.use_gamepalate(gamepalate);
        self.save_menu = SaveMenu::new(gamepalate);
        let changed = self.changed();
        self.note_menu.keep_for(self.current().map(|game| game.id));

        Task::batch([changed, self.load(), self.load_capsules()])
    }

    /// The game to show the likes of, unless something open has the keys. A game out of the
    /// catalog has none.
    pub fn more_like(&self) -> Option<AppId> {
        let busy = self.showcase.is_open()
            || self.panel_open
            || self.save_menu.is_open()
            || self.note_menu.is_open();
        if busy {
            return None;
        }
        self.current()
            .filter(|game| game.price.is_some())
            .map(|game| game.id)
    }

    pub fn resized(&mut self) {
        self.showcase.resized();
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let message = scrolled_by_popup(message, self.showcase.is_popup_open());
        if self.showcase.is_open() && stopped_by_popup(&message) {
            return Task::none();
        }
        if self.panel_open && acts_on_the_page(&message) {
            return Task::none();
        }
        if self.mode == RefineMode::Play && votes(&message) {
            return Task::none();
        }
        if stops_the_trailer(&message) {
            self.showcase.stop_trailer();
        }
        let task = self.handle(message);
        self.save_menu.keep_for(self.current().map(|game| game.id));
        self.note_menu.keep_for(self.current().map(|game| game.id));

        Task::batch([task, self.load(), self.load_capsules()])
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Mode(mode) if mode == self.mode => {}
            Message::Mode(mode) => {
                self.mode = mode;
                self.panel_open = false;
                return Task::batch([self.restart(), self.save_settings()]);
            }
            Message::Order(order) => {
                match order {
                    Order::Play(order) => self.play_order = order,
                    Order::Buy(order) => self.buy_order = order,
                }
                return Task::batch([self.restart(), self.save_settings()]);
            }
            Message::Filters(message) => return self.change_filters(message),
            Message::ToggleFilters if self.panel_open => self.panel_open = false,
            Message::ToggleFilters => {
                self.panel_open = true;
                let (buy, wishlist) = (self.mode == RefineMode::Buy, self.wishlist);
                let side = self.side_mut();
                side.panel.show(&search_options(&side.filters));
                if buy {
                    side.panel.show_wishlist(wishlist);
                }
            }
            Message::CloseFilters => self.panel_open = false,
            Message::ResetFilters => {
                self.side_mut().filters = FilterOptions::default();
                if self.mode == RefineMode::Buy {
                    self.wishlist = true;
                }
                return Task::batch([self.restart(), self.save_settings()]);
            }
            Message::ToolsMeasured(size) => self.tools_height = size.height,
            Message::Select(index) => self.list.select(index),
            Message::Previous => return self.list.previous(),
            Message::Next => return self.list.next(),
            Message::Scrolled(viewport) => self.list.scrolled(viewport),
            // The lists are asked again only here: asked when the other mode's Best match arrives,
            // they would end the wait of this one under rows still in the order of their names
            Message::Matched(mode) => {
                let first = self.side_of(mode).list.matches_waiting;
                if starts_over(first, mode == self.mode, self.is_best_match(mode)) {
                    return self.restart();
                }
            }
            Message::Vote(pick) => {
                if let (Some(game), Some(kind)) = (self.current(), pick.ballot()) {
                    let text = format::voted(&game.name, pick);
                    let id = game.id;
                    let gamepalate = Arc::clone(&self.gamepalate);
                    let save = Task::perform(
                        async move {
                            gamepalate
                                .vote(id, kind, false, false, None)
                                .map_err(|error| error.to_string())
                        },
                        Message::VoteSaved,
                    );
                    return Task::batch([save, self.show_toast(text), self.list.next()]);
                }
            }
            // A game voted out of Buy leaves the list at once; the others keep their place
            Message::VoteSaved(Ok(())) => return self.changed(),
            Message::VoteSaved(Err(error)) => return self.show_toast(error),
            Message::Save => {
                if let Some(id) = self.current().map(|game| game.id) {
                    self.note_menu.close();
                    self.save_menu.open(&self.gamepalate, id);
                }
            }
            Message::Note => {
                if let Some(game) = self.current()
                    && let Some(vote) = &game.vote
                {
                    let (id, note) = (game.id, vote.note.clone());
                    self.save_menu.close();
                    return self
                        .note_menu
                        .open(id, note.as_deref())
                        .map(Message::NoteMenu);
                }
            }
            Message::NoteMenu(message) => {
                let id = self.note_menu.game();
                let (Some(id), Some(text)) = (id, self.note_menu.update(message)) else {
                    return Task::none();
                };
                let (toast, save) =
                    note_menu::write(&self.gamepalate, id, text, Message::VoteSaved);
                return Task::batch([save, self.show_toast(toast.to_string())]);
            }
            Message::SaveMenu(message) => {
                let Some(game) = self
                    .current()
                    .filter(|game| self.save_menu.game() == Some(game.id))
                else {
                    return Task::none();
                };
                let id = game.id;
                let (saved, lists) = saved_of(game);
                let (action, task) = self.save_menu.update(message, saved, &lists);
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
                return self.change_saved(id, SaveChange::AddTo(list));
            }
            Message::ListCreated(_, Err(error)) => self.save_menu.refused(error),
            Message::Played => {
                if let Some(game) = self.current() {
                    let (id, name) = (game.id, game.name.clone());
                    let gamepalate = Arc::clone(&self.gamepalate);
                    return Task::perform(
                        async move {
                            gamepalate
                                .set_played_elsewhere(id, true)
                                .map_err(|error| sentence(&error.to_string()))
                        },
                        move |result| Message::PlayedSaved(id, name.clone(), result),
                    );
                }
            }
            Message::PlayedSaved(id, name, Ok(before)) => {
                self.played = (!before).then_some(id);
                let text = format::elsewhere_text(&name, true);
                let toast = self.toasts.show(text, !before, Message::HideToast);
                let next = self.list.next();
                return Task::batch([toast, next, self.changed()]);
            }
            Message::PlayedSaved(_, _, Err(error)) => return self.show_toast(error),
            Message::Hide => {
                if let Some(game) = self.current() {
                    let (id, name) = (game.id, game.name.clone());
                    let gamepalate = Arc::clone(&self.gamepalate);
                    return Task::perform(
                        async move {
                            gamepalate
                                .hide_game(id, true)
                                .map_err(|error| sentence(&error.to_string()))
                        },
                        move |result| Message::HideSaved(id, name.clone(), result),
                    );
                }
            }
            Message::HideSaved(id, name, Ok(before)) => {
                self.hidden = (!before).then_some(id);
                let toast =
                    self.toasts
                        .show(format::hidden_text(&name), !before, Message::HideToast);
                let next = self.list.next();
                return Task::batch([toast, next, self.changed()]);
            }
            Message::HideSaved(_, _, Err(error)) => return self.show_toast(error),
            Message::Undo if self.mode == RefineMode::Play => {
                if let Some(id) = self.hidden.take() {
                    let gamepalate = Arc::clone(&self.gamepalate);
                    return Task::perform(
                        async move {
                            gamepalate
                                .hide_game(id, false)
                                .map(|_| ())
                                .map_err(|error| sentence(&error.to_string()))
                        },
                        Message::Undone,
                    );
                }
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
            Message::Undone(Ok(())) => {
                let toast = self.show_toast("Undone".to_string());
                return Task::batch([toast, self.changed()]);
            }
            Message::Undone(Err(error)) => return self.show_toast(error),
            Message::Play => {
                if let Some(id) = self.list.current() {
                    super::open(gamepalate_app::play_url(id));
                }
            }
            Message::ShowInLibrary => {
                if let Some(id) = self.list.current() {
                    super::open(gamepalate_app::library_url(id));
                }
            }
            Message::OpenInSteam => {
                if let Some(id) = self.list.current() {
                    super::open(gamepalate_app::store_client_url(id));
                }
            }
            Message::SettingsSaved(Ok(())) => {}
            Message::SettingsSaved(Err(error)) => return self.show_toast(error),
            Message::Open(link) => {
                if let Some(game) = self.current() {
                    game::open(link, &game.name, &game.store_url);
                }
            }
            Message::HideToast(id) => self.toasts.hide(id),
            Message::MoreLike => {}
            Message::Showcase(message) => {
                return self.showcase.update(message).map(Message::Showcase);
            }
            Message::CapsuleLoaded(id, None) => self.capsules.loaded(id, None),
            Message::CapsuleLoaded(id, Some(handle)) => {
                return image::allocate(handle)
                    .map(move |allocation| Message::CapsuleAllocated(id, allocation.ok()));
            }
            Message::CapsuleAllocated(id, allocation) => self.capsules.loaded(id, allocation),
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

    /// A game or the search over Refine stops the trailer.
    pub fn stop_trailer(&mut self) {
        self.showcase.stop_trailer();
    }

    /// The videos of the About sheet stop while a game or the search covers Refine.
    pub fn cover(&mut self, covered: bool) {
        self.showcase.cover(covered);
    }

    pub fn view(&self, scale: f32) -> Element<'_, Message> {
        let panel = self.panel_open.then(|| {
            (
                self.side().panel.view().map(Message::Filters),
                Message::CloseFilters,
            )
        });
        let (tools, list) = self.list();

        game_list::view(
            Layout {
                tools,
                list,
                card: self.card(scale),
                buttons: Box::new(|width| self.buttons(width)),
                toast: self.toasts.view(Message::Undo),
                panel,
                tools_height: self.tools_height,
            },
            &self.showcase,
            self.current().map(|game| game.name.as_str()),
            Message::Showcase,
        )
    }

    /// The tools above the list, and the list.
    fn list(&self) -> (Element<'_, Message>, Element<'_, Message>) {
        let modes = column(MODES.map(|mode| self.mode_card(mode))).spacing(6);
        let orders: &'static [Order] = match self.mode {
            RefineMode::Play => &PLAY_ORDERS,
            RefineMode::Buy => &BUY_ORDERS,
        };
        let arrow = if self.panel_open { '▴' } else { '▾' };
        let tools = row![
            pick_list(orders, Some(self.order()), Message::Order)
                .text_size(font::NOTE_SIZE)
                .padding([4, 8])
                .style(style::dropdown)
                .menu_style(style::menu),
            button(text!("Filters {arrow}").size(font::NOTE_SIZE))
                .padding([4, 8])
                .style(style::text_button)
                .on_press(Message::ToggleFilters),
        ]
        .spacing(8)
        .align_y(Center);
        let active = format::filters(
            &search_options(&self.side().filters),
            self.gamepalate.currency(),
            self.gamepalate.has_playtimes(),
        )
        .map(|summary| {
            let line = |line: String| {
                text(line)
                    .size(font::NOTE_SIZE)
                    .style(style::muted)
                    .wrapping(Wrapping::None)
            };
            let line: Element<'_, Message> = match format::short_filters(&summary, SUMMARY_CHARS) {
                Some(short) => tooltip(
                    line(short),
                    container(text(summary).size(font::NOTE_SIZE))
                        .padding([6, 10])
                        .max_width(game_list::LIST_WIDTH)
                        .style(style::popup),
                    tooltip::Position::Bottom,
                )
                .into(),
                None => line(summary).into(),
            };
            container(line).width(Fill).clip(true)
        });

        let sorting = self.is_best_match(self.mode) && self.side().list.matches_waiting;
        let note = (sorting || !self.list.has_games()).then(|| {
            let note = if sorting {
                "Sorting…"
            } else {
                empty_text(self.mode)
            };
            let reset = (!sorting && self.is_filtered()).then(|| {
                button(text("Reset filters").size(font::NOTE_SIZE))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::ResetFilters)
            });
            container(
                column![text(note).size(font::NOTE_SIZE).style(style::muted)]
                    .push(reset)
                    .spacing(8),
            )
            .padding(16)
        });
        let lines = (!sorting && self.list.has_games()).then(|| {
            self.list
                .view(|index, id| self.line(index, id), Message::Scrolled)
        });
        let body = column![].push(note).push(lines);

        let measured = sensor(column![modes, tools].spacing(10))
            .on_show(Message::ToolsMeasured)
            .on_resize(Message::ToolsMeasured);

        (
            column![measured].push(active).spacing(10).into(),
            body.into(),
        )
    }

    /// A mode at the top of the sidebar: what it holds, and how many games with its filters.
    fn mode_card(&self, mode: RefineMode) -> Element<'_, Message> {
        let chosen = mode == self.mode;
        let (title, description) = match mode {
            RefineMode::Play => ("Play", "Games you own and haven't really played"),
            RefineMode::Buy if self.wishlist => ("Buy", "Your Would try and wishlist"),
            RefineMode::Buy => ("Buy", "Your Would try"),
        };
        let side = self.side_of(mode);
        let count = shown_count(side.list.passing, side.list.total);

        button(
            row![
                column![
                    text(title)
                        .size(font::BAR_SIZE)
                        .font(font::SEMIBOLD)
                        .style(style::refine_mode_title(chosen)),
                    text(description)
                        .size(font::NOTE_SIZE)
                        .style(style::muted)
                        .wrapping(Wrapping::None),
                ]
                .spacing(2)
                .width(Fill),
                text(count).size(font::NOTE_SIZE).style(style::muted),
            ]
            .spacing(8)
            .align_y(Center),
        )
        .width(Fill)
        .padding([8, 10])
        .style(style::refine_mode(chosen))
        .on_press(Message::Mode(mode))
        .into()
    }

    fn line(&self, index: usize, id: AppId) -> Option<Element<'_, Message>> {
        let game = self.side().game(id)?;
        let picture = game_list::row_picture(self.capsules.get(&id));
        let out_now = shows_out_now(self.mode, game).then(game_list::out_now);
        let name = game_list::row_name(out_now, &game.name);
        let price = (self.mode == RefineMode::Buy)
            .then(|| game_list::row_price(game.price, None, self.gamepalate.currency()));

        Some(
            button(
                row![picture, name]
                    .push(price)
                    .spacing(10)
                    .height(Fill)
                    .align_y(Center),
            )
            .width(Fill)
            .height(game_list::ROW_HEIGHT)
            .padding([0, 12])
            .style(style::list_row(index == self.list.selected()))
            .on_press(Message::Select(index))
            .into(),
        )
    }

    fn card(&self, scale: f32) -> Element<'_, Message> {
        match self.current() {
            Some(game) => responsive(move |size| self.details(game, size, scale)).into(),
            None => container(space()).center(Fill).into(),
        }
    }

    /// No line of the vote here: the games are already voted, and the mode says which way.
    fn details<'a>(&'a self, game: &'a RefineGame, size: Size, scale: f32) -> Element<'a, Message> {
        game_list::page(
            &self.showcase,
            game_list::Page {
                id: game.id,
                name: &game.name,
                under_name: None,
                reviews: game.reviews.as_ref(),
                price: shows_price(self.mode).then_some(game.price.as_ref()),
                coming: None,
                currency: self.gamepalate.currency(),
                bet_every: game
                    .vote
                    .as_ref()
                    .is_some_and(|vote| vote.bet)
                    .then(|| self.gamepalate.bet_every()),
                // Only the games of the catalog have a price
                more_like: game.price.is_some().then_some(Message::MoreLike),
                links: links_of(self.mode),
            },
            size,
            scale,
            Message::Showcase,
            Message::Open,
        )
    }

    /// Play, Show in library and Hide in Play; Open in Steam and the votes in Buy.
    fn buttons(&self, width: f32) -> Element<'_, Message> {
        let game = self.current();
        let on_game = |message: Message| game.is_some().then_some(message);
        let buttons: Element<'_, Message> = match self.mode {
            RefineMode::Play => game::backlog_buttons(
                true,
                on_game(Message::Play),
                on_game(Message::ShowInLibrary),
                on_game(Message::Hide),
            )
            .into(),
            RefineMode::Buy => {
                let (would_try_hours, elsewhere_hours) = (
                    self.gamepalate.would_try_hours(),
                    self.gamepalate.elsewhere_hours(),
                );
                let save_space = if game.is_some() {
                    game::SAVE_SPACE
                } else {
                    0.0
                } + if game.is_some_and(|game| game.vote.is_some()) {
                    game::NOTE_SPACE
                } else {
                    0.0
                };
                let vote_width = game::vote_width(width, game::OPEN_IN_STEAM_SPACE + save_space);
                let votes = game::vote_buttons(
                    |key, pick| {
                        let message = match pick {
                            Pick::Played => Message::Played,
                            pick => Message::Vote(pick),
                        };
                        let current = game
                            .and_then(|game| game.vote.as_ref())
                            .is_some_and(|vote| Pick::of(vote) == pick);
                        game::vote_button(
                            key,
                            pick,
                            game::tip(pick, would_try_hours, elsewhere_hours),
                            true,
                            vote_width,
                            on_game(message),
                            current,
                        )
                    },
                    true,
                    game.map(|game| {
                        let (saved, lists) = saved_of(game);
                        self.save_menu
                            .save(saved, &lists, Some(Message::Save), Message::SaveMenu)
                    }),
                    game.and_then(|game| game.vote.as_ref()).map(|vote| {
                        let current = Current {
                            text: vote.note.as_deref(),
                            waits: false,
                        };
                        self.note_menu
                            .note(current, Some(Message::Note), Message::NoteMenu)
                    }),
                )
                .width(Fill);
                row![
                    game::open_in_steam_button(on_game(Message::OpenInSteam)),
                    votes
                ]
                .spacing(game::GROUP_SPACING)
                .align_y(Center)
                .into()
            }
        };

        container(buttons).center_y(Fill).into()
    }

    fn side(&self) -> &Side {
        self.side_of(self.mode)
    }

    fn side_mut(&mut self) -> &mut Side {
        self.side_of_mut(self.mode)
    }

    fn side_of(&self, mode: RefineMode) -> &Side {
        match mode {
            RefineMode::Play => &self.play,
            RefineMode::Buy => &self.buy,
        }
    }

    fn side_of_mut(&mut self, mode: RefineMode) -> &mut Side {
        match mode {
            RefineMode::Play => &mut self.play,
            RefineMode::Buy => &mut self.buy,
        }
    }

    fn current(&self) -> Option<&RefineGame> {
        self.list.current().and_then(|id| self.side().game(id))
    }

    /// True when a filter of the panel is on, or Buy leaves out the wishlist.
    fn is_filtered(&self) -> bool {
        filters::any_on(&self.side().filters, self.gamepalate.has_playtimes())
            || (self.mode == RefineMode::Buy && !self.wishlist)
    }

    /// The order of the menu for the mode shown.
    fn order(&self) -> Order {
        match self.mode {
            RefineMode::Play => Order::Play(self.play_order),
            RefineMode::Buy => Order::Buy(self.buy_order),
        }
    }

    fn is_best_match(&self, mode: RefineMode) -> bool {
        match mode {
            RefineMode::Play => self.play_order == PlayOrder::BestMatch,
            RefineMode::Buy => self.buy_order == BuyOrder::BestMatch,
        }
    }

    fn settings(&self) -> RefineSettings {
        RefineSettings {
            mode: saved_mode(self.mode),
            play: PlaySettings {
                order: self.play_order,
                filters: self.play.filters.clone(),
            },
            buy: BuySettings {
                order: self.buy_order,
                wishlist: self.wishlist,
                filters: self.buy.filters.clone(),
            },
        }
    }

    /// The lists of both modes again, with their filters. A filter that cannot be applied any
    /// more is dropped, and its error returned.
    fn reload(&mut self) -> Vec<String> {
        let lists = self.gamepalate.refine_lists(&self.settings());
        self.accept(lists)
    }

    /// Keeps the lists the facade made. A mode whose filters cannot be applied goes back to the
    /// defaults and is asked again.
    fn accept(&mut self, lists: RefineLists) -> Vec<String> {
        let mut errors = Vec::new();
        for (mode, list) in [(RefineMode::Play, lists.play), (RefineMode::Buy, lists.buy)] {
            match list {
                Ok(list) => self.side_of_mut(mode).keep(list),
                Err(error) => {
                    self.side_of_mut(mode).filters = FilterOptions::default();
                    errors.push(sentence(&error.to_string()));
                }
            }
        }
        if !errors.is_empty() {
            errors.extend(self.reload());
        }
        errors
    }

    fn show_toasts(&mut self, errors: Vec<String>) -> Task<Message> {
        Task::batch(errors.into_iter().map(|error| self.show_toast(error)))
    }

    /// The games again after a vote, Played, Hide, Save or Undo: a game that left the mode goes
    /// at once, and the selection stays on its game, or on the one that took its place.
    fn changed(&mut self) -> Task<Message> {
        let errors = self.reload();
        let toasts = self.show_toasts(errors);
        let lines = self.shown_rows();
        let refresh = self.list.refresh(lines);
        let matches = self.find_matches();

        Task::batch([toasts, refresh, matches])
    }

    /// Saves the change to Save on `id`. The game stays selected.
    fn change_saved(&mut self, id: AppId, change: SaveChange) -> Task<Message> {
        let Some(game) = self.buy.game(id) else {
            return Task::none();
        };
        let text = match change {
            SaveChange::Save | SaveChange::Unsave => format::save_toast(&game.name, change.saves()),
            SaveChange::AddTo(list) => format::list_toast(self.save_menu.name(list), true),
            SaveChange::RemoveFrom(list) => format::list_toast(self.save_menu.name(list), false),
        };
        let gamepalate = Arc::clone(&self.gamepalate);
        let save = Task::perform(
            async move {
                gamepalate
                    .save(id, change, false, false, None)
                    .map_err(|error| error.to_string())
            },
            Message::VoteSaved,
        );
        Task::batch([save, self.show_toast(text)])
    }

    /// The games again, from the first at the top: after a change of mode, order or filter.
    fn restart(&mut self) -> Task<Message> {
        let errors = self.reload();
        self.restarted(errors)
    }

    /// The lists as they are, from the first at the top, with the errors of asking for them.
    fn restarted(&mut self, errors: Vec<String>) -> Task<Message> {
        let toasts = self.show_toasts(errors);
        let lines = self.shown_rows();

        Task::batch([toasts, self.list.restart(lines)])
    }

    fn shown_rows(&self) -> Vec<AppId> {
        self.side().list.games.iter().map(|game| game.id).collect()
    }

    fn change_filters(&mut self, message: filters::Message) -> Task<Message> {
        let side = self.side_mut();
        let options = search_options(&side.filters);
        let action = side.panel.update(&options, message);
        match action {
            Action::Stay => Task::none(),
            Action::Close => {
                self.panel_open = false;
                Task::none()
            }
            Action::Search(options) => {
                self.panel_open = false;
                let wishlist = self.side().panel.wishlist();
                let before = (self.side().filters.clone(), self.wishlist);
                self.side_mut().filters = options.filters;
                if let Some(wishlist) = wishlist {
                    self.wishlist = wishlist;
                }
                let lists = self.gamepalate.refine_lists(&self.settings());
                let own = match self.mode {
                    RefineMode::Play => &lists.play,
                    RefineMode::Buy => &lists.buy,
                };
                if let Err(error) = own {
                    let error = sentence(&error.to_string());
                    (self.side_mut().filters, self.wishlist) = before;
                    return self.show_toast(error);
                }
                let errors = self.accept(lists);
                Task::batch([self.restarted(errors), self.save_settings()])
            }
        }
    }

    fn save_settings(&self) -> Task<Message> {
        let gamepalate = Arc::clone(&self.gamepalate);
        let settings = self.settings();

        Task::perform(
            async move {
                gamepalate
                    .change_gui_settings(|gui| gui.refine = settings)
                    .map_err(|error| sentence(&error.to_string()))
            },
            Message::SettingsSaved,
        )
    }

    /// The Best match of both modes, in the background, to keep in the facade: at the opening and
    /// after every vote.
    fn find_matches(&self) -> Task<Message> {
        Task::batch(MODES.map(|mode| {
            let gamepalate = Arc::clone(&self.gamepalate);
            Task::perform(async move { gamepalate.refine_matches(mode) }, move |_| {
                Message::Matched(mode)
            })
        }))
    }

    fn load(&mut self) -> Task<Message> {
        let has_reviews = self
            .current()
            .and_then(|game| game.reviews.as_ref())
            .is_some_and(|reviews| reviews.total > 0);
        self.list
            .load(&mut self.showcase, has_reviews)
            .map(Message::Showcase)
    }

    /// The header images of the rows near the window.
    fn load_capsules(&mut self) -> Task<Message> {
        let near: Vec<AppId> = self.list.lines()[self.list.near()].to_vec();
        self.capsules.keep_only(&near);
        let started = self.capsules.want(near);

        Task::batch(started.into_iter().map(|id| {
            let gamepalate = Arc::clone(&self.gamepalate);
            Task::perform(
                async move { gamepalate.banner(id).await.ok().map(handle) },
                move |handle| Message::CapsuleLoaded(id, handle),
            )
        }))
    }

    fn show_toast(&mut self, text: String) -> Task<Message> {
        self.toasts.show(text, false, Message::HideToast)
    }
}

impl Side {
    fn new(filters: FilterOptions, panel: Panel) -> Side {
        Side {
            list: RefineList {
                games: Vec::new(),
                passing: 0,
                total: 0,
                matches_waiting: false,
            },
            position: HashMap::new(),
            filters,
            panel,
        }
    }

    fn keep(&mut self, list: RefineList) {
        self.position = list
            .games
            .iter()
            .enumerate()
            .map(|(index, game)| (game.id, index))
            .collect();
        self.list = list;
    }

    /// A game of the list.
    fn game(&self, id: AppId) -> Option<&RefineGame> {
        self.position
            .get(&id)
            .and_then(|&index| self.list.games.get(index))
    }
}

impl fmt::Display for Order {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Order::Play(PlayOrder::BestMatch) | Order::Buy(BuyOrder::BestMatch) => "Best match",
            Order::Play(PlayOrder::Positive) => "By positive reviews",
            Order::Buy(BuyOrder::Price) => "Price",
            Order::Buy(BuyOrder::Discount) => "Discount",
            Order::Buy(BuyOrder::Newest) => "Newest",
        })
    }
}

fn opening_mode(show: RefineShow) -> RefineMode {
    match show {
        RefineShow::Play => RefineMode::Play,
        RefineShow::Buy => RefineMode::Buy,
    }
}

fn saved_mode(mode: RefineMode) -> RefineShow {
    match mode {
        RefineMode::Play => RefineShow::Play,
        RefineMode::Buy => RefineShow::Buy,
    }
}

/// The options the panel works on: the filters alone.
fn search_options(filters: &FilterOptions) -> SearchOptions {
    SearchOptions {
        filters: filters.clone(),
        ..SearchOptions::default()
    }
}

/// The list starts again from the top when the Best match that arrives is the first of the mode
/// shown, and the mode is ordered by it: before, it only had the games in the order of their names.
fn starts_over(first: bool, shown: bool, best_match: bool) -> bool {
    first && shown && best_match
}

/// Save on a game as the list knows it: saved or not, and its lists.
fn saved_of(game: &RefineGame) -> (bool, BTreeSet<ListId>) {
    game.vote.as_ref().map_or((false, BTreeSet::new()), |vote| {
        (vote.saved, vote.lists.clone())
    })
}

/// How many games a mode shows, and of how many when the filters leave some out.
fn shown_count(shown: usize, all: usize) -> String {
    if shown < all {
        format!(
            "{} of {}",
            format::count(shown as u32),
            format::count(all as u32)
        )
    } else {
        format::count(all as u32)
    }
}

fn empty_text(mode: RefineMode) -> &'static str {
    match mode {
        RefineMode::Play => NO_PLAY,
        RefineMode::Buy => NO_BUY,
    }
}

/// The messages that vote, which Play has none of.
fn votes(message: &Message) -> bool {
    matches!(
        message,
        Message::Vote(_) | Message::Played | Message::Save | Message::Note
    )
}

fn scrolled_by_popup(message: Message, popup_open: bool) -> Message {
    match message {
        Message::Previous if popup_open => {
            Message::Showcase(game_list::popup_scroll(Step::Previous))
        }
        Message::Next if popup_open => Message::Showcase(game_list::popup_scroll(Step::Next)),
        message => message,
    }
}

fn stopped_by_popup(message: &Message) -> bool {
    matches!(
        message,
        Message::Previous
            | Message::Next
            | Message::Vote(_)
            | Message::Played
            | Message::Save
            | Message::Note
            | Message::Open(_)
            | Message::ToggleFilters
    )
}

/// A vote moves on: the trailer stops even on the last game.
fn stops_the_trailer(message: &Message) -> bool {
    matches!(message, Message::Vote(_) | Message::Played | Message::Save)
}

fn acts_on_the_page(message: &Message) -> bool {
    matches!(
        message,
        Message::Previous
            | Message::Next
            | Message::Vote(_)
            | Message::Played
            | Message::Save
            | Message::Note
            | Message::Open(_)
    ) || matches!(message, Message::Showcase(message) if game_list::acts_on_the_page(message))
}

// A field of the filters keeps Esc for itself, so Esc is heard here whatever took it.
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

/// The price only for the games to buy: the others are owned.
fn shows_price(mode: RefineMode) -> bool {
    mode == RefineMode::Buy
}

/// «Out now» beside the name, in Buy only.
fn shows_out_now(mode: RefineMode, game: &RefineGame) -> bool {
    mode == RefineMode::Buy && game.out_now
}

/// The links under the thumbnails: in Buy, Steam is Open in Steam already; in Play, Eneba sells
/// a game owned.
fn links_of(mode: RefineMode) -> &'static [Link] {
    match mode {
        RefineMode::Play => &[Link::Steam, Link::Hltb],
        RefineMode::Buy => &[Link::Eneba, Link::Hltb],
    }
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

    if let Some(key) = game_list::page_key(&key) {
        return Some(match key {
            PageKey::Step(Step::Previous) => Message::Previous,
            PageKey::Step(Step::Next) => Message::Next,
            PageKey::Showcase(message) => Message::Showcase(message),
            PageKey::MoreLike => Message::MoreLike,
        });
    }

    match key {
        Key::Character(character) if game::save_key(&character) => Some(Message::Save),
        Key::Character(character) if game::note_key(&character) => Some(Message::Note),
        Key::Character(character) => game::pick_key(&character)
            .map(|pick| match pick {
                Pick::Played => Message::Played,
                pick => Message::Vote(pick),
            })
            .or_else(|| game::link_key(&character).map(Message::Open)),
        Key::Named(_) | Key::Unidentified => None,
    }
}

#[cfg(test)]
impl Refine {
    pub fn seen(&self) -> super::Seen {
        super::Seen {
            facade: Arc::clone(&self.gamepalate),
            showcase: Some(self.showcase.facade()),
            playtime_rows: vec![
                self.play.panel.offers_playtime(),
                self.buy.panel.offers_playtime(),
            ],
            games: self.shown_rows(),
            selected: self.selected(),
        }
    }

    pub fn selected(&self) -> Option<AppId> {
        self.current().map(|game| game.id)
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_app::VoteKind;
    use iced::keyboard::{Location, Modifiers, key};

    use super::*;

    fn game(id: u32, name: &str) -> RefineGame {
        RefineGame {
            id: AppId(id),
            name: name.to_string(),
            price: None,
            reviews: None,
            store_url: String::new(),
            vote: None,
            wished: false,
            added: None,
            release_date: None,
            upcoming: false,
            out_now: false,
        }
    }

    #[tokio::test]
    async fn the_list_and_the_panel_follow_a_new_table_of_playtimes() {
        use crate::screen::showcase::testing::{GAME, data_folder, open, open_with_median};

        let dir = data_folder();
        let bare = open(dir.path());
        bare.vote(GAME, gamepalate_app::VoteKind::WouldTry, false, false, None)
            .unwrap();
        bare.change_gui_settings(|settings| {
            settings.refine.mode = gamepalate_app::RefineShow::Buy;
            settings.refine.buy.order = BuyOrder::Newest;
            settings.refine.buy.filters.playtime = vec![gamepalate_app::PlaytimeBand::From20To50];
        })
        .unwrap();
        let (mut page, _task) = Refine::new(&bare);
        assert!(page.list.has_games(), "without the table nothing is cut");
        assert!(!page.play.panel.offers_playtime());
        assert!(!page.buy.panel.offers_playtime());
        assert!(!page.is_filtered(), "there is nothing to reset");

        let _task = page.use_gamepalate(&open_with_median(dir.path(), 1785));
        assert!(page.list.has_games(), "the game is in the band");
        assert!(page.play.panel.offers_playtime());
        assert!(page.buy.panel.offers_playtime());
        assert!(page.is_filtered());

        let _task = page.use_gamepalate(&open_with_median(dir.path(), 60));
        assert!(!page.list.has_games(), "the game is in another band");
        assert!(page.play.panel.offers_playtime());
        assert!(page.buy.panel.offers_playtime());
    }

    #[test]
    fn out_now_shows_in_the_rows_of_buy_only() {
        let out = RefineGame {
            out_now: true,
            ..game(1, "Hades II")
        };

        assert!(shows_out_now(RefineMode::Buy, &out));
        assert!(!shows_out_now(RefineMode::Play, &out));
        assert!(!shows_out_now(RefineMode::Buy, &game(2, "Hades")));
    }

    #[test]
    fn each_mode_goes_to_the_file_and_back() {
        for mode in MODES {
            assert_eq!(opening_mode(saved_mode(mode)), mode);
        }
    }

    #[test]
    fn each_mode_offers_only_its_own_orders() {
        assert!(
            PLAY_ORDERS
                .iter()
                .all(|order| matches!(order, Order::Play(_)))
        );
        assert!(
            BUY_ORDERS
                .iter()
                .all(|order| matches!(order, Order::Buy(_)))
        );
    }

    #[test]
    fn the_menu_names_the_orders_of_each_mode() {
        let names =
            |orders: &[Order]| -> Vec<String> { orders.iter().map(Order::to_string).collect() };

        assert_eq!(names(&PLAY_ORDERS), ["Best match", "By positive reviews"]);
        assert_eq!(
            names(&BUY_ORDERS),
            ["Best match", "Price", "Discount", "Newest"]
        );
    }

    #[test]
    fn the_list_starts_over_only_for_the_first_best_match_of_the_mode_shown() {
        assert!(starts_over(true, true, true));
        assert!(!starts_over(false, true, true));
        assert!(!starts_over(true, false, true));
        assert!(!starts_over(true, true, false));
    }

    #[test]
    fn a_game_is_found_by_its_place_in_the_list_the_facade_made() {
        let mut side = Side::new(
            FilterOptions::default(),
            Panel::new(
                Vec::new(),
                &FilterOptions::default(),
                "€".to_string(),
                true,
                &SearchOptions::default(),
            ),
        );
        side.keep(RefineList {
            games: vec![game(3, "Gamma"), game(1, "Alpha")],
            passing: 2,
            total: 5,
            matches_waiting: false,
        });

        assert_eq!(
            side.game(AppId(1)).map(|game| game.name.as_str()),
            Some("Alpha")
        );
        assert_eq!(
            side.game(AppId(3)).map(|game| game.name.as_str()),
            Some("Gamma")
        );
        assert!(side.game(AppId(2)).is_none());
    }

    #[test]
    fn each_mode_says_why_it_is_empty() {
        assert_eq!(empty_text(RefineMode::Play), "No games you haven't played");
        assert_eq!(
            empty_text(RefineMode::Buy),
            "No Would try or wishlist games you don't own"
        );
    }

    #[test]
    fn the_count_says_how_many_the_filters_leave_out() {
        assert_eq!(shown_count(240, 240), "240");
        assert_eq!(shown_count(173, 240), "173 of 240");
        assert_eq!(shown_count(0, 0), "0");
    }

    #[test]
    fn play_has_no_votes() {
        assert!(votes(&Message::Vote(Pick::Vote(VoteKind::WouldTry))));
        assert!(votes(&Message::Played));
        assert!(votes(&Message::Save));
        assert!(votes(&Message::Note));
        assert!(!votes(&Message::Undo));
        assert!(!votes(&Message::Hide));
        assert!(!votes(&Message::Play));
        assert!(!votes(&Message::Next));
    }

    #[test]
    fn buy_shows_the_price_and_play_does_not() {
        assert!(shows_price(RefineMode::Buy));
        assert!(!shows_price(RefineMode::Play));
    }

    #[test]
    fn buy_leaves_steam_to_open_in_steam_and_play_leaves_out_eneba() {
        assert_eq!(links_of(RefineMode::Buy), [Link::Eneba, Link::Hltb]);
        assert_eq!(links_of(RefineMode::Play), [Link::Steam, Link::Hltb]);
    }

    #[test]
    fn the_keys_of_votes_work_here() {
        let character = |text: &str| Key::Character(text.into());

        assert!(matches!(
            key_message(pressed(character("1"))),
            Some(Message::Vote(Pick::Vote(VoteKind::WouldTry)))
        ));
        assert!(matches!(
            key_message(pressed(character("3"))),
            Some(Message::Played)
        ));
        assert!(matches!(
            key_message(pressed(character("n"))),
            Some(Message::Note)
        ));
        assert!(matches!(
            key_message(pressed(character("f"))),
            Some(Message::Showcase(showcase::Message::ToggleFeatureSheet))
        ));
        assert!(matches!(
            key_message(pressed_with(character("f"), Modifiers::CTRL)),
            Some(Message::ToggleFilters)
        ));
        assert!(matches!(
            key_message(pressed(character("q"))),
            Some(Message::Open(Link::Steam))
        ));
        assert!(matches!(
            key_message(pressed(Key::Named(Named::ArrowDown))),
            Some(Message::Next)
        ));
        assert!(matches!(
            key_message(pressed_with(character("z"), Modifiers::CTRL)),
            Some(Message::Undo)
        ));
        assert!(matches!(
            key_message(pressed(character("s"))),
            Some(Message::Save)
        ));
    }

    #[test]
    fn a_popup_takes_the_arrows() {
        assert!(matches!(
            scrolled_by_popup(Message::Next, true),
            Message::Showcase(showcase::Message::ScrollDown)
        ));
        assert!(matches!(
            scrolled_by_popup(Message::Next, false),
            Message::Next
        ));
    }

    fn pressed(key: Key) -> keyboard::Event {
        pressed_with(key, Modifiers::empty())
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
