//! The design tools: the real app, with a panel on its left that puts it in the state asked for.

use std::{
    borrow::Cow,
    cell::RefCell,
    collections::VecDeque,
    fs::{self, File},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use gamepalate_app::{
    SteamError, ThemeChoice,
    studio::{Network, network, pictures_folder, set_network},
};
use iced::{
    Border, Center, Element, Event, Fill, Font, Pixels, Rectangle, Settings, Size, Subscription,
    Task, Theme,
    advanced::subscription::{self as recipes, EventStream, Hasher, Recipe},
    border, event,
    futures::{StreamExt, future, stream::BoxStream},
    keyboard::{self, Key, key::Named},
    mouse, padding,
    theme::palette,
    time,
    widget::{
        button, column, container, image as image_widget, keyed_column, opaque, operation, row,
        scrollable, space, stack, text, text_input,
    },
    window::{self, Screenshot},
};

use crate::{
    app::{self, App, Start, theme::choice, window_settings},
    font,
    screen::{Screen, library, settings, setup, take_opened},
    studio_data::{Data, FULL, Session},
    studio_gallery::{self, Gallery, Seen, found_pieces, found_seen},
    studio_pictures::{Album, Next, Request},
    studio_states::{Answers, Reply, STATES, State, Step, WHOLE_SETUP, Work, path_replies, works},
    style,
};

const PANEL_WIDTH: f32 = 280.0;
const SEARCH: &str = "studio-search";
const NOTICE_DURATION: Duration = Duration::from_secs(6);
/// Enough for a page to be drawn, and for the pictures already on the disk.
const LOOK: Duration = Duration::from_millis(600);
/// How often the album looks at the state it is waiting for.
const ALBUM_TICK: Duration = Duration::from_millis(100);
const LABEL_WIDTH: f32 = 44.0;
const ABOUT_HEIGHT: f32 = 112.0;
const NORMAL_USE: &str = "Uso normale";
const REAL_DATA: Data = Data::Ready(&FULL);

/// Whether the panel takes its part of the window, for the pictures of the page to leave it out.
static PANEL_SHOWN: AtomicBool = AtomicBool::new(false);

pub(crate) struct Studio {
    session: Rc<RefCell<Session>>,
    folder: PathBuf,
    app: App,
    /// Every app has its own, so that what an app before this one started is told apart.
    number: u64,
    state: Option<usize>,
    /// The steps of the state that are still to take.
    pending: VecDeque<Step>,
    /// The page stays on the screen for a moment before the next step.
    looking: bool,
    /// The state is taking its steps, which are not clicks of who uses the tools.
    opening: bool,
    search: String,
    typing: Arc<AtomicBool>,
    shown: bool,
    /// The gallery, while it is in the place of the app.
    gallery: Option<Box<Gallery>>,
    window: Option<window::Id>,
    size: Size,
    notice: Option<(u64, String)>,
    notices: u64,
    /// The updates simulated step by step: the steps of one before the last are dropped.
    updates: u64,
    /// The pictures asked for on the command line: there is no panel then.
    album: Option<Album>,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    App(u64, app::Message),
    /// With the number of the update it is a step of.
    Reply(u64, Option<u64>, Reply),
    /// The page of the app with that number has been on the screen long enough.
    Looked(u64),
    Network(Network),
    Search(String),
    LookAtSearch,
    Typing(bool),
    Theme(ThemeChoice),
    Open(usize),
    UseNormally,
    TogglePanel,
    SavePicture,
    Pictured(Screenshot),
    PictureSaved(Result<(), String>),
    HideNotice(u64),
    AlbumTick,
    /// Puts the gallery in the place of the app, or the app back.
    Components(bool),
    Reveal(&'static str),
    Show(&'static Seen),
    Allocated(Option<image_widget::Allocation>),
    /// A press on a piece of the gallery, which does nothing.
    Inert,
}

/// Opens the tools instead of the app, until the window closes. The session outlives the app,
/// whose files are in it. With `pictures` it takes those and closes by itself.
pub(crate) fn run(session: Session, pictures: Option<Request>) -> anyhow::Result<()> {
    if style::picks_tiny_skia(std::env::var("ICED_BACKEND").ok().as_deref()) {
        style::drop_shadows();
    }
    let session = Rc::new(RefCell::new(session));
    // The first folder is written here, where an error can still stop the program
    let folder = session.borrow_mut().open(&REAL_DATA, ThemeChoice::Light)?;
    let opened = Rc::clone(&session);
    let asked = pictures.as_ref().map_or(0, |request| request.shots.len());
    let (album, outcome) = pictures.map(Album::new).transpose()?.unzip();
    let window = window(album.as_ref().map(Album::size));
    let album = RefCell::new(album);

    iced::application(
        move || Studio::new(Rc::clone(&opened), folder.clone(), album.take()),
        Studio::update,
        Studio::view,
    )
    .title("gamepalate · Strumenti")
    .theme(Studio::theme)
    .subscription(Studio::subscription)
    .window(window)
    .settings(Settings {
        fonts: vec![
            font::REGULAR_BYTES.into(),
            font::SEMIBOLD_BYTES.into(),
            font::BOLD_BYTES.into(),
            font::ICONS_BYTES.into(),
        ],
        default_font: font::REGULAR,
        default_text_size: Pixels(14.0),
        ..Settings::default()
    })
    .run()
    .inspect_err(|error| tracing::error!("the window stopped: {error}"))?;

    match outcome {
        Some(outcome) => outcome.borrow().report(asked),
        None => Ok(()),
    }
}

/// The window of the app: of the size of the pictures, or wider by the panel.
fn window(pictures: Option<Size>) -> window::Settings {
    let app = window_settings(None);
    if let Some(size) = pictures {
        return window::Settings { size, ..app };
    }
    let wider = |size: Size| Size::new(size.width + PANEL_WIDTH, size.height);

    window::Settings {
        size: wider(app.size),
        min_size: app.min_size.map(wider),
        ..app
    }
}

impl Studio {
    fn new(
        session: Rc<RefCell<Session>>,
        folder: PathBuf,
        album: Option<Album>,
    ) -> (Studio, Task<Message>) {
        let (app, task) = App::new(None, false);
        let mut studio = Studio {
            session,
            folder,
            app,
            number: 0,
            state: None,
            pending: VecDeque::new(),
            looking: false,
            opening: false,
            search: String::new(),
            typing: Arc::new(AtomicBool::new(album.is_some())),
            shown: album.is_none(),
            gallery: None,
            window: None,
            size: window(album.as_ref().map(Album::size)).size,
            notice: None,
            notices: 0,
            updates: 0,
            album,
        };
        PANEL_SHOWN.store(studio.shown, Ordering::Relaxed);
        let task = studio.numbered(task);
        let started = studio.app_started();
        let measured = window::latest()
            .and_then(window::size)
            .map(|size| Message::App(0, app::Message::Resized(size)));

        (studio, Task::batch([task, started, measured]))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::App(number, _) | Message::Reply(number, ..) | Message::Looked(number)
                if number != self.number =>
            {
                Task::none()
            }
            Message::App(_, message) => self.heard(message),
            // An update paused or started again takes no more steps of before
            Message::Reply(_, Some(update), _)
                if update != self.updates || !self.app.refreshing() =>
            {
                Task::none()
            }
            Message::Reply(_, _, reply) => self.reply(reply),
            Message::Looked(_) => {
                self.looking = false;
                self.go_on()
            }
            Message::Network(chosen) => {
                set_network(chosen);
                self.open(self.state)
            }
            Message::Search(search) => {
                self.search = search;
                self.typing.store(true, Ordering::Relaxed);
                Task::none()
            }
            Message::LookAtSearch if self.shown => {
                operation::is_focused(SEARCH).map(Message::Typing)
            }
            Message::LookAtSearch => Task::none(),
            Message::Typing(typing) => {
                self.deafen(typing);
                Task::none()
            }
            Message::Theme(choice) => self.set_theme(choice),
            Message::Open(state) => {
                self.gallery = None;
                self.deafen(false);
                self.open(Some(state))
            }
            Message::UseNormally => self.open(None),
            Message::Components(shown) => self.show_components(shown),
            Message::Reveal(name) => studio_gallery::reveal(name),
            Message::Show(seen) => {
                self.search.clear();
                match studio_gallery::state_of(seen) {
                    Some(state) => self.update(Message::Open(state)),
                    None => Task::none(),
                }
            }
            Message::Allocated(allocation) => {
                if let Some(gallery) = &mut self.gallery {
                    gallery.allocated(allocation);
                }
                Task::none()
            }
            Message::Inert => Task::none(),
            Message::TogglePanel => self.toggle_panel(),
            Message::SavePicture => match self.window {
                Some(window) => window::screenshot(window).map(Message::Pictured),
                None => Task::none(),
            },
            Message::AlbumTick => self.album_tick(),
            Message::Pictured(screenshot) if self.album.is_some() => {
                if let Some(album) = &mut self.album {
                    album.pictured(&screenshot);
                }
                Task::none()
            }
            Message::Pictured(screenshot) => {
                let name = match self.gallery {
                    Some(_) => "componenti".to_string(),
                    None => picture_name(self.state(), choice(&self.app.theme())),
                };
                Task::perform(
                    async move {
                        let saved = tokio::task::spawn_blocking(move || {
                            let folder = pictures_folder().ok_or(ErrorKind::NotFound)?;
                            save_picture(&folder, &name, &without_panel(&screenshot))
                        })
                        .await;
                        match saved {
                            Ok(saved) => saved.map_err(|error| error.to_string()),
                            Err(error) => Err(error.to_string()),
                        }
                    },
                    Message::PictureSaved,
                )
            }
            Message::PictureSaved(Ok(())) => self.notify("Salvato in Immagini\\gamepalate"),
            Message::PictureSaved(Err(error)) => {
                tracing::warn!("could not save the picture: {error}");
                self.notify("Non è stato possibile salvare il PNG")
            }
            Message::HideNotice(id) => {
                if self.notice.as_ref().is_some_and(|(shown, _)| *shown == id) {
                    self.notice = None;
                }
                Task::none()
            }
        }
    }

    fn album_tick(&mut self) -> Task<Message> {
        let arrived = self.pending.is_empty()
            && !self.looking
            && self.state().is_some_and(|state| (state.arrived)(&self.app));
        let (Some(album), Some(window)) = (&mut self.album, self.window) else {
            return Task::none();
        };
        match album.tick(arrived, Instant::now()) {
            Next::Wait => Task::none(),
            Next::Open(shot) => {
                let themed = self.set_theme(shot.theme);
                let before = self.number;
                let opened = self.open(Some(shot.state));
                if self.number == before
                    && let Some(album) = &mut self.album
                {
                    let why = self.notice.as_ref().map_or("", |(_, line)| line);
                    album.skip(why);
                }
                // The view stops the mouse, but not over the menus, which are drawn above it
                let untouched = window::enable_mouse_passthrough(window);
                Task::batch([untouched, themed, opened])
            }
            Next::Take => window::screenshot(window).map(Message::Pictured),
            Next::End => iced::exit(),
        }
    }

    /// The app hears no keys while the search has the focus, behind the gallery, nor in the album.
    fn deafen(&self, typing: bool) {
        let deaf = self.gallery.is_some() || self.album.is_some() || typing && self.shown;
        self.typing.store(deaf, Ordering::Relaxed);
    }

    fn show_components(&mut self, shown: bool) -> Task<Message> {
        if shown == self.gallery.is_some() {
            return Task::none();
        }
        self.search.clear();
        let task = if shown {
            let (gallery, task) = Gallery::new();
            self.gallery = Some(Box::new(gallery));
            task
        } else {
            self.gallery = None;
            Task::none()
        };
        self.deafen(false);

        task
    }

    fn state(&self) -> Option<&'static State> {
        self.state.and_then(|state| STATES.get(state))
    }

    fn numbered(&self, task: Task<app::Message>) -> Task<Message> {
        let number = self.number;
        task.map(move |message| Message::App(number, message))
    }

    /// A new app on new data, in `state` or on Discover. The one before goes away with all that
    /// it started.
    fn open(&mut self, state: Option<usize>) -> Task<Message> {
        let chosen = state.and_then(|state| STATES.get(state));
        let data = chosen.map_or(&REAL_DATA, |state| &state.data);
        let folder = self
            .session
            .borrow_mut()
            .open(data, choice(&self.app.theme()));
        self.folder = match folder {
            Ok(folder) => folder,
            Err(error) => return self.notify(format!("I dati finti non si aprono: {error:#}")),
        };

        self.number += 1;
        self.state = state;
        self.notice = None;
        let (app, task) = App::new(None, false);
        self.app = app;
        self.opening = true;
        self.looking = false;
        self.pending =
            chosen.map_or_else(VecDeque::new, |state| (state.steps)(&self.folder).into());
        let tasks = [self.numbered(task), self.app_started(), self.go_on()];
        self.opening = false;

        Task::batch(tasks)
    }

    /// Takes the steps of the state, up to the one that has to wait for an answer.
    fn go_on(&mut self) -> Task<Message> {
        if self.looking {
            return Task::none();
        }
        let opening = std::mem::replace(&mut self.opening, true);
        let mut tasks = Vec::new();
        while let Some(step) = self.pending.pop_front() {
            match step {
                Step::Send(message) => tasks.push(self.send(message)),
                Step::When(ready) => match ready(&self.app) {
                    Some(message) => tasks.push(self.send(message)),
                    None => {
                        self.pending.push_front(step);
                        break;
                    }
                },
                Step::Seen(ready) if ready(&self.app) => {
                    self.looking = true;
                    let number = self.number;
                    tasks.push(Task::perform(
                        async { tokio::time::sleep(LOOK).await },
                        move |()| Message::Looked(number),
                    ));
                    break;
                }
                Step::Seen(_) => {
                    self.pending.push_front(step);
                    break;
                }
                Step::Do(set) => {
                    let task = set(&mut self.app);
                    tasks.push(self.numbered(task));
                }
            }
        }
        self.opening = opening;

        Task::batch(tasks)
    }

    /// What a new app has to know of a window that was there before it, and the answer to the
    /// work it may have started by itself.
    fn app_started(&mut self) -> Task<Message> {
        let opening = std::mem::replace(&mut self.opening, true);
        let mut tasks = Vec::new();
        if self.window.is_some() {
            tasks.push(self.send(app::Message::WindowFound(self.window)));
        }
        tasks.push(self.send(app::Message::Resized(self.app_size())));
        for work in works(&self.app) {
            tasks.push(self.answer(work));
        }
        self.opening = opening;

        Task::batch(tasks)
    }

    fn heard(&mut self, message: app::Message) -> Task<Message> {
        // Nothing was downloaded, and the tools never install
        if work_refused(&message) || matches!(message, app::Message::InstallNewVersion) {
            return Task::none();
        }
        let message = match self.state().map(|state| state.answers) {
            Some(Answers::Instead(instead)) => match instead(message) {
                Some(message) => message,
                None => return Task::none(),
            },
            _ => message,
        };
        // Who leaves the page no longer waits for the state: a late answer must not move the app
        if matches!(message, app::Message::Navigate(_)) {
            self.pending.clear();
        }
        let off = action_refused(&message);
        let message = self.fitted(message);
        if let app::Message::WindowFound(Some(window)) = message {
            self.window = Some(window);
        }
        // What the app starts while it opens belongs to the state, not to a click
        let starting = matches!(message, app::Message::ArchiveRead(Start::Startup, _));
        let opening = self.opening;
        self.opening |= starting;
        let sent = self.send(message);
        self.opening = opening;
        let task = Task::batch([sent, self.go_on()]);

        if off {
            Task::batch([task, self.notify_off()])
        } else {
            task
        }
    }

    fn send(&mut self, message: app::Message) -> Task<Message> {
        let before = works(&self.app);
        let task = self.app.update(message);
        let mut task = self.numbered(task);

        for started in works(&self.app) {
            if before.contains(&started) {
                continue;
            }
            let simulated = matches!(
                self.state().map(|state| state.answers),
                Some(Answers::Still(work, _)) if work == started
            );
            match started {
                // The real import does not refuse: it would read the file
                Work::Import => task = self.answer(started),
                Work::Connect
                | Work::Download
                | Work::Prepare
                | Work::Update
                | Work::Check
                | Work::NewVersion => {
                    task = Task::batch([task, self.answer(started)]);
                }
                // Out of their state they run as in the app, on the made-up data
                Work::Export | Work::Remake if simulated => task = self.answer(started),
                Work::Export | Work::Remake => {}
            }
        }
        match take_opened() {
            Some(target) => {
                let line = format!("Nell'app vera si aprirebbe {}", target.display());
                Task::batch([task, self.notify(line)])
            }
            None => task,
        }
    }

    fn answer(&mut self, started: Work) -> Task<Message> {
        match self.state().map_or(Answers::Never, |state| state.answers) {
            // Once in its state, ⟳ goes to the end
            Answers::Still(work, messages)
                if work == started && (self.opening || work != Work::Update) =>
            {
                Task::batch(
                    messages()
                        .into_iter()
                        .map(|message| self.send(message))
                        .collect::<Vec<_>>(),
                )
            }
            Answers::Path if started != Work::Check => self.in_time(started),
            _ if self.opening => Task::none(),
            _ => match started {
                Work::Update | Work::NewVersion => self.in_time(started),
                Work::Check => {
                    let failed = Err(SteamError::Studio.to_string());
                    let sent = self.send(app::Message::NewVersionChecked(failed));
                    Task::batch([sent, self.notify_off()])
                }
                _ => self.notify_off(),
            },
        }
    }

    /// The replies to `started` that go well, one after the other.
    fn in_time(&mut self, started: Work) -> Task<Message> {
        let number = self.number;
        let update = (started == Work::Update).then(|| {
            self.updates += 1;
            self.updates
        });
        Task::batch(
            path_replies(started, &self.folder)
                .into_iter()
                .map(|(after, reply)| {
                    Task::perform(async move { tokio::time::sleep(after).await }, move |()| {
                        Message::Reply(number, update, reply.clone())
                    })
                }),
        )
    }

    fn reply(&mut self, reply: Reply) -> Task<Message> {
        if let Some(writes) = reply.writes
            && let Err(error) = writes.write(&self.folder, &self.app)
        {
            return self.notify(format!("I dati finti non si scrivono: {error:#}"));
        }
        self.send(reply.message)
    }

    /// The sizes of the window that the app asks for or is told are of its part only.
    fn fitted(&mut self, message: app::Message) -> app::Message {
        match message {
            app::Message::Resized(size) => {
                self.size = size;
                app::Message::Resized(self.app_size())
            }
            app::Message::Library(library::Message::WindowResized(size)) => {
                app::Message::Library(library::Message::WindowResized(app_size(size, self.shown)))
            }
            message => message,
        }
    }

    fn app_size(&self) -> Size {
        app_size(self.size, self.shown)
    }

    fn toggle_panel(&mut self) -> Task<Message> {
        self.shown = !self.shown;
        PANEL_SHOWN.store(self.shown, Ordering::Relaxed);
        if !self.shown {
            self.deafen(false);
        }
        let size = self.app_size();
        let mut tasks = vec![self.send(app::Message::Resized(size))];
        if matches!(self.app.screen, Screen::Library(_)) {
            let resized = library::Message::WindowResized(size);
            tasks.push(self.send(app::Message::Library(resized)));
        }

        Task::batch(tasks)
    }

    fn set_theme(&mut self, chosen: ThemeChoice) -> Task<Message> {
        // The setup shows the theme on a page of its own, which has to agree
        let page = match self.app.screen {
            Screen::Setup(_) => self.send(app::Message::Setup(setup::Message::Theme(chosen))),
            _ => Task::none(),
        };
        if choice(&self.app.theme()) == chosen {
            return page;
        }
        Task::batch([page, self.send(app::Message::ToggleTheme)])
    }

    fn notify(&mut self, line: impl Into<String>) -> Task<Message> {
        self.notices += 1;
        let id = self.notices;
        self.notice = Some((id, line.into()));

        Task::perform(
            async { tokio::time::sleep(NOTICE_DURATION).await },
            move |()| Message::HideNotice(id),
        )
    }

    fn notify_off(&mut self) -> Task<Message> {
        self.notify(SteamError::Studio.to_string())
    }

    fn theme(&self) -> Theme {
        self.app.theme()
    }

    fn subscription(&self) -> Subscription<Message> {
        let app = without_typing(self.app.subscription(), &self.typing)
            .with(self.number)
            .map(|(number, message)| Message::App(number, message));

        if self.album.is_some() {
            let tick = time::every(ALBUM_TICK).map(|_| Message::AlbumTick);
            return Subscription::batch([app, tick]);
        }
        Subscription::batch([app, event::listen_with(panel_event)])
    }

    fn view(&self) -> Element<'_, Message> {
        let panel: Element<'_, Message> = if self.shown {
            self.panel()
        } else {
            space().into()
        };

        // The key gives every app its own scrolls and fields, and the place in the row keeps
        // them when the panel goes away
        let main: Element<'_, Message> = match &self.gallery {
            Some(gallery) => gallery.view(&self.app),
            None => {
                let number = self.number;
                let app = self
                    .app
                    .view()
                    .map(move |message| Message::App(number, message));
                keyed_column([(number, app)])
                    .width(Fill)
                    .height(Fill)
                    .into()
            }
        };
        if self.album.is_some() {
            // A click of who is at the computer would change the state in the picture
            return stack![main, opaque(space().width(Fill).height(Fill))].into();
        }
        row![panel, main].into()
    }

    fn panel(&self) -> Element<'_, Message> {
        let current = choice(&self.app.theme());
        let components = self.gallery.is_some();
        let placeholder = if components {
            "Cerca un componente"
        } else {
            "Cerca uno stato"
        };
        let tabs = container(row![
            tab_segment("Stati", false, components),
            tab_segment("Componenti", true, components),
        ])
        .padding(1)
        .style(style::vote_group);
        let search = text_input(placeholder, &self.search)
            .id(SEARCH)
            .on_input(Message::Search)
            .style(style::field)
            .padding(8)
            .size(font::NOTE_SIZE);
        let settings = column![
            row![
                label("Tema").width(LABEL_WIDTH),
                container(row![
                    theme_segment("Chiaro", ThemeChoice::Light, current),
                    theme_segment("Scuro", ThemeChoice::Dark, current),
                ])
                .padding(1)
                .style(style::vote_group),
            ]
            .spacing(8)
            .align_y(Center),
            row![
                label("Rete").width(LABEL_WIDTH),
                container(row![
                    network_segment("Normale", Network::Normal, style::Segment::First),
                    network_segment("Lenta", Network::Slow, style::Segment::Middle),
                    network_segment("Assente", Network::Down, style::Segment::Last),
                ])
                .padding(1)
                .style(style::vote_group),
            ]
            .spacing(8)
            .align_y(Center),
        ]
        .spacing(10);
        // The gallery shows both themes and asks nothing of the network
        let head = column![tabs, search]
            .push((!components).then_some(settings))
            .spacing(10)
            .padding(12);

        let app_actions = (!components).then(|| {
            column![
                action("Usa l'app normalmente", Message::UseNormally),
                action("Ricomincia dal setup", Message::Open(WHOLE_SETUP)),
            ]
            .spacing(6)
        });
        let actions = column![]
            .push(app_actions)
            .push(action("Salva PNG", Message::SavePicture))
            .push(action("Nascondi il pannello (F9)", Message::TogglePanel))
            .spacing(6)
            .padding([10, 12]);
        let list = if components {
            self.components()
        } else {
            self.states()
        };

        row![
            container(
                column![
                    head,
                    scrollable(list).width(Fill).height(Fill),
                    style::separator(),
                    actions,
                    style::separator(),
                    self.about(),
                ]
                .width(Fill)
                .height(Fill)
            )
            .width(Fill)
            .height(Fill)
            .style(style::top_bar),
            container(space())
                .width(1)
                .height(Fill)
                .style(|theme: &Theme| container::Style {
                    background: Some(theme.extended_palette().background.strong.color.into()),
                    ..container::Style::default()
                }),
        ]
        .width(PANEL_WIDTH)
        .into()
    }

    fn states(&self) -> Element<'_, Message> {
        let mut list = column![].width(Fill).padding(padding::bottom(12));
        let mut group = "";
        for (place, state) in found(&self.search) {
            if state.group != group {
                group = state.group;
                list = list.push(
                    container(text(group).font(font::BOLD).size(font::NOTE_SIZE))
                        .padding(padding::all(12).bottom(4)),
                );
            }
            let current = self.state == Some(place);
            list = list.push(
                button(text(state.name).size(font::NOTE_SIZE).font(weight(current)))
                    .width(Fill)
                    .padding(padding::vertical(5).left(20).right(12))
                    .style(state_row(current))
                    .on_press(Message::Open(place)),
            );
        }
        if group.is_empty() {
            list = list.push(container(label("Nessun risultato")).padding(12));
        }

        list.into()
    }

    /// The families of the gallery with their pieces: each scrolls the gallery to itself.
    fn components(&self) -> Element<'_, Message> {
        let mut list = column![].width(Fill).padding(padding::bottom(12));
        let mut family = "";
        let pieces = found_pieces(&self.search)
            .map(|piece| (piece.family, piece.name, Message::Reveal(piece.name)));
        let seen = found_seen(&self.search)
            .map(|seen| (studio_gallery::SEEN, seen.name, Message::Show(seen)));
        for (of, name, message) in pieces.chain(seen) {
            if of != family {
                family = of;
                list = list.push(
                    container(text(family).font(font::BOLD).size(font::NOTE_SIZE))
                        .padding(padding::all(12).bottom(4)),
                );
            }
            list = list.push(
                button(text(name).size(font::NOTE_SIZE))
                    .width(Fill)
                    .padding(padding::vertical(5).left(20).right(12))
                    .style(state_row(false))
                    .on_press(message),
            );
        }
        if family.is_empty() {
            list = list.push(container(label("Nessun risultato")).padding(12));
        }

        list.into()
    }

    /// The state in the app and what of it is made up, or for a while what the last action did.
    fn about(&self) -> Element<'_, Message> {
        let (name, how, more) = match self.state() {
            _ if self.gallery.is_some() => {
                ("Componenti".to_string(), "Chiaro e scuro affiancati", None)
            }
            Some(state) => (
                format!("{} · {}", state.group, state.name),
                state.how.label(),
                state.note,
            ),
            None => (NORMAL_USE.to_string(), "Dati finti", None),
        };

        let name = text(name).font(font::SEMIBOLD).size(font::NOTE_SIZE);
        let about = match &self.notice {
            Some((_, line)) => column![
                name,
                text(line)
                    .size(font::NOTE_SIZE)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .style(style::accent),
            ],
            None => column![name, label(how)].push(more.map(label)),
        };

        // Always as tall, so that the buttons above stay where they are
        about
            .spacing(4)
            .padding([10, 12])
            .width(Fill)
            .height(ABOUT_HEIGHT)
            .into()
    }
}

fn label<'a>(line: &'a str) -> text::Text<'a> {
    text(line).size(font::NOTE_SIZE).style(style::muted)
}

fn weight(current: bool) -> Font {
    if current {
        font::SEMIBOLD
    } else {
        font::REGULAR
    }
}

fn theme_segment<'a>(
    name: &'a str,
    choice: ThemeChoice,
    current: ThemeChoice,
) -> Element<'a, Message> {
    let place = match choice {
        ThemeChoice::Light => style::Segment::First,
        ThemeChoice::Dark => style::Segment::Last,
    };
    button(
        text(name)
            .size(font::NOTE_SIZE)
            .font(weight(choice == current))
            .width(Fill)
            .align_x(Center),
    )
    .width(Fill)
    .padding([5, 8])
    .style(style::segment(choice == current, place))
    .on_press(Message::Theme(choice))
    .into()
}

fn tab_segment<'a>(name: &'a str, components: bool, current: bool) -> Element<'a, Message> {
    let place = if components {
        style::Segment::Last
    } else {
        style::Segment::First
    };
    button(
        text(name)
            .size(font::NOTE_SIZE)
            .font(weight(components == current))
            .width(Fill)
            .align_x(Center),
    )
    .width(Fill)
    .padding([5, 8])
    .style(style::segment(components == current, place))
    .on_press(Message::Components(components))
    .into()
}

fn network_segment<'a>(
    name: &'a str,
    choice: Network,
    place: style::Segment,
) -> Element<'a, Message> {
    let current = choice == network();
    button(
        text(name)
            .size(font::NOTE_SIZE)
            .font(weight(current))
            .width(Fill)
            .align_x(Center),
    )
    .width(Fill)
    .padding([5, 4])
    .style(style::segment(current, place))
    .on_press(Message::Network(choice))
    .into()
}

fn action<'a>(name: &'a str, message: Message) -> Element<'a, Message> {
    button(text(name).size(font::NOTE_SIZE))
        .width(Fill)
        .padding([6, 10])
        .style(style::outlined)
        .on_press(message)
        .into()
}

fn state_row(current: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let row = style::list_row(false)(theme, status);
        if !current {
            return row;
        }
        let palette = theme.extended_palette();
        button::Style {
            background: Some(
                palette::mix(
                    palette.background.base.color,
                    palette.primary.base.color,
                    0.18,
                )
                .into(),
            ),
            border: Border {
                radius: border::radius(0),
                ..Border::default()
            },
            ..row
        }
    }
}

/// The commas don't count: a line of `--stati` finds its state.
pub(crate) fn found(search: &str) -> impl Iterator<Item = (usize, &'static State)> {
    let plain = |text: &str| text.replace(',', "").to_lowercase();
    let search = plain(search.trim());
    STATES.iter().enumerate().filter(move |(_, state)| {
        plain(&format!("{} {}", state.group, state.name)).contains(&search)
    })
}

fn app_size(window: Size, panel: bool) -> Size {
    let panel = if panel { PANEL_WIDTH } else { 0.0 };
    Size::new((window.width - panel).max(0.0), window.height)
}

/// The picture of the app alone.
pub(crate) fn without_panel(screenshot: &Screenshot) -> Cow<'_, Screenshot> {
    if PANEL_SHOWN.load(Ordering::Relaxed)
        && let Some(cropped) = crop_left(screenshot, PANEL_WIDTH)
    {
        return Cow::Owned(cropped);
    }
    Cow::Borrowed(screenshot)
}

/// Without `left` logical pixels, or nothing when the picture has no more than those.
fn crop_left(screenshot: &Screenshot, left: f32) -> Option<Screenshot> {
    let x = (left * screenshot.scale_factor).round() as u32;
    screenshot
        .crop(Rectangle {
            x,
            y: 0,
            width: screenshot.size.width.checked_sub(x)?,
            height: screenshot.size.height,
        })
        .ok()
}

pub(crate) fn picture_name(state: Option<&State>, theme: ThemeChoice) -> String {
    let state = state.map_or(NORMAL_USE.to_string(), |state| {
        format!("{} {}", state.group, state.name)
    });
    let theme = match theme {
        ThemeChoice::Light => "chiaro",
        ThemeChoice::Dark => "scuro",
    };
    let words: Vec<String> = format!("{state} {theme}")
        .to_lowercase()
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect();
    words.join("-")
}

/// A file that is there already stays: the new one has a number.
fn save_picture(folder: &Path, name: &str, picture: &Screenshot) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let (mut file, path) = new_file(folder, name)?;

    write_picture(&mut file, picture).inspect_err(|_| {
        let _ = fs::remove_file(path);
    })
}

pub(crate) fn write_picture(file: &mut File, picture: &Screenshot) -> io::Result<()> {
    image::write_buffer_with_format(
        file,
        &picture.rgba,
        picture.size.width,
        picture.size.height,
        image::ExtendedColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(io::Error::other)
}

fn new_file(folder: &Path, name: &str) -> io::Result<(File, PathBuf)> {
    let mut number = 1;
    loop {
        let path = folder.join(match number {
            1 => format!("{name}.png"),
            _ => format!("{name}-{number}.png"),
        });
        match File::create_new(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

fn is_refusal(error: &str) -> bool {
    error.contains(&SteamError::Studio.to_string())
}

/// The refusal of a work of the setup, which gets the answer of the state instead.
fn work_refused(message: &app::Message) -> bool {
    match message {
        app::Message::Setup(
            setup::Message::Connected(Err(error))
            | setup::Message::Downloaded(Err(error))
            | setup::Message::Prepared(Err(error)),
        ) => is_refusal(error),
        _ => false,
    }
}

/// The refusal of an action of the open app, which shows it where it shows its errors.
fn action_refused(message: &app::Message) -> bool {
    match message {
        app::Message::Refreshed(app::Start::Button, Err(error))
        | app::Message::NewVersionChecked(Err(error))
        | app::Message::Settings(settings::Message::Saved(_, Err(error))) => is_refusal(error),
        _ => false,
    }
}

/// F9 works wherever the focus is, and every click or key may move it to the search or away.
fn panel_event(event: Event, _: event::Status, _: window::Id) -> Option<Message> {
    match event {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::F9),
            repeat: false,
            ..
        }) => Some(Message::TogglePanel),
        Event::Keyboard(keyboard::Event::KeyPressed { .. })
        | Event::Mouse(mouse::Event::ButtonPressed(_)) => Some(Message::LookAtSearch),
        _ => None,
    }
}

/// The subscription of the app, deaf to the keyboard while `typing`.
fn without_typing<T: 'static>(
    subscription: Subscription<T>,
    typing: &Arc<AtomicBool>,
) -> Subscription<T> {
    Subscription::batch(
        recipes::into_recipes(subscription)
            .into_iter()
            .map(|recipe| {
                recipes::from_recipe(Deaf {
                    recipe,
                    typing: Arc::clone(typing),
                })
            }),
    )
}

struct Deaf<T> {
    recipe: Box<dyn Recipe<Output = T>>,
    typing: Arc<AtomicBool>,
}

impl<T: 'static> Recipe for Deaf<T> {
    type Output = T;

    fn hash(&self, state: &mut Hasher) {
        self.recipe.hash(state);
    }

    fn stream(self: Box<Self>, input: EventStream) -> BoxStream<'static, T> {
        let typing = self.typing;
        let heard = input.filter(move |event| {
            let key = matches!(
                event,
                recipes::Event::Interaction {
                    event: Event::Keyboard(_),
                    ..
                }
            );
            future::ready(!(key && typing.load(Ordering::Relaxed)))
        });
        self.recipe.stream(Box::pin(heard))
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_app::setup::Part;
    use iced::{
        futures::{executor::block_on, stream},
        widget::image::Handle,
    };

    use super::*;
    use crate::{
        new_version,
        screen::{discover, settings, setup::Page, showcase, take_later},
        studio_data::alone,
        studio_states::{app_setup, invented_details, path_replies, work},
    };

    fn studio() -> Studio {
        let mut session = Session::start().unwrap();
        let folder = session.open(&REAL_DATA, ThemeChoice::Light).unwrap();
        Studio::new(Rc::new(RefCell::new(session)), folder, None).0
    }

    fn place(name: &str) -> usize {
        STATES.iter().position(|state| state.name == name).unwrap()
    }

    fn setup_message(studio: &mut Studio, message: setup::Message) {
        let number = studio.number;
        let _ = studio.update(Message::App(number, app::Message::Setup(message)));
    }

    #[test]
    fn every_state_arrives_in_light_and_dark() {
        if !alone("studio::tests::every_state_arrives_in_light_and_dark") {
            return;
        }
        // Discover and the toasts start a timer
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        let mut studio = studio();
        let mut failed = Vec::new();

        for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
            let _ = studio.update(Message::Theme(theme));
            for (place, state) in STATES.iter().enumerate() {
                open(&mut studio, place);

                if !(state.arrived)(&studio.app) {
                    failed.push(format!("{}, {} ({theme:?})", state.group, state.name));
                }
                assert_eq!(choice(&studio.app.theme()), theme, "{}", state.name);
                assert_eq!(studio.notice, None, "{}", state.name);
                let _ = studio.view();
            }
        }
        assert!(failed.is_empty(), "{failed:#?}");

        let groups = [
            ("Primo avvio", 26),
            ("Discover", 19),
            ("Refine", 5),
            ("Votes", 8),
            ("Library", 8),
            ("Profile", 7),
            ("Settings", 4),
            ("Sopra le pagine", 11),
            ("Aggiornamento", 8),
            ("Nuova versione", 8),
            ("Contenuti difficili", 8),
        ];
        for (group, states) in groups {
            let found = STATES.iter().filter(|it| it.group == group).count();
            assert_eq!(found, states, "{group}");
        }
        assert_eq!(STATES.len(), 112);
        // The names of the list in the notes
        let names = |group| -> Vec<&str> {
            STATES
                .iter()
                .filter(|it| it.group == group)
                .map(|it| it.name)
                .collect()
        };
        assert_eq!(
            names("Aggiornamento"),
            [
                "Lista in lettura",
                "Al 10%",
                "Al 60%",
                "Scrittura finale",
                "Resto del primo download",
                "In pausa, da riprendere",
                "Fallito",
                "Mai aggiornato",
            ]
        );
        assert_eq!(
            names("Nuova versione"),
            [
                "Controllo in corso",
                "Ultima versione",
                "Controllo fallito",
                "Disponibile",
                "Download al 40%",
                "Installazione",
                "Fallita, file rovinato",
                "Fallita, cartella protetta",
            ]
        );
        assert_eq!(
            names("Contenuti difficili"),
            [
                "Nome lunghissimo",
                "Senza immagini",
                "Senza recensioni",
                "Senza prezzo",
                "Senza trailer",
                "Gratis",
                "Molto scontato",
                "In uscita",
            ]
        );
    }

    /// Opens a state and hands the app what only a window and the network would.
    fn open(studio: &mut Studio, place: usize) {
        take_later();
        let _ = studio.update(Message::Open(place));
        answers_come(studio);

        let shown = match &studio.app.screen {
            Screen::Discover(discover) => discover.showcase.shown,
            _ => None,
        };
        if let Some(id) = shown {
            let details = Ok(Some(Arc::new(invented_details())));
            showcase_message(studio, showcase::Message::DetailsLoaded(id, details));
            answers_come(studio);
            // The screenshot arrives, unless the state says otherwise
            let url = invented_details().store.screenshot_urls[0].clone();
            let picture = Handle::from_rgba(1, 1, vec![0; 4]);
            showcase_message(studio, showcase::Message::ImageLoaded(url, Some(picture)));
            // The picture of the page under a sheet, which there is no window to take
            showcase_message(studio, showcase::Message::WindowFound(None));
        }
    }

    fn answers_come(studio: &mut Studio) {
        loop {
            let answers = take_later();
            if answers.is_empty() && !studio.looking {
                return;
            }
            for answer in answers {
                let _ = studio.update(Message::App(studio.number, answer()));
            }
            if studio.looking {
                let _ = studio.update(Message::Looked(studio.number));
            }
        }
    }

    #[test]
    fn what_opens_over_discover_waits_for_its_page_to_be_seen() {
        if !alone("studio::tests::what_opens_over_discover_waits_for_its_page_to_be_seen") {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        let mut studio = studio();
        take_later();
        let _ = studio.update(Message::Open(place("Ricerca, vuota")));
        assert!(!studio.looking, "Discover has no game yet");

        while !studio.looking {
            for answer in take_later() {
                let _ = studio.update(Message::App(studio.number, answer()));
            }
        }
        assert!(!studio.app.search.is_open());
        // The moment of an app before this one does not count
        let _ = studio.update(Message::Looked(studio.number - 1));
        assert!(!studio.app.search.is_open());

        let _ = studio.update(Message::Looked(studio.number));
        assert!(studio.app.search.is_open());
    }

    fn showcase_message(studio: &mut Studio, message: showcase::Message) {
        let message = app::Message::Discover(discover::Message::Showcase(message));
        let _ = studio.update(Message::App(studio.number, message));
    }

    /// The steps of an update come from tasks too.
    fn update_ends(studio: &mut Studio) {
        let update = Some(studio.updates);
        for (_, reply) in path_replies(Work::Update, &studio.folder) {
            let _ = studio.update(Message::Reply(studio.number, update, reply));
        }
        answers_come(studio);
    }

    fn app_message(studio: &mut Studio, message: app::Message) {
        let _ = studio.update(Message::App(studio.number, message));
        answers_come(studio);
    }

    #[test]
    fn no_state_starts_an_update_or_an_install() {
        if !alone("studio::tests::no_state_starts_an_update_or_an_install") {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        let mut studio = studio();

        for (place, state) in STATES.iter().enumerate() {
            open(&mut studio, place);
            assert!(!studio.app.has_downloaded_version(), "{}", state.name);
        }

        // The app itself gives no task that would run the update or the download
        open(&mut studio, place("Gioco pronto"));
        assert_eq!(studio.app.update(app::Message::Refresh).units(), 0);
        assert!(studio.app.refreshing());

        open(&mut studio, place("Disponibile"));
        let install = app::Message::Settings(settings::Message::Install);
        assert_eq!(studio.app.update(install).units(), 0);
        open(&mut studio, place("Ultima versione"));
        let check = app::Message::Settings(settings::Message::CheckNow);
        assert_eq!(studio.app.update(check).units(), 0);
    }

    #[test]
    fn a_paused_update_starts_again_and_goes_to_the_end() {
        if !alone("studio::tests::a_paused_update_starts_again_and_goes_to_the_end") {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        let mut studio = studio();
        open(&mut studio, place("Al 60%"));
        let archive = studio.folder.join("archive");

        app_message(&mut studio, app::Message::CancelRefresh);
        assert!(!studio.app.refreshing());
        // A step of the update that was paused changes nothing
        let stale = Some(studio.updates);
        let (_, reply) = path_replies(Work::Update, &studio.folder).swap_remove(0);
        let _ = studio.update(Message::Reply(studio.number, stale, reply));
        assert!(!studio.app.refreshing());

        app_message(&mut studio, app::Message::Refresh);
        assert!(studio.app.refreshing());
        update_ends(&mut studio);

        assert!(!studio.app.refreshing() && !studio.app.update_failed());
        assert_eq!(studio.notice, None);
        assert_eq!(fs::read_dir(archive).unwrap().count(), 1);
    }

    #[test]
    fn an_update_that_ends_leaves_nothing_to_resume() {
        if !alone("studio::tests::an_update_that_ends_leaves_nothing_to_resume") {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        let mut studio = studio();

        for name in [
            "In pausa, da riprendere",
            "Resto del primo download",
            "Mai aggiornato",
        ] {
            open(&mut studio, place(name));
            app_message(&mut studio, app::Message::CancelRefresh);
            app_message(&mut studio, app::Message::Refresh);
            assert!(studio.app.refreshing(), "{name}");
            update_ends(&mut studio);

            let app = &studio.app;
            assert!(!app.refreshing() && !app.update_paused(), "{name}");
            assert!(!app.is_provisional() && !app.was_never_updated(), "{name}");
        }
    }

    #[test]
    fn install_downloads_nothing_and_stops_there() {
        if !alone("studio::tests::install_downloads_nothing_and_stops_there") {
            return;
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        let mut studio = studio();
        open(&mut studio, place("Disponibile"));

        app_message(
            &mut studio,
            app::Message::Settings(settings::Message::Install),
        );
        for (_, reply) in path_replies(Work::NewVersion, &studio.folder) {
            let _ = studio.update(Message::Reply(studio.number, None, reply));
        }
        app_message(&mut studio, app::Message::InstallNewVersion);

        assert!(matches!(
            studio.app.new_versions().state(),
            new_version::State::Installing(_)
        ));
        assert!(!studio.app.has_downloaded_version());
    }

    #[test]
    fn another_network_opens_the_state_again() {
        if !alone("studio::tests::another_network_opens_the_state_again") {
            return;
        }
        let mut studio = studio();
        let rejected = place("Chiave rifiutata");
        let _ = studio.update(Message::Open(rejected));
        let before = studio.number;

        for chosen in [Network::Down, Network::Slow, Network::Normal] {
            let _ = studio.update(Message::Network(chosen));
            assert_eq!(network(), chosen);
            assert!((STATES[rejected].arrived)(&studio.app));
            let _ = studio.view();
        }
        assert_eq!(studio.number, before + 3);
    }

    #[test]
    fn the_theme_changes_inside_a_state() {
        if !alone("studio::tests::the_theme_changes_inside_a_state") {
            return;
        }
        let mut studio = studio();
        let rejected = place("Chiave rifiutata");
        let _ = studio.update(Message::Open(rejected));

        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            let _ = studio.update(Message::Theme(theme));
            assert_eq!(choice(&studio.app.theme()), theme);
            assert!((STATES[rejected].arrived)(&studio.app));
        }

        let _ = studio.update(Message::UseNormally);
        assert!(matches!(studio.app.screen, Screen::Discover(_)));
        let _ = studio.update(Message::Theme(ThemeChoice::Dark));
        assert_eq!(choice(&studio.app.theme()), ThemeChoice::Dark);
    }

    /// The replies come from tasks, which only a window runs: here they are handed over.
    fn reply_to_work(studio: &mut Studio) {
        while let Some(started) = work(&studio.app) {
            for (_, reply) in path_replies(started, &studio.folder) {
                let _ = studio.update(Message::Reply(studio.number, None, reply));
            }
            assert_ne!(work(&studio.app), Some(started), "it never ends");
        }
    }

    fn page(studio: &Studio) -> Page {
        app_setup(&studio.app).unwrap().page
    }

    #[test]
    fn the_whole_setup_ends_in_discover() {
        if !alone("studio::tests::the_whole_setup_ends_in_discover") {
            return;
        }
        // Discover starts a timer as soon as it opens
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _runtime = runtime.enter();
        for import in [false, true] {
            let mut studio = studio();
            let _ = studio.update(Message::Open(WHOLE_SETUP));
            assert_eq!(page(&studio), Page::Welcome);
            setup_message(&mut studio, setup::Message::Continue);
            setup_message(&mut studio, setup::Message::Continue);
            assert_eq!(page(&studio), Page::ThisPc);
            setup_message(&mut studio, setup::Message::ThisPcAccounts(true));
            let accounts = setup::save_this_pc(&studio.folder, true, false);
            assert_eq!(accounts.as_ref().map(Vec::len), Ok(3));
            setup_message(&mut studio, setup::Message::ThisPcSaved(accounts));
            assert_eq!(page(&studio), Page::Account);
            setup_message(&mut studio, setup::Message::Continue);
            setup_message(&mut studio, setup::Message::Key("INVENTED".to_string()));
            setup_message(&mut studio, setup::Message::Enter);
            assert_eq!(work(&studio.app), Some(Work::Connect));
            reply_to_work(&mut studio);
            assert_eq!(page(&studio), Page::Region);
            setup_message(&mut studio, setup::Message::Continue);
            assert_eq!(page(&studio), Page::Catalog);

            if import {
                let dropped = setup::Message::Import("D:/not/read.sqlite".into());
                setup_message(&mut studio, dropped);
                reply_to_work(&mut studio);
                let first_run = &app_setup(&studio.app).unwrap().first_run;
                assert_eq!(first_run.catalog, Part::Present);
            }
            setup_message(&mut studio, setup::Message::Enter);
            reply_to_work(&mut studio);

            assert!(matches!(studio.app.screen, Screen::Discover(_)));
            assert_eq!(studio.notice, None);
        }
    }

    #[test]
    fn the_answers_to_an_app_before_this_one_are_dropped() {
        if !alone("studio::tests::the_answers_to_an_app_before_this_one_are_dropped") {
            return;
        }
        let mut studio = studio();
        let checking = place("Chiave, verifica in corso");
        let _ = studio.update(Message::Open(checking));
        let old = studio.number;
        let _ = studio.update(Message::Open(checking));

        let error = setup::Message::Connected(Err("too late".to_string()));
        let late = app::Message::Setup(error.clone());
        let _ = studio.update(Message::App(old, late.clone()));
        let reply = Reply {
            writes: None,
            message: app::Message::Setup(error),
        };
        let _ = studio.update(Message::Reply(old, None, reply));
        assert_eq!(work(&studio.app), Some(Work::Connect));

        let _ = studio.update(Message::App(studio.number, late));
        assert_eq!(work(&studio.app), None);
    }

    #[test]
    fn a_work_out_of_the_state_is_off_and_its_refusal_is_dropped() {
        if !alone("studio::tests::a_work_out_of_the_state_is_off_and_its_refusal_is_dropped") {
            return;
        }
        let mut studio = studio();
        let _ = studio.update(Message::Open(place("Catalogo, prima di scaricare")));

        setup_message(&mut studio, setup::Message::Download);
        let refusal = SteamError::Studio.to_string();
        assert_eq!(studio.notice.as_ref().unwrap().1, refusal);

        setup_message(&mut studio, setup::Message::Downloaded(Err(refusal)));
        assert_eq!(work(&studio.app), Some(Work::Download));

        setup_message(&mut studio, setup::Message::OpenPrivacy);
        let line = &studio.notice.as_ref().unwrap().1;
        assert!(line.starts_with("Nell'app vera si aprirebbe https://"));
    }

    #[test]
    fn the_app_gets_the_sizes_without_the_panel() {
        if !alone("studio::tests::the_app_gets_the_sizes_without_the_panel") {
            return;
        }
        let mut studio = studio();
        let window = Size::new(1600.0, 900.0);
        let resized = |message| match message {
            app::Message::Resized(size)
            | app::Message::Library(library::Message::WindowResized(size)) => size,
            _ => panic!("not a size"),
        };

        let message = studio.fitted(app::Message::Resized(window));
        assert_eq!(resized(message), Size::new(1320.0, 900.0));
        let library = || app::Message::Library(library::Message::WindowResized(window));
        let message = studio.fitted(library());
        assert_eq!(resized(message), Size::new(1320.0, 900.0));

        let _ = studio.update(Message::TogglePanel);
        assert_eq!(studio.app_size(), window);
        let message = studio.fitted(library());
        assert_eq!(resized(message), window);
    }

    #[test]
    fn the_window_leaves_the_app_the_size_it_has_today() {
        let (app, tools) = (window_settings(None), window(None));

        assert_eq!(app_size(tools.size, true), app.size);
        assert_eq!(
            app_size(tools.min_size.unwrap(), true),
            app.min_size.unwrap()
        );
    }

    /// Each pixel has the number of its column.
    fn screenshot(width: u32, height: u32, scale: f32) -> Screenshot {
        let row = (0..width).flat_map(|x| [(x % 256) as u8, (x / 256) as u8, 0, 255]);
        let rgba: Vec<u8> = row
            .clone()
            .cycle()
            .take((width * height * 4) as usize)
            .collect();
        Screenshot::new(rgba, Size::new(width, height), scale)
    }

    #[test]
    fn the_panel_is_cut_from_a_picture_in_physical_pixels() {
        for (scale, left) in [(1.0, 280), (1.25, 350), (1.5, 420)] {
            let cropped = crop_left(&screenshot(1000, 2, scale), PANEL_WIDTH).unwrap();

            assert_eq!(cropped.size, Size::new(1000 - left, 2));
            assert_eq!(cropped.scale_factor, scale);
            let first = u32::from(cropped.rgba[0]) + 256 * u32::from(cropped.rgba[1]);
            assert_eq!(first, left);
        }
        assert!(crop_left(&screenshot(200, 2, 1.0), PANEL_WIDTH).is_none());
    }

    #[test]
    fn the_blurred_page_has_no_panel() {
        PANEL_SHOWN.store(true, Ordering::Relaxed);
        let blurred = app::backdrop::blur(&screenshot(1020, 300, 1.5), 40.0);

        let iced::widget::image::Handle::Rgba { width, height, .. } = blurred.handle else {
            panic!("the blurred picture should be raw pixels");
        };
        assert_eq!((width, height), (600 / 4, 240 / 4));
    }

    fn event(event: Event) -> recipes::Event {
        recipes::Event::Interaction {
            window: window::Id::unique(),
            event,
            status: event::Status::Ignored,
        }
    }

    #[test]
    fn typing_in_the_search_sends_no_keys_to_the_app() {
        let key = Key::Named(Named::Enter);
        let pressed = Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key,
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Enter),
            location: keyboard::Location::Standard,
            modifiers: keyboard::Modifiers::empty(),
            text: None,
            repeat: false,
        });
        let events_of = |typing: bool| -> usize {
            let typing = Arc::new(AtomicBool::new(typing));
            let app = Subscription::batch([
                keyboard::listen().map(|_| ()),
                setup::Setup::subscription().map(|_| ()),
            ]);
            recipes::into_recipes(without_typing(app, &typing))
                .into_iter()
                .map(|recipe| {
                    let events = [
                        event(pressed.clone()),
                        event(Event::Window(window::Event::FilesHoveredLeft)),
                    ];
                    block_on(recipe.stream(Box::pin(stream::iter(events))).count())
                })
                .sum()
        };

        // The key twice and the file, or the file alone
        assert_eq!(events_of(false), 3);
        assert_eq!(events_of(true), 1);
    }

    #[test]
    fn the_search_finds_names_and_groups() {
        assert_eq!(found("").count(), STATES.len());
        assert_eq!(found(" primo AVVIO chiave").count(), 3);
        assert_eq!(found("xyz").count(), 0);
    }

    #[test]
    fn a_picture_has_the_name_of_its_state_and_never_replaces_another() {
        let state = &STATES[place("Chiave, vuota")];
        let name = picture_name(Some(state), ThemeChoice::Dark);
        assert_eq!(name, "primo-avvio-chiave-vuota-scuro");
        assert_eq!(picture_name(None, ThemeChoice::Light), "uso-normale-chiaro");

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("gamepalate");
        for _ in 0..2 {
            save_picture(&folder, &name, &screenshot(30, 20, 1.0)).unwrap();
        }
        let second = image::ImageReader::open(folder.join(format!("{name}-2.png"))).unwrap();
        assert_eq!(second.into_dimensions().unwrap(), (30, 20));
        assert!(folder.join(format!("{name}.png")).is_file());
    }
}
