pub(crate) mod account;
pub(crate) mod backdrop;
pub(crate) mod chain;
pub(crate) mod frame;
mod game_page;
mod install;
pub(crate) mod more_like;
pub(crate) mod refresh;
pub(crate) mod search;
pub(crate) mod theme;

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use account::Account;
use gamepalate_app::{
    AppId, GameView, Gamepalate, GuiSettings, PendingUpdate, SavedWindow, TrailerPlace,
    install::{Downloaded, Installed, Target},
    new_version::NewVersion,
    refresh::{Plan, Step},
    setup::{FirstRun, error_chain},
    update::ArchiveState,
};
use iced::{
    Center, ContentFit, Element, Fill, Right, Shrink, Size, Subscription, Task, Theme, Top,
    keyboard::{self, Key},
    padding, time,
    widget::{button, column, container, image, mouse_area, row, space, stack, text, tooltip},
    window,
};

use crate::{
    font, format,
    new_version::{NewVersions, Problem},
    screen::{
        Discover, Library, Profile, Refine, Screen, Settings, Toasts, Votes, discover, library,
        profile, refine, settings, setup, votes,
    },
    smooth::smooth,
    style,
};
use chain::{Chain, StepId};
pub use frame::window_settings;
use frame::{
    CLOSE, MAXIMIZE, MINIMIZE, RESTORE, WindowAction, rescaled, resize_borders, saved_size,
    window_button,
};
use refresh::{
    Refresh, SPIN_TICK, Spinner, data_times, refresh_button, refresh_dot, refresh_tooltip,
    second_line,
};
use search::Search;
use theme::{choice, light, theme, theme_button, toggled};

const UNDERLINE_HEIGHT: f32 = 2.0;
const BAR_HEIGHT: f32 = 44.0;
/// The top bar and the line under it, above the page: the blurred pictures of the page, under
/// the game search and the sheets, leave them sharp.
pub(crate) const PAGE_TOP: f32 = BAR_HEIGHT + 1.0;
const LOGO_BYTES: &[u8] = include_bytes!("../gamepalate-24.png");
const LOGO_SIZE: f32 = 24.0;
const LOGO_SPACING: f32 = 8.0;
const BAR_ICON_SCALE: f32 = 0.85;
const GEAR: char = '\u{E8B8}';
const ACCOUNT_SIZE: f32 = 22.0;
const DOT_SIZE: f32 = 7.0;
const NOTICE_DURATION: Duration = Duration::from_secs(12);

pub struct App {
    gamepalate: Option<Arc<Gamepalate>>,
    pub(crate) screen: Screen,
    pub(crate) theme: Theme,
    window: Option<window::Id>,
    maximized: bool,
    size: Size,
    resized: Size,
    scale: f32,
    last_bar_press: Option<Instant>,
    refresh: Refresh,
    pending: Option<PendingUpdate>,
    renewal_due: bool,
    never_updated: bool,
    startup_error: Option<String>,
    /// The catalog has the games of the first part only, while the rest downloads.
    provisional: bool,
    spin: f32,
    spinner: Option<Spinner>,
    pub(crate) toasts: Toasts,
    new_versions: NewVersions,
    downloaded: Option<Downloaded>,
    installed: Option<Installed>,
    logo: image::Handle,
    pub(crate) families_notice: Option<usize>,
    pub(crate) search: Search,
    pub(crate) account: Account,
    /// The games and the lists of similar ones over the page.
    pub(crate) chain: Option<Chain>,
    /// What waits for the picture of the page before it opens over it.
    opening: Option<Opening>,
    /// Discover set aside while another page is open, to come back to it as it was.
    parked: Option<Box<Discover>>,
    /// Where the selection was in each segment of Votes, for the session.
    votes_places: votes::Places,
}

/// The first step of a chain opened from the page itself.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Over {
    Game(AppId),
    MoreLike(AppId),
}

struct Opening {
    id: StepId,
    over: Over,
    /// The window has changed size since: the picture no longer fits it.
    resized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Start {
    Startup,
    Button,
}

#[derive(Clone, Debug)]
pub enum Message {
    Navigate(Page),
    Discover(discover::Message),
    Refine(refine::Message),
    Votes(votes::Message),
    Library(library::Message),
    Profile(profile::Message),
    Settings(settings::Message),
    Setup(setup::Message),
    Search(search::Message),
    Account(account::Message),
    GamePage(StepId, game_page::Message),
    MoreLike(StepId, more_like::Message),
    OpeningShot(StepId, window::Screenshot),
    OpeningBlurred(StepId, Option<image::Handle>),
    WindowFound(Option<window::Id>),
    Window(WindowAction),
    BarPressed,
    Resized(Size),
    Rescaled(f32),
    Maximized(bool),
    ToggleTheme,
    Refresh,
    ArchiveRead(Start, Result<ArchiveState, String>),
    Refreshing(Step),
    Entered(Arc<Gamepalate>),
    Refreshed(Start, Result<Option<Arc<Gamepalate>>, String>),
    RenewalSkipped,
    RefreshStopped,
    CancelRefresh,
    DismissRefreshError,
    Spin,
    HideToast(u64),
    HideFamiliesNotice,
    OpenProfileFromNotice,
    Reopened(Result<Arc<Gamepalate>, String>),
    NewVersionChecked(Result<Option<NewVersion>, String>),
    NewVersionDownloading(Option<u8>),
    NewVersionDownloaded(Result<Arc<Mutex<Option<Downloaded>>>, Problem>),
    InstallNewVersion,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Discover,
    Refine,
    Votes,
    Library,
    Profile,
    Settings,
}

impl App {
    pub fn new(saved: Option<SavedWindow>, check_for_new_versions: bool) -> (App, Task<Message>) {
        let mut app = App::empty(
            saved,
            NewVersions::new(Target::current(), check_for_new_versions),
        );
        let task = match setup::start(FirstRun::check(None)) {
            Ok(gamepalate) => {
                let opened = app.opened(gamepalate);
                Task::batch([opened, app.read_archive(Start::Startup)])
            }
            Err(mut setup) => {
                app.theme = theme(setup.first_run().gui_settings().theme);
                let task = setup.begin().map(Message::Setup);
                app.screen = Screen::Setup(setup);
                task
            }
        };

        let clean = match app.new_versions.target() {
            Some(target) => {
                let target = target.clone();
                Task::future(async move { target.clean_up() }).discard()
            }
            None => Task::none(),
        };
        let check = app.check_new_version(Start::Startup);

        (
            app,
            Task::batch([
                task,
                window::latest().map(Message::WindowFound),
                clean,
                check,
            ]),
        )
    }

    /// Without data yet, and with no screen.
    fn empty(saved: Option<SavedWindow>, new_versions: NewVersions) -> App {
        App {
            gamepalate: None,
            screen: Screen::Starting,
            theme: light(),
            window: None,
            maximized: saved.is_some_and(|saved| saved.maximized),
            size: saved_size(saved),
            resized: saved_size(saved),
            scale: 1.0,
            last_bar_press: None,
            refresh: Refresh::Idle,
            pending: None,
            renewal_due: false,
            never_updated: false,
            startup_error: None,
            provisional: false,
            spin: 0.0,
            spinner: None,
            toasts: Toasts::default(),
            new_versions,
            downloaded: None,
            installed: None,
            logo: image::Handle::from_bytes(LOGO_BYTES),
            families_notice: None,
            search: Search::default(),
            account: Account::default(),
            chain: None,
            opening: None,
            parked: None,
            votes_places: votes::Places::default(),
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.handle(message);
        self.hold_trailers();

        task
    }

    /// Only the page in front plays a trailer: the search or a game over it stops it, and so
    /// does setting Discover aside. The videos of an About sheet stop the same way, and play
    /// again once the page is in front.
    fn hold_trailers(&mut self) {
        if let Some(parked) = &mut self.parked {
            parked.stop_trailer();
            parked.cover(true);
        }
        let search_open = self.search.is_open();
        let covered = search_open || self.chain.is_some();
        match &mut self.screen {
            Screen::Discover(screen) => {
                if covered {
                    screen.stop_trailer();
                }
                screen.cover(covered);
            }
            Screen::Refine(screen) => {
                if covered {
                    screen.stop_trailer();
                }
                screen.cover(covered);
            }
            Screen::Votes(screen) => {
                if covered {
                    screen.stop_trailer();
                }
                screen.cover(covered);
            }
            _ => {}
        }
        if let Some(chain) = &mut self.chain {
            chain.cover(search_open);
        }
    }

    fn handle(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Navigate(Page::Settings) if self.page() == Some(Page::Settings) => {
                let back = self.back_page();
                self.leave(back)
            }
            Message::Navigate(page) if self.page() == Some(page) => {
                self.search.close();
                self.account.close();
                self.opening = None;
                self.drop_chain()
            }
            Message::Navigate(page) => self.leave(page),
            // The similar game opens like a game found by name, over the page blurred
            Message::Discover(discover::Message::OpenSimilar(id)) => self.open_over(Over::Game(id)),
            Message::Discover(discover::Message::MoreLike)
            | Message::Refine(refine::Message::MoreLike)
            | Message::Votes(votes::Message::MoreLike) => {
                let id = match &self.screen {
                    Screen::Discover(screen) => screen.more_like(),
                    Screen::Refine(screen) => screen.more_like(),
                    Screen::Votes(screen) => screen.more_like(),
                    _ => None,
                };
                match id {
                    Some(id) => self.open_over(Over::MoreLike(id)),
                    None => Task::none(),
                }
            }
            Message::OpeningShot(id, _) | Message::OpeningBlurred(id, _)
                if self.opening.as_ref().is_none_or(|opening| opening.id != id) =>
            {
                Task::none()
            }
            Message::OpeningShot(id, screenshot) => Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || backdrop::blur(&screenshot, PAGE_TOP))
                        .await
                        .ok()
                        .map(|blurred| blurred.handle)
                },
                move |handle| Message::OpeningBlurred(id, handle),
            ),
            Message::OpeningBlurred(_, handle) => match self.opening.take() {
                Some(opening) => self.start_over(opening.over, handle.filter(|_| !opening.resized)),
                None => Task::none(),
            },
            // A Discover set aside still gets the answers of what it started
            Message::Discover(message) => {
                let discover = match &mut self.screen {
                    Screen::Discover(screen) => Some(screen),
                    _ => self.parked.as_mut(),
                };
                match discover {
                    Some(discover) => discover.update(message).map(Message::Discover),
                    None => Task::none(),
                }
            }
            Message::Refine(message) => {
                if let Screen::Refine(screen) = &mut self.screen {
                    screen.update(message).map(Message::Refine)
                } else {
                    Task::none()
                }
            }
            Message::Votes(message) => {
                if let Screen::Votes(screen) = &mut self.screen {
                    screen.update(message).map(Message::Votes)
                } else {
                    Task::none()
                }
            }
            Message::Library(library::Message::SteamClientAnswered(Ok(()))) => self.reopen(),
            Message::Library(message) => {
                if let Screen::Library(screen) = &mut self.screen {
                    screen.update(message).map(Message::Library)
                } else {
                    Task::none()
                }
            }
            Message::Profile(profile::Message::DiscoverFamily(family)) => {
                let Some(gamepalate) = self.gamepalate.clone() else {
                    return Task::none();
                };
                let (discover, task) = Discover::from_family(&gamepalate, family);
                self.show(Screen::Discover(Box::new(discover)));
                task.map(Message::Discover)
            }
            Message::Profile(profile::Message::OpenInLibrary(id)) => {
                let Some(gamepalate) = self.gamepalate.clone() else {
                    return Task::none();
                };
                let (library, task) = Library::showing(&gamepalate, id);
                self.show(Screen::Library(Box::new(library)));
                task.map(Message::Library)
            }
            Message::Profile(profile::Message::OpenLibrary(filter, sort)) => {
                let Some(gamepalate) = self.gamepalate.clone() else {
                    return Task::none();
                };
                let (library, task) = Library::filtered(&gamepalate, filter, sort);
                self.show(Screen::Library(Box::new(library)));
                task.map(Message::Library)
            }
            Message::Profile(profile::Message::OpenVotes(filter)) => {
                let Some(gamepalate) = self.gamepalate.clone() else {
                    return Task::none();
                };
                let places = self.votes_places();
                let (votes, task) = Votes::filtered(&gamepalate, filter, places);
                self.show(Screen::Votes(Box::new(votes)));
                task.map(Message::Votes)
            }
            Message::Profile(message) => {
                if let Screen::Profile(screen) = &mut self.screen {
                    screen.update(message).map(Message::Profile)
                } else {
                    Task::none()
                }
            }
            Message::Settings(message) => {
                let Screen::Settings(screen) = &mut self.screen else {
                    return if message.changed_data() {
                        self.reopen()
                    } else {
                        Task::none()
                    };
                };
                match screen.update(message) {
                    settings::Action::None => Task::none(),
                    settings::Action::Run(task) => task.map(Message::Settings),
                    settings::Action::Theme(choice) => self.set_theme(choice),
                    settings::Action::Trailers(place) => Task::batch([
                        self.place_trailers(place),
                        self.change_gui_settings(move |settings| settings.trailers = place),
                    ]),
                    settings::Action::Reopen => self.reopen(),
                    settings::Action::RegionChanged => Task::batch([
                        self.reopen(),
                        self.run_refresh(Plan::EVERYTHING, Start::Button),
                    ]),
                    settings::Action::Close(page, saving) => {
                        Task::batch([self.open(page), saving.map(Message::Settings)])
                    }
                    settings::Action::CheckNewVersion => self.check_new_version(Start::Button),
                    settings::Action::InstallNewVersion => self.download_new_version(),
                    settings::Action::CheckAtStartup(check) => {
                        self.new_versions.set_check_at_startup(check);
                        self.change_gui_settings(move |settings| {
                            settings.check_for_new_versions = check;
                        })
                    }
                }
            }
            Message::Reopened(Ok(gamepalate)) => {
                if let Screen::Settings(screen) = &mut self.screen {
                    screen.reopened(&gamepalate);
                }
                let placed = self.new_gamepalate(&gamepalate);
                let account = self.account.load(&gamepalate).map(Message::Account);
                self.gamepalate = Some(gamepalate);
                self.parked = None;
                self.find_pending();
                if matches!(self.screen, Screen::Settings(_)) {
                    return Task::batch([placed, account]);
                }
                match self.page() {
                    Some(page) => Task::batch([self.open(page), placed, account]),
                    None => Task::batch([placed, account]),
                }
            }
            Message::Reopened(Err(error)) => {
                if let Screen::Settings(screen) = &mut self.screen {
                    screen.failed(error);
                }
                Task::none()
            }
            Message::Search(message) => {
                let Some(gamepalate) = &self.gamepalate else {
                    return Task::none();
                };
                if matches!(message, search::Message::Toggle) {
                    self.account.close();
                    self.opening = None;
                }
                match self
                    .search
                    .update(message, gamepalate, self.window, PAGE_TOP)
                {
                    search::Action::Run(task) => task.map(Message::Search),
                    search::Action::Open {
                        id,
                        backdrop,
                        from_browse,
                    } => {
                        let saving = self.save_settings();
                        Task::batch([self.open_game(id, backdrop, from_browse), saving])
                    }
                }
            }
            Message::Account(message) => {
                if matches!(message, account::Message::Toggle) {
                    self.search.close();
                }
                match self.account.update(message) {
                    account::Action::Run(task) => task.map(Message::Account),
                    account::Action::EditSettings if self.page() == Some(Page::Settings) => {
                        Task::none()
                    }
                    account::Action::EditSettings => self.leave(Page::Settings),
                }
            }
            Message::GamePage(step, message) => self.update_game(step, message),
            Message::MoreLike(step, message) => {
                let (Some(chain), Some(gamepalate)) = (&mut self.chain, &self.gamepalate) else {
                    return Task::none();
                };
                match chain.update_list(step, message) {
                    more_like::Action::Run(task) => {
                        task.map(move |message| Message::MoreLike(step, message))
                    }
                    more_like::Action::Open(id) => chain.open_game(gamepalate, id),
                    more_like::Action::Close => self.go_back(),
                }
            }
            Message::Setup(message) => {
                let Screen::Setup(screen) = &mut self.screen else {
                    return Task::none();
                };
                match screen.update(message) {
                    setup::Action::None => Task::none(),
                    setup::Action::Run(task) => task.map(Message::Setup),
                    setup::Action::Open(gamepalate) => {
                        let opened = self.opened(*gamepalate);
                        Task::batch([opened, self.read_archive(Start::Startup)])
                    }
                    setup::Action::Theme(choice) => {
                        self.theme = theme(choice);
                        Task::none()
                    }
                }
            }
            Message::WindowFound(_)
            | Message::Rescaled(_)
            | Message::Window(_)
            | Message::BarPressed
            | Message::Resized(_)
            | Message::Maximized(_) => self.update_frame(message),
            Message::Refresh
            | Message::ArchiveRead(..)
            | Message::Refreshing(_)
            | Message::Entered(_)
            | Message::Refreshed(..)
            | Message::RenewalSkipped
            | Message::RefreshStopped
            | Message::CancelRefresh
            | Message::DismissRefreshError
            | Message::Spin
            | Message::HideToast(_) => self.update_refresh(message),
            Message::HideFamiliesNotice => {
                self.families_notice = None;
                Task::none()
            }
            Message::OpenProfileFromNotice => {
                self.families_notice = None;
                self.update(Message::Navigate(Page::Profile))
            }
            Message::ToggleTheme => self.set_theme(choice(&toggled(&self.theme))),
            Message::NewVersionChecked(_)
            | Message::NewVersionDownloading(_)
            | Message::NewVersionDownloaded(_)
            | Message::InstallNewVersion => self.update_install(message),
        }
    }

    /// Every gallery takes the new place of the trailers at once, Discover set aside too.
    fn place_trailers(&mut self, place: TrailerPlace) -> Task<Message> {
        let parked = self
            .parked
            .as_mut()
            .map(|parked| parked.place_trailers(place).map(Message::Discover));
        let screen = match &mut self.screen {
            Screen::Discover(screen) => Some(screen.place_trailers(place).map(Message::Discover)),
            Screen::Refine(screen) => Some(screen.place_trailers(place).map(Message::Refine)),
            Screen::Votes(screen) => Some(screen.place_trailers(place).map(Message::Votes)),
            _ => None,
        };
        let page = self.chain.as_mut().map(|chain| chain.place_trailers(place));

        Task::batch(parked.into_iter().chain(screen).chain(page))
    }

    fn change_gui_settings(
        &self,
        change: impl FnOnce(&mut GuiSettings) + Send + 'static,
    ) -> Task<Message> {
        if let Some(gamepalate) = &self.gamepalate {
            let gamepalate = Arc::clone(gamepalate);
            Task::future(async move { gamepalate.change_gui_settings(change) }).discard()
        } else if let Screen::Setup(setup) = &self.screen {
            let first_run = setup.first_run().clone();
            Task::future(async move { first_run.change_gui_settings(change) }).discard()
        } else {
            Task::none()
        }
    }

    fn reopen(&mut self) -> Task<Message> {
        let Some(gamepalate) = &self.gamepalate else {
            return Task::none();
        };
        let gamepalate = Arc::clone(gamepalate);

        Task::perform(
            async move {
                let opened = tokio::task::spawn_blocking(move || gamepalate.reopen()).await;
                match opened {
                    Ok(opened) => opened.map(Arc::new).map_err(|error| {
                        format!(
                            "gamepalate could not open the data files: {}",
                            error_chain(&error)
                        )
                    }),
                    Err(error) => Err(format!("gamepalate could not open the data files: {error}")),
                }
            },
            Message::Reopened,
        )
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let search_open = self.search.is_open();
        let account_open = self.account.is_open();
        let on_top = !search_open && !account_open;
        let keys = on_top && self.chain.is_none();
        let screen = match &self.screen {
            Screen::Discover(screen) => screen.subscription(keys).map(Message::Discover),
            Screen::Refine(screen) => screen.subscription(keys).map(Message::Refine),
            Screen::Votes(screen) => screen.subscription(keys).map(Message::Votes),
            Screen::Library(_) => Library::subscription(keys).map(Message::Library),
            Screen::Profile(_) => Profile::subscription(keys).map(Message::Profile),
            Screen::Settings(screen) => screen.subscription(keys).map(Message::Settings),
            Screen::Setup(_) => setup::Setup::subscription().map(Message::Setup),
            Screen::Starting => Subscription::none(),
        };
        let search = self.search.subscription().map(Message::Search);
        let account = self.account.subscription().map(Message::Account);
        let chain = match &self.chain {
            Some(chain) => chain.subscription(on_top),
            None => Subscription::none(),
        };

        let spin = if self.second_part() {
            time::every(SPIN_TICK).map(|_| Message::Spin)
        } else {
            Subscription::none()
        };

        Subscription::batch([
            window::resize_events().map(|(_, size)| Message::Resized(size)),
            window::events().filter_map(rescaled),
            window::close_requests().map(|_| Message::Window(WindowAction::Close)),
            keyboard::listen().filter_map(page_key),
            screen,
            search,
            account,
            chain,
            spin,
        ])
    }

    pub fn view(&self) -> Element<'_, Message> {
        let bar = container(
            row![
                column![
                    container(
                        row![
                            image(self.logo.clone())
                                .width(LOGO_SIZE)
                                .height(LOGO_SIZE)
                                .filter_method(image::FilterMethod::Nearest),
                            text("gamepalate").font(font::BOLD).size(font::BAR_SIZE),
                        ]
                        .spacing(LOGO_SPACING)
                        .align_y(Center)
                    )
                    .height(Fill)
                    .align_y(Center),
                    space().height(UNDERLINE_HEIGHT),
                ]
                .height(Fill),
            ]
            .push(self.gamepalate.is_some().then(|| {
                row![
                    self.tab("Discover", Page::Discover),
                    self.tab("Refine", Page::Refine),
                    self.tab("Votes", Page::Votes),
                    self.tab("Library", Page::Library),
                    self.tab("Profile", Page::Profile),
                ]
                .spacing(24)
                .height(Fill)
            }))
            .push(
                container(self.gamepalate.as_deref().map(|_| {
                    column![
                        container(self.status()).height(Fill).align_y(Center),
                        space().height(UNDERLINE_HEIGHT),
                    ]
                    .height(Fill)
                }))
                .width(Fill)
                .height(Fill)
                .align_x(Right)
                .clip(true),
            )
            .push(
                row![]
                    .push(
                        self.gamepalate
                            .is_some()
                            .then(|| search_button(self.search.is_open())),
                    )
                    .push(self.gamepalate.as_deref().map(|gamepalate| {
                        if let Some(button) = self.ring_button() {
                            return button;
                        }
                        if let Some(button) = self.second_part_button() {
                            return button;
                        }
                        refresh_button(
                            refresh_tooltip(
                                self.pending,
                                self.renewal_due,
                                self.startup_error.as_deref(),
                            ),
                            second_line(self.never_updated, data_times(gamepalate)),
                            refresh_dot(
                                self.pending,
                                self.startup_error.as_deref(),
                                self.never_updated,
                            ),
                        )
                    }))
                    .push(
                        self.gamepalate
                            .is_some()
                            .then(|| account_button(&self.account)),
                    )
                    .push(self.gamepalate.is_some().then(|| {
                        settings_button(
                            self.page() == Some(Page::Settings),
                            self.new_versions.available().is_some(),
                        )
                    }))
                    .push(theme_button(&self.theme))
                    .push(window_button(MINIMIZE, WindowAction::Minimize))
                    .push(window_button(
                        if self.maximized { RESTORE } else { MAXIMIZE },
                        WindowAction::ToggleMaximize,
                    ))
                    .push(window_button(CLOSE, WindowAction::Close))
                    .height(Fill),
            )
            .spacing(24)
            .height(Fill)
            .align_y(Center),
        )
        .padding(padding::left(20))
        .width(Fill)
        .height(BAR_HEIGHT)
        .style(style::top_bar);
        let bar = mouse_area(bar).on_press(Message::BarPressed);

        let content = match &self.screen {
            Screen::Discover(screen) => {
                let notice = self.families_notice.map(families_notice);
                stack![screen.view(self.scale).map(Message::Discover)]
                    .push(notice)
                    .into()
            }
            Screen::Refine(screen) => screen.view(self.scale).map(Message::Refine),
            Screen::Votes(screen) => screen.view(self.scale).map(Message::Votes),
            Screen::Library(screen) => screen.view().map(Message::Library),
            Screen::Setup(screen) => screen.view().map(Message::Setup),
            Screen::Profile(screen) => screen.view().map(Message::Profile),
            Screen::Settings(screen) => screen
                .view(
                    choice(&self.theme),
                    &self.new_versions,
                    matches!(self.refresh, Refresh::Running { .. }),
                )
                .map(Message::Settings),
            Screen::Starting => column![].into(),
        };
        let area = Size::new(self.resized.width, self.resized.height - PAGE_TOP);
        let sheet = self.chain.as_ref().map(|chain| {
            chain.view(
                self.scale,
                area,
                under_name(self.page(), chain.started_in_browse()),
            )
        });
        let content = stack![content]
            .push(sheet)
            .push(
                self.search
                    .view(area)
                    .map(|search| search.map(Message::Search)),
            )
            .push(
                self.account
                    .view(area)
                    .map(|account| account.map(Message::Account)),
            )
            .push(self.toasts.view(Message::HideToast(0)));

        let app = column![
            bar,
            style::separator(),
            smooth(container(content).width(Fill).height(Fill)),
        ];

        if self.maximized {
            app.into()
        } else {
            stack![app, resize_borders()].into()
        }
    }

    pub fn theme(&self) -> Theme {
        self.theme.clone()
    }

    fn opened(&mut self, gamepalate: Gamepalate) -> Task<Message> {
        let gamepalate = Arc::new(gamepalate);
        let pruner = Arc::clone(&gamepalate);
        let prune_images = Task::future(async move { pruner.prune_images() }).discard();
        self.theme = theme(gamepalate.gui_settings().theme);
        let account = self.account.load(&gamepalate).map(Message::Account);
        self.gamepalate = Some(gamepalate);
        self.find_pending();

        let notice = match self
            .gamepalate
            .as_deref()
            .and_then(|gamepalate| gamepalate.created_families())
        {
            Some(created) => {
                let (count, played) = (created.families.families.len(), created.played.clone());
                self.families_notice = Some(count);
                Task::batch([
                    self.change_gui_settings(move |settings| {
                        settings.families_played = Some(played)
                    }),
                    Task::perform(tokio::time::sleep(NOTICE_DURATION), |_| {
                        Message::HideFamiliesNotice
                    }),
                ])
            }
            None => Task::none(),
        };

        Task::batch([self.open(Page::Discover), prune_images, notice, account])
    }

    fn page(&self) -> Option<Page> {
        match &self.screen {
            Screen::Discover(_) => Some(Page::Discover),
            Screen::Refine(_) => Some(Page::Refine),
            Screen::Votes(_) => Some(Page::Votes),
            Screen::Library(_) => Some(Page::Library),
            Screen::Profile(_) => Some(Page::Profile),
            Screen::Settings(_) => Some(Page::Settings),
            Screen::Setup(_) | Screen::Starting => None,
        }
    }

    fn back_page(&self) -> Page {
        match &self.screen {
            Screen::Settings(settings) => settings.back(),
            _ => self.page().unwrap_or(Page::Discover),
        }
    }

    fn leave(&mut self, page: Page) -> Task<Message> {
        self.search.close();
        self.account.close();
        self.chain = None;
        self.opening = None;
        let saving = self.save_settings();

        Task::batch([self.open(page), saving])
    }

    fn save_settings(&mut self) -> Task<Message> {
        match &mut self.screen {
            Screen::Settings(screen) => screen.leave().map(Message::Settings),
            _ => Task::none(),
        }
    }

    fn open(&mut self, page: Page) -> Task<Message> {
        let Some(gamepalate) = self.gamepalate.clone() else {
            return Task::none();
        };

        match page {
            Page::Discover => {
                let (discover, task) = match self.parked.take() {
                    Some(mut discover) => {
                        let task = discover.come_back();
                        (discover, task)
                    }
                    None => {
                        let (discover, task) = Discover::new(&gamepalate);
                        (Box::new(discover), task)
                    }
                };
                self.show(Screen::Discover(discover));
                task.map(Message::Discover)
            }
            Page::Refine => {
                let (refine, task) = Refine::new(&gamepalate);
                self.show(Screen::Refine(Box::new(refine)));
                task.map(Message::Refine)
            }
            Page::Votes => {
                let places = self.votes_places();
                let (votes, task) = Votes::new(&gamepalate, places);
                self.show(Screen::Votes(Box::new(votes)));
                task.map(Message::Votes)
            }
            Page::Library => {
                let (library, task) = Library::new(&gamepalate);
                self.show(Screen::Library(Box::new(library)));
                task.map(Message::Library)
            }
            Page::Profile => {
                let (profile, task) = Profile::new(&gamepalate);
                self.show(Screen::Profile(Box::new(profile)));
                task.map(Message::Profile)
            }
            Page::Settings => {
                let (settings, task) = Settings::new(&gamepalate, self.back_page());
                self.show(Screen::Settings(Box::new(settings)));
                task.map(Message::Settings)
            }
        }
    }

    /// Discover is set aside, not closed, when another page takes its place: coming back to it
    /// shows the same game at once.
    fn show(&mut self, screen: Screen) {
        self.votes_places = self.votes_places();
        let left = std::mem::replace(&mut self.screen, screen);
        if matches!(self.screen, Screen::Discover(_)) {
            self.parked = None;
        } else if let Screen::Discover(mut discover) = left {
            discover.stop_trailer();
            discover.leave();
            self.parked = Some(discover);
        }
    }

    /// The places of Votes, with the selection of the Votes on the screen, if it is there.
    fn votes_places(&self) -> votes::Places {
        match &self.screen {
            Screen::Votes(votes) => votes.places(),
            _ => self.votes_places.clone(),
        }
    }

    /// A game found by name opens over the page, which keeps its state. A game out of the catalog
    /// has no page of its own: it opens where it is. The chain that was there is over, but a game
    /// opened over one that came from Browse goes back to Browse too.
    fn open_game(
        &mut self,
        id: AppId,
        backdrop: Option<image::Handle>,
        from_browse: bool,
    ) -> Task<Message> {
        let Some(gamepalate) = &self.gamepalate else {
            return Task::none();
        };
        let from_browse = from_browse || self.chain.as_ref().is_some_and(Chain::started_in_browse);
        let Some((chain, task)) = Chain::from_game(gamepalate, id, backdrop, from_browse) else {
            self.chain = None;
            return self.show_game(id);
        };
        let refreshed = self.drop_chain();
        self.chain = Some(chain);

        Task::batch([refreshed, task])
    }

    /// `over` opens over the page once its picture is there. Asked twice, it opens once.
    fn open_over(&mut self, over: Over) -> Task<Message> {
        let waiting = self
            .opening
            .as_ref()
            .is_some_and(|opening| opening.over == over);
        if waiting || self.chain.is_some() || self.search.is_open() {
            return Task::none();
        }
        let Some(window) = self.window else {
            return self.start_over(over, None);
        };
        let id = StepId::next();
        self.opening = Some(Opening {
            id,
            over,
            resized: false,
        });

        window::screenshot(window).map(move |shot| Message::OpeningShot(id, shot))
    }

    fn start_over(&mut self, over: Over, backdrop: Option<image::Handle>) -> Task<Message> {
        match over {
            Over::Game(id) => self.open_game(id, backdrop, false),
            Over::MoreLike(id) => {
                let opened = self
                    .gamepalate
                    .as_ref()
                    .and_then(|gamepalate| Chain::from_list(gamepalate, id, backdrop));
                match opened {
                    Some((chain, task)) => {
                        self.chain = Some(chain);
                        task
                    }
                    None => Task::none(),
                }
            }
        }
    }

    /// A change saved by a page that is no longer there still counts: for the lists of the
    /// chain, and for the page under when the chain is over.
    fn update_game(&mut self, step: StepId, message: game_page::Message) -> Task<Message> {
        let message = self.seen_now(message);
        let mut refreshed = Task::none();
        if let game_page::Message::Saved(_, _, Err(error)) = &message
            && !self.shows(step)
        {
            return self.toasts.show(error.clone(), false, Message::HideToast);
        }
        if let game_page::Message::Saved(_, _, Ok(game)) = &message {
            match &mut self.chain {
                Some(chain) => chain.game_changed(game.as_ref()),
                None => refreshed = self.refresh_page(),
            }
            if let Some(game) = game {
                self.changed_in_browse(game);
            }
        }
        let (Some(chain), Some(gamepalate)) = (&mut self.chain, &self.gamepalate) else {
            return refreshed;
        };

        match chain.update_game(step, message) {
            Some(game_page::Action::Run(task)) => {
                task.map(move |message| Message::GamePage(step, message))
            }
            Some(game_page::Action::MoreLike) => chain.open_list(gamepalate),
            Some(game_page::Action::Close) => self.go_back(),
            None => Task::none(),
        }
    }

    /// A change that was being saved while the facade changed comes with the prices and the
    /// Library of the old one: the game is read again from the one of now.
    fn seen_now(&self, message: game_page::Message) -> game_page::Message {
        match (message, &self.gamepalate) {
            (game_page::Message::Saved(text, undo, Ok(Some(game))), Some(gamepalate)) => {
                let now = gamepalate.game_view(game.id).unwrap_or(game);
                game_page::Message::Saved(text, undo, Ok(Some(now)))
            }
            (message, _) => message,
        }
    }

    /// The page of `step` is still on the screen, and says itself what went wrong.
    fn shows(&self, step: StepId) -> bool {
        self.chain.as_ref().is_some_and(|chain| chain.shows(step))
    }

    /// Browse keeps its list under a chain that started from it, and once it is back from one.
    fn changed_in_browse(&mut self, game: &GameView) {
        let under = match &self.chain {
            Some(chain) => chain.started_in_browse(),
            None => self.search.browsing(),
        };
        if let Some(gamepalate) = &self.gamepalate
            && under
        {
            self.search.game_changed(gamepalate, game.id);
        }
    }

    /// One step back in the chain. After the last one Browse opens again, if the chain started
    /// there, in the same update and over the blurred picture the chain was holding: the page
    /// under is never seen sharp in between.
    fn go_back(&mut self) -> Task<Message> {
        let (Some(chain), Some(gamepalate)) = (&mut self.chain, self.gamepalate.clone()) else {
            return Task::none();
        };
        if let Some(task) = chain.back(&gamepalate) {
            return task;
        }
        let (from_browse, backdrop) = (chain.started_in_browse(), chain.backdrop());
        let refreshed = self.drop_chain();
        if !from_browse {
            return refreshed;
        }
        let reopened = self.search.reopen(&gamepalate, backdrop);

        Task::batch([refreshed, reopened.map(Message::Search)])
    }

    /// Whether the facade coming in has another table of playtimes than the one of now.
    fn new_playtimes(&self, gamepalate: &Gamepalate) -> bool {
        self.gamepalate
            .as_ref()
            .is_some_and(|now| !now.same_playtimes(gamepalate))
    }

    /// The page of a game saves on the new facade, and finds its place in Discover again. The
    /// list of Browse is made again the next time it opens.
    fn new_gamepalate(&mut self, gamepalate: &Arc<Gamepalate>) -> Task<Message> {
        let new_playtimes = self.new_playtimes(gamepalate);
        let listed = self
            .search
            .use_gamepalate(gamepalate, new_playtimes)
            .map(Message::Search);
        let placed = match &mut self.chain {
            Some(chain) => chain.use_gamepalate(gamepalate),
            None => Task::none(),
        };
        Task::batch([listed, placed])
    }

    /// The chain is over. If a game changed in any of its steps, the page under is made again.
    fn drop_chain(&mut self) -> Task<Message> {
        match self.chain.take() {
            Some(chain) if chain.changed() => self.refresh_page(),
            _ => Task::none(),
        }
    }

    /// The lists of Refine, Votes, Library and Profile are made when they open. After a change
    /// Refine and Votes make theirs again around the selected game, and the other two open again.
    /// Discover keeps its queue.
    fn refresh_page(&mut self) -> Task<Message> {
        let Some(gamepalate) = &self.gamepalate else {
            return Task::none();
        };
        match &mut self.screen {
            Screen::Refine(screen) => screen.use_gamepalate(gamepalate).map(Message::Refine),
            Screen::Votes(screen) => screen.use_gamepalate(gamepalate).map(Message::Votes),
            Screen::Library(_) => self.open(Page::Library),
            Screen::Profile(_) => self.open(Page::Profile),
            _ => Task::none(),
        }
    }

    fn show_game(&mut self, id: AppId) -> Task<Message> {
        let Some(gamepalate) = self.gamepalate.clone() else {
            return Task::none();
        };
        let (library, task) = Library::showing(&gamepalate, id);
        if library.contains(id) {
            self.show(Screen::Library(Box::new(library)));
            return task.map(Message::Library);
        }
        let places = self.votes_places();
        let (votes, task) = Votes::showing(&gamepalate, id, places);
        self.show(Screen::Votes(Box::new(votes)));
        task.map(Message::Votes)
    }

    pub(crate) fn tab(&self, label: &'static str, page: Page) -> Element<'_, Message> {
        let current = self.page() == Some(page);
        let label = text(label)
            .font(if current { font::BOLD } else { font::REGULAR })
            .size(font::BAR_SIZE);
        let underline = container(space())
            .width(Fill)
            .height(UNDERLINE_HEIGHT)
            .style(if current {
                style::tab_underline
            } else {
                container::transparent
            });

        button(
            column![container(label).height(Fill).align_y(Center), underline]
                .width(Shrink)
                .height(Fill),
        )
        .padding(0)
        .height(Fill)
        .style(style::tab(current))
        .on_press_maybe((!current || self.chain.is_some()).then_some(Message::Navigate(page)))
        .into()
    }
}

/// Where a chain goes back to: Browse for a game picked there, else the page under it.
fn under_name(page: Option<Page>, from_browse: bool) -> &'static str {
    if from_browse {
        "Browse"
    } else {
        page_name(page)
    }
}

/// The page under a chain, for its way back.
fn page_name(page: Option<Page>) -> &'static str {
    match page {
        Some(Page::Discover) | None => "Discover",
        Some(Page::Refine) => "Refine",
        Some(Page::Votes) => "Votes",
        Some(Page::Library) => "Library",
        Some(Page::Profile) => "Profile",
        Some(Page::Settings) => "Settings",
    }
}

fn page_key(event: keyboard::Event) -> Option<Message> {
    let keyboard::Event::KeyPressed { key, modifiers, .. } = event else {
        return None;
    };
    if !modifiers.command() {
        return None;
    }

    match key.as_ref() {
        Key::Character("k" | "K") => Some(Message::Search(search::Message::Toggle)),
        Key::Character("1") => Some(Message::Navigate(Page::Discover)),
        Key::Character("2") => Some(Message::Navigate(Page::Refine)),
        Key::Character("3") => Some(Message::Navigate(Page::Votes)),
        Key::Character("4") => Some(Message::Navigate(Page::Library)),
        Key::Character("5") => Some(Message::Navigate(Page::Profile)),
        _ => None,
    }
}

fn families_notice<'a>(count: usize) -> Element<'a, Message> {
    let close = button(
        text(CLOSE)
            .font(font::ICONS)
            .size(font::icon(9.0) * BAR_ICON_SCALE),
    )
    .padding(0)
    .style(style::toast_link)
    .on_press(Message::HideFamiliesNotice);

    container(
        container(
            row![
                text(format::families_made(count)),
                button(
                    text("Open Profile")
                        .size(font::NOTE_SIZE)
                        .font(font::SEMIBOLD)
                )
                .padding(0)
                .style(style::toast_link)
                .on_press(Message::OpenProfileFromNotice),
                close,
            ]
            .spacing(14)
            .align_y(Center),
        )
        .padding([8, 14])
        .style(style::toast),
    )
    .center_x(Fill)
    .align_bottom(Fill)
    .padding(16)
    .into()
}

fn search_button<'a>(open: bool) -> Element<'a, Message> {
    let button = bar_icon(search::LENS, Some(Message::Search(search::Message::Toggle)));
    let button = if open {
        button.style(style::open_bar_icon)
    } else {
        button
    };
    with_tooltip(button.into(), search::TIP.to_string())
}

/// The picture of the account, or a round person icon while it has none, between ⟳ and Settings.
/// Its tip says who the account is: it gives way to the popup once that is open.
fn account_button<'a>(account: &Account) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match account.avatar() {
        Some(avatar) => image(avatar.clone())
            .width(ACCOUNT_SIZE)
            .height(ACCOUNT_SIZE)
            .content_fit(ContentFit::Cover)
            .border_radius(ACCOUNT_SIZE / 2.0)
            .into(),
        None => icon_text(account::ICON),
    };
    let press = account
        .is_ready()
        .then_some(Message::Account(account::Message::Toggle));
    let button = bar_button(picture, press);
    if account.is_open() {
        return button.style(style::open_bar_icon).into();
    }
    with_tooltip(button.into(), account.tip())
}

fn settings_button<'a>(open: bool, new_version: bool) -> Element<'a, Message> {
    let button = bar_icon(GEAR, Some(Message::Navigate(Page::Settings)));
    let button = if open {
        button.style(style::open_bar_icon)
    } else {
        button
    };
    with_tooltip(
        with_dot(button, new_version),
        settings_tip(open, new_version).to_string(),
    )
}

fn with_dot<'a>(button: button::Button<'a, Message>, dot: bool) -> Element<'a, Message> {
    if !dot {
        return button.into();
    }
    badged(button, style::badge)
}

pub(crate) fn badged<'a>(
    button: button::Button<'a, Message>,
    badge: fn(&Theme) -> container::Style,
) -> Element<'a, Message> {
    stack![
        button,
        container(
            container(space())
                .width(DOT_SIZE)
                .height(DOT_SIZE)
                .style(badge)
        )
        .width(Fill)
        .height(Fill)
        .align_x(Right)
        .align_y(Top)
        .padding(padding::top(11).right(12)),
    ]
    .into()
}

fn settings_tip(open: bool, new_version: bool) -> &'static str {
    match (open, new_version) {
        (true, _) => "Close Settings",
        (false, true) => "Settings · New version available",
        (false, false) => "Settings",
    }
}

pub(crate) fn bar_icon<'a>(icon: char, message: Option<Message>) -> button::Button<'a, Message> {
    bar_button(icon_text(icon), message)
}

fn icon_text<'a>(icon: char) -> Element<'a, Message> {
    text(icon)
        .font(font::ICONS)
        .size(font::icon(14.0) * BAR_ICON_SCALE)
        .into()
}

fn bar_button<'a>(
    content: Element<'a, Message>,
    message: Option<Message>,
) -> button::Button<'a, Message> {
    button(
        container(content)
            .center(Fill)
            .padding(padding::bottom(UNDERLINE_HEIGHT)),
    )
    .width(46)
    .height(Fill)
    .padding(0)
    .style(style::window_button)
    .on_press_maybe(message)
}

fn with_tooltip<'a>(icon: Element<'a, Message>, tip: String) -> Element<'a, Message> {
    tooltip(
        icon,
        container(text(tip).size(font::NOTE_SIZE))
            .padding([6, 10])
            .style(style::popup),
        tooltip::Position::Bottom,
    )
    .into()
}

/// What the design tools read of the app, and the one thing they set.
#[cfg(feature = "studio")]
impl App {
    pub(crate) fn refreshing(&self) -> bool {
        matches!(self.refresh, Refresh::Running { .. })
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn update_paused(&self) -> bool {
        self.pending.is_some() && matches!(self.refresh, Refresh::Idle)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn update_failed(&self) -> bool {
        matches!(self.refresh, Refresh::Failed(_))
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn was_never_updated(&self) -> bool {
        self.never_updated
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_provisional(&self) -> bool {
        self.provisional
    }

    pub(crate) fn new_versions(&self) -> &NewVersions {
        &self.new_versions
    }

    pub(crate) fn set_new_versions(&mut self, new_versions: NewVersions) {
        self.new_versions = new_versions;
    }

    /// Whether a downloaded version waits to be installed, or was.
    #[cfg(test)]
    pub(crate) fn has_downloaded_version(&self) -> bool {
        self.downloaded.is_some() || self.installed.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pressed(character: &str, modifiers: keyboard::Modifiers) -> keyboard::Event {
        let key = Key::Character(character.into());
        keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Unidentified(
                keyboard::key::NativeCode::Unidentified,
            ),
            location: keyboard::Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        }
    }

    #[test]
    fn the_gear_offers_to_close_settings_while_they_are_open() {
        assert_eq!(settings_tip(false, false), "Settings");
        assert_eq!(settings_tip(true, false), "Close Settings");
    }

    #[test]
    fn the_gear_says_when_a_new_version_is_available() {
        assert_eq!(
            settings_tip(false, true),
            "Settings · New version available"
        );
        assert_eq!(settings_tip(true, true), "Close Settings");
    }

    #[test]
    fn ctrl_and_a_number_open_a_tab() {
        let page = |character, modifiers| match page_key(pressed(character, modifiers)) {
            Some(Message::Navigate(page)) => Some(page),
            _ => None,
        };

        assert_eq!(page("1", keyboard::Modifiers::CTRL), Some(Page::Discover));
        assert_eq!(page("2", keyboard::Modifiers::CTRL), Some(Page::Refine));
        assert_eq!(page("3", keyboard::Modifiers::CTRL), Some(Page::Votes));
        assert_eq!(page("4", keyboard::Modifiers::CTRL), Some(Page::Library));
        assert_eq!(page("5", keyboard::Modifiers::CTRL), Some(Page::Profile));
        assert_eq!(page("3", keyboard::Modifiers::empty()), None);
        assert_eq!(page("6", keyboard::Modifiers::CTRL), None);
    }

    #[test]
    fn the_sheet_of_a_game_names_the_page_it_goes_back_to() {
        assert_eq!(page_name(Some(Page::Library)), "Library");
        assert_eq!(page_name(Some(Page::Votes)), "Votes");
        assert_eq!(page_name(Some(Page::Refine)), "Refine");
        assert_eq!(page_name(None), "Discover");
    }

    #[test]
    fn the_sheet_of_a_game_picked_in_browse_goes_back_to_browse() {
        assert_eq!(under_name(Some(Page::Discover), true), "Browse");
        assert_eq!(under_name(Some(Page::Library), true), "Browse");
        assert_eq!(under_name(Some(Page::Discover), false), "Discover");
        assert_eq!(under_name(Some(Page::Votes), false), "Votes");
        assert_eq!(under_name(None, false), "Discover");
    }

    #[test]
    fn ctrl_k_goes_to_the_game_search() {
        assert!(matches!(
            page_key(pressed("k", keyboard::Modifiers::CTRL)),
            Some(Message::Search(search::Message::Toggle))
        ));
        assert!(matches!(
            page_key(pressed(
                "K",
                keyboard::Modifiers::CTRL | keyboard::Modifiers::SHIFT
            )),
            Some(Message::Search(search::Message::Toggle))
        ));
        assert!(page_key(pressed("k", keyboard::Modifiers::empty())).is_none());
    }
}
