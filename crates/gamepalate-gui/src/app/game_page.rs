use std::sync::Arc;

use gamepalate_app::{
    AppId, DiscoverPlace, FamilyChange, GameStanding, GameView, Gamepalate, ListId, Lists,
    SaveChange, TrailerPlace, VoteKind,
};
use iced::{
    Center, ContentFit, Element, Fill, Size, Subscription, Task,
    keyboard::{self, Key, key::Named},
    never, padding,
    widget::{
        button, column, container, image, mouse_area, opaque, pick_list, responsive, rich_text,
        row, space, span, stack, text, text::Wrapping,
    },
};
use jiff::civil::Date;

use super::search::standing_text;
use crate::{
    font, format,
    screen::{
        Toasts,
        game::{self, Link, Pick, VOTE_HEIGHT},
        note_menu::{self, Current, NoteMenu},
        save_menu::{self, NO_LISTS, SaveMenu},
        sentence,
        showcase::{self, Showcase},
    },
    style,
};

/// The share of the area below the top bar the sheet takes: the blurred page stays in sight
/// around it.
const SHEET_SHARE: f32 = 0.9;
const SHEET_MAX_WIDTH: f32 = 1200.0;
const CLOSE: char = '\u{E5CD}';
const HEAD_HEIGHT: f32 = 44.0;
const BACK_MAX_WIDTH: f32 = 280.0;
const BESIDE_VOTES: f32 = 520.0;

/// The page of a game, on a sheet over the one you were on until you go back.
pub struct GamePage {
    gamepalate: Arc<Gamepalate>,
    game: GameView,
    place: Place,
    showcase: Showcase,
    toasts: Toasts,
    played: bool,
    save_menu: SaveMenu,
    note_menu: NoteMenu,
    family_menu: OpenMenu,
}

#[derive(Clone, Debug)]
pub enum Message {
    Vote(Pick),
    Later,
    Played,
    Save,
    SaveMenu(save_menu::Message),
    Note,
    NoteMenu(note_menu::Message),
    ListCreated(Result<ListId, String>),
    RemoveVote,
    AddToFamily(String),
    FamilyMenu(bool),
    Saved(String, bool, Result<Option<GameView>, String>),
    Placed(u64, Option<DiscoverPlace>),
    Undo,
    Open(Link),
    MoreLike,
    Back,
    HideToast(u64),
    Showcase(showcase::Message),
}

pub enum Action {
    Run(Task<Message>),
    /// The games like this one were asked for: their sheet goes over this page.
    MoreLike,
    Close,
}

#[derive(Debug, PartialEq)]
enum Status {
    Voted {
        pick: Pick,
        saved: bool,
        /// The names of the lists of the game, in the order of the lists.
        lists: String,
        day: String,
    },
    Plain(String),
}

impl GamePage {
    pub fn new(gamepalate: &Arc<Gamepalate>, id: AppId) -> Option<(GamePage, Task<Message>)> {
        let game = gamepalate.game_view(id)?;
        let mut page = GamePage {
            gamepalate: Arc::clone(gamepalate),
            game,
            place: Place::default(),
            showcase: Showcase::new(gamepalate, showcase::Thumbnails::SMALL),
            toasts: Toasts::default(),
            played: false,
            save_menu: SaveMenu::new(gamepalate),
            note_menu: NoteMenu::default(),
            family_menu: OpenMenu::default(),
        };
        let task = Task::batch([page.load(), page.find_place()]);

        Some((page, task))
    }

    pub fn id(&self) -> AppId {
        self.game.id
    }

    pub fn name(&self) -> &str {
        &self.game.name
    }

    pub fn game_changed(&mut self, game: &GameView) {
        if game.id == self.game.id {
            self.game = game.clone();
        }
    }

    pub fn resized(&mut self) {
        self.showcase.resized();
    }

    pub fn use_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) -> Task<Message> {
        self.gamepalate = Arc::clone(gamepalate);
        self.showcase.use_gamepalate(gamepalate);
        self.save_menu = SaveMenu::new(gamepalate);
        if let Some(game) = gamepalate.game_view(self.game.id) {
            self.game = game;
        }
        self.find_place()
    }

    pub fn update(&mut self, message: Message) -> Action {
        if self.showcase.is_open() && stopped_by_popup(&message) {
            return Action::Run(Task::none());
        }
        self.save_menu.follow(&self.gamepalate);
        let task = match self.handle(message) {
            Action::Run(task) => task,
            left @ (Action::MoreLike | Action::Close) => return left,
        };

        Action::Run(Task::batch([task, self.load()]))
    }

    fn handle(&mut self, message: Message) -> Action {
        let id = self.game.id;
        let task = match message {
            Message::Vote(pick) => match pick.ballot() {
                Some(kind) => self.save(
                    format::voted(&self.game.name, pick),
                    false,
                    move |gamepalate| {
                        gamepalate
                            .vote(id, kind, false, true, None)
                            .map_err(|error| error.to_string())
                    },
                ),
                None => Task::none(),
            },
            Message::Later => self.save(
                format::voted(&self.game.name, Pick::Vote(VoteKind::Later)),
                false,
                move |gamepalate| {
                    gamepalate
                        .vote(id, VoteKind::Later, false, true, None)
                        .map_err(|error| error.to_string())
                },
            ),
            Message::Played if offers_played(&self.game) && !self.game.played_elsewhere => self
                .save(
                    format::elsewhere_text(&self.game.name, true),
                    true,
                    move |gamepalate| {
                        gamepalate
                            .set_played_elsewhere(id, true)
                            .map(|_| ())
                            .map_err(|error| sentence(&error.to_string()))
                    },
                ),
            Message::Played => Task::none(),
            Message::Save if offers_save(&self.game) => {
                self.note_menu.close();
                self.save_menu.open(&self.gamepalate, id);
                Task::none()
            }
            Message::Save => Task::none(),
            Message::Note => match &self.game.vote {
                Some(vote) => {
                    self.save_menu.close();
                    self.note_menu
                        .open(id, vote.note.as_deref())
                        .map(Message::NoteMenu)
                }
                None => Task::none(),
            },
            Message::NoteMenu(message) => match self.note_menu.update(message) {
                Some(text) => {
                    let toast = format::note_toast(gamepalate_app::note_text(&text).is_some());
                    self.save(toast.to_string(), false, move |gamepalate| {
                        gamepalate
                            .set_note(id, Some(text))
                            .map_err(|error| error.to_string())
                    })
                }
                None => Task::none(),
            },
            Message::SaveMenu(message) => {
                let (saved, lists) = match &self.game.vote {
                    Some(vote) => (vote.saved, vote.lists.clone()),
                    None => (false, NO_LISTS.clone()),
                };
                let (action, task) = self.save_menu.update(message, saved, &lists);
                let task = task.map(Message::SaveMenu);
                match action {
                    Some(save_menu::Action::Save(change)) => {
                        Task::batch([task, self.change_saved(change)])
                    }
                    Some(save_menu::Action::Create(name)) => {
                        let gamepalate = Arc::clone(&self.gamepalate);
                        let create = Task::perform(
                            async move {
                                gamepalate
                                    .create_list(&name)
                                    .map_err(|error| sentence(&error.to_string()))
                            },
                            Message::ListCreated,
                        );
                        Task::batch([task, create])
                    }
                    None => task,
                }
            }
            Message::ListCreated(Ok(list)) => {
                self.save_menu.created(&self.gamepalate);
                self.change_saved(SaveChange::AddTo(list))
            }
            Message::ListCreated(Err(error)) => {
                self.save_menu.refused(error);
                Task::none()
            }
            Message::RemoveVote if self.game.vote.is_some() => self.save(
                format::vote_removed(&self.game.name),
                false,
                move |gamepalate| {
                    gamepalate
                        .remove_vote(id)
                        .map_err(|error| error.to_string())
                },
            ),
            Message::RemoveVote => Task::none(),
            Message::AddToFamily(family) if joins_families(&self.game) => {
                self.family_menu.set(false);
                let text = format::added_to_family(&family);
                let change = FamilyChange::AddGame { family, game: id };
                self.save(text, false, move |gamepalate| {
                    gamepalate
                        .change_families(&change)
                        .map(|_| ())
                        .map_err(|error| sentence(&error.to_string()))
                })
            }
            Message::AddToFamily(_) => Task::none(),
            Message::FamilyMenu(open) => {
                self.family_menu.set(open);
                Task::none()
            }
            Message::Saved(text, undo, Ok(game)) => {
                if let Some(game) = game {
                    self.game = game;
                }
                if !offers_families(&self.game) {
                    self.family_menu.set(false);
                }
                self.played = undo;
                Task::batch([
                    self.toasts.show(text, undo, Message::HideToast),
                    self.find_place(),
                ])
            }
            Message::Saved(_, _, Err(error)) => self.show_toast(error),
            Message::Placed(asked, place) => {
                self.place.answer(asked, place);
                Task::none()
            }
            Message::Undo if self.played => {
                self.played = false;
                self.save("Undone".to_string(), false, move |gamepalate| {
                    gamepalate
                        .set_played_elsewhere(id, false)
                        .map(|_| ())
                        .map_err(|error| sentence(&error.to_string()))
                })
            }
            Message::Undo => Task::none(),
            Message::Open(link) => {
                game::open(link, &self.game.name, &self.game.store_url);
                Task::none()
            }
            Message::Back if self.showcase.is_open() => self
                .showcase
                .update(showcase::Message::Close)
                .map(Message::Showcase),
            Message::MoreLike
                if self.save_menu.is_open()
                    || self.note_menu.is_open()
                    || self.family_menu.is_open() =>
            {
                Task::none()
            }
            Message::MoreLike => return Action::MoreLike,
            Message::Back if self.family_menu.close() => Task::none(),
            Message::Back => return Action::Close,
            Message::HideToast(toast) => {
                self.toasts.hide(toast);
                Task::none()
            }
            Message::Showcase(message) => self.showcase.update(message).map(Message::Showcase),
        };

        Action::Run(task)
    }

    fn change_saved(&mut self, change: SaveChange) -> Task<Message> {
        let id = self.game.id;
        let text = match change {
            SaveChange::Save | SaveChange::Unsave => {
                format::save_toast(&self.game.name, change.saves())
            }
            SaveChange::AddTo(list) => format::list_toast(self.save_menu.name(list), true),
            SaveChange::RemoveFrom(list) => format::list_toast(self.save_menu.name(list), false),
        };
        self.save(text, false, move |gamepalate| {
            gamepalate
                .save(id, change, false, true, None)
                .map_err(|error| error.to_string())
        })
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
        Subscription::batch([keyboard::listen().filter_map(key_message), trailer])
    }

    pub fn place_trailers(&mut self, place: TrailerPlace) -> Task<Message> {
        self.showcase.place_trailers(place).map(Message::Showcase)
    }

    /// The search over the page stops the trailer.
    pub fn stop_trailer(&mut self) {
        self.showcase.stop_trailer();
    }

    /// The videos of the About sheet stop while the search covers the page.
    pub fn cover(&mut self, covered: bool) {
        self.showcase.cover(covered);
    }

    /// The sheet over `backdrop`, the blurred page. `area` is the size below the top bar, `under`
    /// names what the sheet goes back to.
    pub fn view<'a>(
        &'a self,
        scale: f32,
        area: Size,
        backdrop: Option<&image::Handle>,
        under: &str,
    ) -> Element<'a, Message> {
        let toast = self.toasts.view(Message::Undo);
        let body = container(responsive(move |size| self.details(size, scale)))
            .padding(padding::top(16).bottom(16).left(20).right(8))
            .width(Fill)
            .height(Fill)
            .clip(true);
        let actions = container(
            container(responsive(|size| self.action_row(size.width))).height(VOTE_HEIGHT),
        )
        .padding([10, 20])
        .width(Fill);
        let sheet = container(column![
            self.head(under),
            style::separator(),
            stack![body].push(toast),
            style::separator(),
            actions
        ])
        .width(sheet_size(area).width)
        .height(sheet_size(area).height)
        .style(style::popup);

        let backdrop = backdrop.map(|handle| {
            image(handle.clone())
                .width(Fill)
                .height(Fill)
                .content_fit(ContentFit::Fill)
        });
        let veil = opaque(
            mouse_area(
                container(space())
                    .width(Fill)
                    .height(Fill)
                    .style(style::frosted_veil),
            )
            .on_press(Message::Back),
        );

        stack![]
            .push(backdrop)
            .push(veil)
            .push(container(opaque(sheet)).center(Fill))
            .push(self.showcase.zoom().map(|zoom| zoom.map(Message::Showcase)))
            .push(
                self.showcase
                    .popup(&self.game.name)
                    .map(|popup| popup.map(Message::Showcase)),
            )
            .into()
    }

    /// The way back, and the links of the game.
    fn head<'a>(&self, under: &str) -> Element<'a, Message> {
        let back = back_button(under, Some(CLOSE), Message::Back);
        row![
            space().width(Fill),
            game::link_buttons(&game::Link::ALL, font::NOTE_SIZE, |link| {
                Some(Message::Open(link))
            }),
            style::divider(),
            back,
        ]
        .spacing(game::ACTION_SPACING)
        .padding(padding::left(20).right(12))
        .height(HEAD_HEIGHT)
        .align_y(Center)
        .into()
    }

    fn details(&self, size: Size, scale: f32) -> Element<'_, Message> {
        let game = &self.game;
        let status =
            status(game, self.save_menu.lists(), jiff::Zoned::now().date()).map(|status| {
                let spans = match status {
                    Status::Voted {
                        pick,
                        saved,
                        lists,
                        day,
                    } => {
                        let mut spans = vec![
                            span("Voted "),
                            span(format::pick(pick)).font(font::SEMIBOLD),
                        ];
                        if saved {
                            spans.push(span(" · Saved"));
                        }
                        if !lists.is_empty() {
                            spans.push(span(format!(" · {lists}")));
                        }
                        spans.push(span(format!(" · {day}")));
                        spans
                    }
                    Status::Plain(line) => vec![span(line)],
                };
                rich_text(spans)
                    .size(font::BAR_SIZE)
                    .style(style::muted)
                    .on_link_click(never)
            });
        // An empty line while the place is found, so the columns below don't move
        let place = match &self.place.found {
            None => Some(" ".to_string()),
            Some(Some(place)) => Some(format::discover_place(
                place,
                game.played_elsewhere && !game.in_library,
            )),
            Some(None) => None,
        }
        .map(|line| text(line).size(font::BAR_SIZE).style(style::muted));
        let showcase = &self.showcase;

        game::body(
            game::Body {
                heading: column![game::detail_title(&game.name)]
                    .push(
                        showcase
                            .byline(game.id)
                            .map(|line| line.map(Message::Showcase)),
                    )
                    .push(status)
                    .push(place)
                    .spacing(4)
                    .into(),
                figures: game::detail_figures(
                    Some((
                        &game.reviews,
                        Message::Showcase(showcase::Message::ToggleReviews),
                    )),
                    Some(Some(&game.price)),
                    self.gamepalate.currency(),
                ),
                gallery: Box::new(move |width, height| {
                    showcase
                        .gallery(game.id, width, height, scale)
                        .map(Message::Showcase)
                }),
                strip: Box::new(move |width| {
                    let sheets = showcase
                        .strip(game.id)
                        .map(|keys| keys.map(Message::Showcase));
                    game::strip(width, sheets, Some(Message::MoreLike), None)
                }),
            },
            size,
            showcase::max_screenshot_width(scale),
            showcase.thumbnails(),
        )
    }

    fn action_row(&self, width: f32) -> Element<'_, Message> {
        let game = &self.game;
        let current = game.vote.as_ref().map(Pick::of);
        let (would_try_hours, elsewhere_hours) = (
            self.gamepalate.would_try_hours(),
            self.gamepalate.elsewhere_hours(),
        );
        let save = offers_save(game);
        let noted = game.vote.is_some();
        let vote_width = game::vote_width(
            width,
            BESIDE_VOTES
                + if save { game::SAVE_SPACE } else { 0.0 }
                + if noted { game::NOTE_SPACE } else { 0.0 },
        );
        let votes = game::vote_buttons(
            |key, pick| {
                let (message, current) = match pick {
                    Pick::Played => (
                        (!game.played_elsewhere).then_some(Message::Played),
                        game.played_elsewhere,
                    ),
                    pick => (Some(Message::Vote(pick)), current == Some(pick)),
                };
                game::vote_button(
                    key,
                    pick,
                    game::tip(pick, would_try_hours, elsewhere_hours),
                    true,
                    vote_width,
                    message,
                    current,
                )
            },
            offers_played(game),
            save.then(|| {
                let vote = game.vote.as_ref();
                self.save_menu.save(
                    vote.is_some_and(|vote| vote.saved),
                    vote.map_or(&NO_LISTS, |vote| &vote.lists),
                    Some(Message::Save),
                    Message::SaveMenu,
                )
            }),
            game.vote.as_ref().map(|vote| {
                let current = Current {
                    text: vote.note.as_deref(),
                    waits: false,
                };
                self.note_menu
                    .note(current, Some(Message::Note), Message::NoteMenu)
            }),
        )
        .push(
            row![
                style::divider(),
                game::moves(Some(Message::Later), Some(Message::Back)),
            ]
            .spacing(game::ACTION_SPACING)
            .align_y(Center),
        );
        let remove = game.vote.is_some().then(|| {
            button(text("Remove vote").size(font::BAR_SIZE))
                .padding(0)
                .style(style::key_action)
                .on_press(Message::RemoveVote)
        });
        let families = offers_families(game).then(|| {
            let families = pick_list(
                game.other_families.as_slice(),
                None::<String>,
                Message::AddToFamily,
            )
            .placeholder("Add to family")
            .text_size(font::NOTE_SIZE)
            .padding([4, 8])
            .style(style::dropdown)
            .menu_style(style::menu)
            .on_open(Message::FamilyMenu(true))
            .on_close(Message::FamilyMenu(false));
            self.family_menu.view(families.into())
        });

        row![votes, space().width(Fill)]
            .push(remove)
            .push(families)
            .spacing(game::ACTION_SPACING)
            .height(Fill)
            .align_y(Center)
            .into()
    }

    fn save(
        &self,
        text: String,
        undo: bool,
        change: impl FnOnce(&Gamepalate) -> Result<(), String> + Send + 'static,
    ) -> Task<Message> {
        let gamepalate = Arc::clone(&self.gamepalate);
        let id = self.game.id;

        Task::perform(
            async move {
                change(&gamepalate)?;
                Ok(gamepalate.game_view(id))
            },
            move |result| Message::Saved(text.clone(), undo, result),
        )
    }

    fn load(&mut self) -> Task<Message> {
        let id = [self.game.id];
        self.showcase
            .follow(Some(self.game.id), self.game.reviews.total > 0);

        self.showcase.load(&id, &id, &[]).map(Message::Showcase)
    }

    /// Where the game stands in Discover, said again after each change.
    fn find_place(&mut self) -> Task<Message> {
        let asked = self.place.ask();
        let gamepalate = Arc::clone(&self.gamepalate);
        let id = self.game.id;

        Task::perform(
            async move { gamepalate.discover_place(id, &gamepalate.discover_options()) },
            move |place| Message::Placed(asked, place),
        )
    }

    fn show_toast(&mut self, text: String) -> Task<Message> {
        self.toasts.show(text, false, Message::HideToast)
    }
}

/// Where the game stands in Discover. Finding it takes about a second, so an answer asked before
/// the last change is old.
#[derive(Debug, Default)]
struct Place {
    asked: u64,
    /// `None` while it is being found.
    found: Option<Option<DiscoverPlace>>,
}

impl Place {
    fn ask(&mut self) -> u64 {
        self.asked += 1;
        self.found = None;
        self.asked
    }

    fn answer(&mut self, asked: u64, place: Option<DiscoverPlace>) {
        if asked == self.asked {
            self.found = Some(place);
        }
    }
}

/// Whether the menu of a pick list is open. The list keeps that to itself and has no way to close
/// it, so the menu closes by drawing the list anew, with a column around it or without.
#[derive(Debug, Default)]
pub(super) struct OpenMenu {
    open: bool,
    wrapped: bool,
}

impl OpenMenu {
    pub fn set(&mut self, open: bool) {
        self.open = open;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Closes the menu, and says whether it was open.
    pub fn close(&mut self) -> bool {
        self.wrapped ^= self.open;
        std::mem::take(&mut self.open)
    }

    pub fn view<'a, M: 'a>(&self, list: Element<'a, M>) -> Element<'a, M> {
        if self.wrapped {
            column![list].into()
        } else {
            list
        }
    }
}

/// Esc and what it goes back to, on the right of the head of a sheet. A long name is cut.
pub(super) fn back_button<'a, M: Clone + 'a>(
    under: &str,
    icon: Option<char>,
    on_press: M,
) -> Element<'a, M> {
    button(
        row![
            container(text("Esc").size(font::NOTE_SIZE - 1.0))
                .padding([1, 6])
                .style(style::muted_keycap),
            container(
                text(format!("Back to {under}"))
                    .size(font::NOTE_SIZE)
                    .wrapping(Wrapping::None)
            )
            .max_width(BACK_MAX_WIDTH)
            .clip(true),
        ]
        .push(icon.map(|icon| text(icon).font(font::ICONS).size(font::icon(11.0))))
        .spacing(8)
        .align_y(Center),
    )
    .padding([4, 8])
    .style(style::text_button)
    .on_press(on_press)
    .into()
}

/// The sheet in `area`, the size below the top bar. Browse takes the same size.
pub(super) fn sheet_size(area: Size) -> Size {
    Size::new(
        (area.width * SHEET_SHARE).min(SHEET_MAX_WIDTH),
        area.height * SHEET_SHARE,
    )
}

/// A game of the Library is played already: 4 is not offered there.
fn offers_played(game: &GameView) -> bool {
    !game.in_library
}

/// A game you have cannot be saved.
fn offers_save(game: &GameView) -> bool {
    !game.owned()
}

/// The families are made of games you played, as in the Library.
fn joins_families(game: &GameView) -> bool {
    game.in_library || game.played_elsewhere
}

fn offers_families(game: &GameView) -> bool {
    joins_families(game) && !game.other_families.is_empty()
}

fn status(game: &GameView, lists: &Lists, today: Date) -> Option<Status> {
    let standing = game.standing?;
    let voted = matches!(standing, GameStanding::WouldTry | GameStanding::NotForMe);

    match &game.vote {
        Some(vote) if voted => Some(Status::Voted {
            pick: Pick::of(vote),
            saved: vote.saved,
            lists: vote
                .lists
                .iter()
                .filter_map(|list| lists.get(list).map(String::as_str))
                .collect::<Vec<_>>()
                .join(", "),
            day: format::voted_day(&vote.date, today),
        }),
        _ => Some(Status::Plain(standing_text(standing))),
    }
}

fn stopped_by_popup(message: &Message) -> bool {
    matches!(
        message,
        Message::Vote(_)
            | Message::Later
            | Message::Played
            | Message::Save
            | Message::Note
            | Message::RemoveVote
            | Message::AddToFamily(_)
            | Message::Open(_)
            | Message::MoreLike
    )
}

fn key_message(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };

    if modifiers.command() {
        return match key.as_ref() {
            Key::Character("z" | "Z") => Some(Message::Undo),
            _ => None,
        };
    }

    match key {
        Key::Named(Named::Escape | Named::Backspace) => Some(Message::Back),
        Key::Named(Named::Space) => Some(Message::Later),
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

#[cfg(test)]
impl GamePage {
    pub fn seen(&self) -> crate::screen::Seen {
        crate::screen::Seen {
            facade: Arc::clone(&self.gamepalate),
            showcase: Some(self.showcase.facade()),
            playtime_rows: Vec::new(),
            games: Vec::new(),
            selected: Some(self.game.id),
        }
    }

    pub fn game(&self) -> &GameView {
        &self.game
    }

    pub fn is_covered(&self) -> bool {
        self.showcase.is_covered()
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_app::{LeftOut, Price, Reviews, Vote};
    use iced::keyboard::{Location, Modifiers, key};

    use super::*;

    fn found(standing: Option<GameStanding>, vote: Option<Vote>) -> GameView {
        GameView {
            id: AppId(1145360),
            name: "Hades".to_string(),
            price: Price {
                original_cents: 2450,
                discount: None,
            },
            reviews: Reviews {
                total: 100,
                positive: 98,
            },
            store_url: String::new(),
            standing,
            vote,
            in_library: matches!(standing, Some(GameStanding::InLibrary { .. })),
            played_elsewhere: standing == Some(GameStanding::PlayedElsewhere),
            other_families: vec!["cozy".to_string()],
        }
    }

    fn today() -> Date {
        "2026-11-13".parse().unwrap()
    }

    #[tokio::test]
    async fn the_playtime_shows_after_the_update_at_startup() {
        use crate::screen::showcase::testing::{GAME, data_folder, open, open_with_playtime};

        let dir = data_folder();
        let gamepalate = open(dir.path());
        let (mut page, _task) = GamePage::new(&gamepalate, GAME).unwrap();
        assert_eq!(page.showcase.band(GAME), None);

        let _task = page.use_gamepalate(&open_with_playtime(dir.path()));

        assert_eq!(
            page.showcase.band(GAME),
            Some(gamepalate_app::PlaytimeBand::From20To50)
        );
    }

    #[tokio::test]
    async fn l_asks_for_the_games_like_this_one_but_not_over_a_menu() {
        use crate::screen::showcase::testing::{GAME, data_folder, open};

        assert!(matches!(
            key_message(pressed(Key::Character("l".into()))),
            Some(Message::MoreLike)
        ));
        let dir = data_folder();
        let (mut page, _task) = GamePage::new(&open(dir.path()), GAME).unwrap();

        assert!(matches!(page.update(Message::MoreLike), Action::MoreLike));
        let _task = page.update(Message::FamilyMenu(true));
        assert!(matches!(page.update(Message::MoreLike), Action::Run(_)));
        let _task = page.update(Message::Back);
        assert!(matches!(page.update(Message::MoreLike), Action::MoreLike));
        let _task = page.update(Message::Save);
        assert!(matches!(page.update(Message::MoreLike), Action::Run(_)));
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
    fn the_keys_vote_mark_played_and_open_the_links() {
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
        assert!(matches!(
            key_message(pressed(Key::Named(Named::Space))),
            Some(Message::Later)
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("Q".into()))),
            Some(Message::Open(Link::Steam))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("e".into()))),
            Some(Message::Open(Link::Hltb))
        ));
        assert!(key_message(pressed(Key::Character("5".into()))).is_none());
    }

    #[test]
    fn s_opens_the_save_menu_in_either_case_and_ctrl_s_does_nothing() {
        for key in ["s", "S"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Save)
            ));
        }
        assert!(key_message(pressed_with(Key::Character("s".into()), Modifiers::CTRL)).is_none());
    }

    #[test]
    fn n_opens_the_note_in_either_case_and_ctrl_n_does_nothing() {
        for key in ["n", "N"] {
            assert!(matches!(
                key_message(pressed(Key::Character(key.into()))),
                Some(Message::Note)
            ));
        }
        assert!(key_message(pressed_with(Key::Character("n".into()), Modifiers::CTRL)).is_none());
    }

    #[test]
    fn an_open_popup_stops_the_note() {
        assert!(stopped_by_popup(&Message::Note));
    }

    #[test]
    fn a_game_you_have_has_no_save() {
        let owned = found(Some(GameStanding::InLibrary { hours: 42.0 }), None);
        let elsewhere = found(Some(GameStanding::PlayedElsewhere), None);
        let unknown = found(None, None);
        let later = found(
            Some(GameStanding::Later { days_left: 3 }),
            Some(Vote::new(VoteKind::Later, "2026-11-10")),
        );

        assert!(!offers_save(&owned) && !offers_save(&elsewhere));
        assert!(offers_save(&unknown) && offers_save(&later));
    }

    #[test]
    fn the_status_says_when_the_vote_has_the_save() {
        let saved = Vote {
            saved: true,
            ..Vote::new(VoteKind::WouldTry, "2026-11-13")
        };

        assert_eq!(
            status(
                &found(Some(GameStanding::WouldTry), Some(saved)),
                &Lists::new(),
                today()
            ),
            Some(Status::Voted {
                pick: Pick::Vote(VoteKind::WouldTry),
                saved: true,
                lists: String::new(),
                day: "today".to_string()
            })
        );
    }

    #[test]
    fn the_status_names_the_lists_in_their_order() {
        let lists = Lists::from([
            (ListId(2), "Co-op".to_string()),
            (ListId(5), "On sale".to_string()),
            (ListId(7), "Steam Deck".to_string()),
        ]);
        let vote = Vote {
            saved: true,
            lists: [ListId(5), ListId(2)].into(),
            ..Vote::new(VoteKind::WouldTry, "2026-11-13")
        };

        assert_eq!(
            status(
                &found(Some(GameStanding::WouldTry), Some(vote)),
                &lists,
                today()
            ),
            Some(Status::Voted {
                pick: Pick::Vote(VoteKind::WouldTry),
                saved: true,
                lists: "Co-op, On sale".to_string(),
                day: "today".to_string()
            })
        );
    }

    #[test]
    fn escape_and_backspace_go_back() {
        for key in [Named::Escape, Named::Backspace] {
            assert!(matches!(
                key_message(pressed(Key::Named(key))),
                Some(Message::Back)
            ));
        }
    }

    #[test]
    fn the_description_tags_reviews_and_screenshots_have_the_keys_of_discover() {
        assert!(matches!(
            key_message(pressed(Key::Character("d".into()))),
            Some(Message::Showcase(showcase::Message::ToggleAbout))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("T".into()))),
            Some(Message::Showcase(showcase::Message::ToggleTags))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("r".into()))),
            Some(Message::Showcase(showcase::Message::ToggleReviews))
        ));
        assert!(matches!(
            key_message(pressed(Key::Character("F".into()))),
            Some(Message::Showcase(showcase::Message::ToggleFeatureSheet))
        ));
        assert!(matches!(
            key_message(pressed(Key::Named(Named::ArrowRight))),
            Some(Message::Showcase(showcase::Message::NextScreenshot))
        ));
    }

    #[test]
    fn ctrl_z_undoes_the_game_played_elsewhere() {
        assert!(matches!(
            key_message(pressed_with(Key::Character("z".into()), Modifiers::CTRL)),
            Some(Message::Undo)
        ));
        assert!(key_message(pressed_with(Key::Character("1".into()), Modifiers::CTRL)).is_none());
    }

    #[test]
    fn an_open_popup_stops_the_actions_but_not_going_back() {
        assert!(stopped_by_popup(&Message::Vote(Pick::Vote(
            VoteKind::NotForMe
        ))));
        assert!(stopped_by_popup(&Message::Later));
        assert!(stopped_by_popup(&Message::Played));
        assert!(stopped_by_popup(&Message::Save));
        assert!(stopped_by_popup(&Message::RemoveVote));
        assert!(stopped_by_popup(&Message::Open(Link::Eneba)));
        assert!(!stopped_by_popup(&Message::Back));
        assert!(!stopped_by_popup(&Message::Showcase(
            showcase::Message::Close
        )));
    }

    #[test]
    fn the_sheet_leaves_a_tenth_of_the_area_around_it() {
        assert_eq!(
            sheet_size(Size::new(1280.0, 755.0)),
            Size::new(1152.0, 679.5)
        );
        assert_eq!(sheet_size(Size::new(1920.0, 1000.0)).width, SHEET_MAX_WIDTH);
    }

    #[test]
    fn a_game_of_the_library_has_no_played_and_can_join_a_family() {
        let owned = found(Some(GameStanding::InLibrary { hours: 42.0 }), None);
        let elsewhere = found(Some(GameStanding::PlayedElsewhere), None);
        let unknown = found(None, None);

        assert!(!offers_played(&owned) && joins_families(&owned));
        assert!(offers_played(&elsewhere) && joins_families(&elsewhere));
        assert!(offers_played(&unknown) && !joins_families(&unknown));
    }

    #[test]
    fn the_status_says_the_vote_and_its_day() {
        let vote = Vote::new(VoteKind::NotForMe, "2026-11-13");

        assert_eq!(
            status(
                &found(Some(GameStanding::NotForMe), Some(vote)),
                &Lists::new(),
                today()
            ),
            Some(Status::Voted {
                pick: Pick::Vote(VoteKind::NotForMe),
                saved: false,
                lists: String::new(),
                day: "today".to_string()
            })
        );
        assert_eq!(
            status(
                &found(
                    Some(GameStanding::WouldTry),
                    Some(Vote::new(VoteKind::WouldTry, "2026-11-02"))
                ),
                &Lists::new(),
                today()
            ),
            Some(Status::Voted {
                pick: Pick::Vote(VoteKind::WouldTry),
                saved: false,
                lists: String::new(),
                day: "2 Nov".to_string()
            })
        );
    }

    #[test]
    fn the_status_says_the_library_the_games_played_elsewhere_and_the_laters() {
        let later = Vote::new(VoteKind::Later, "2026-11-01");

        assert_eq!(
            status(
                &found(Some(GameStanding::InLibrary { hours: 42.0 }), None),
                &Lists::new(),
                today()
            ),
            Some(Status::Plain("In your library · 42 h".to_string()))
        );
        assert_eq!(
            status(
                &found(Some(GameStanding::PlayedElsewhere), None),
                &Lists::new(),
                today()
            ),
            Some(Status::Plain("Played elsewhere".to_string()))
        );
        assert_eq!(
            status(
                &found(Some(GameStanding::Later { days_left: 12 }), Some(later)),
                &Lists::new(),
                today()
            ),
            Some(Status::Plain("Later · back in 12 days".to_string()))
        );
        assert_eq!(status(&found(None, None), &Lists::new(), today()), None);
    }

    #[test]
    fn a_place_asked_before_the_last_change_is_dropped() {
        let mut place = Place::default();
        let before_the_vote = place.ask();
        let after_the_vote = place.ask();

        place.answer(
            before_the_vote,
            Some(DiscoverPlace::Shown { position: 214 }),
        );
        assert_eq!(place.found, None);

        place.answer(after_the_vote, Some(DiscoverPlace::LeftOut(LeftOut::Voted)));
        assert_eq!(
            place.found,
            Some(Some(DiscoverPlace::LeftOut(LeftOut::Voted)))
        );

        place.ask();
        assert_eq!(place.found, None);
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
