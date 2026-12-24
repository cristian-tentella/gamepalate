//! The states that the panel of the design tools opens. A row in `STATES` is all a state needs:
//! the panel and the test read the list.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gamepalate_app::{
    SteamError, Timestamp,
    account::ConnectError,
    catalog_file::CatalogFileError,
    ready::ReadyCheck,
    setup::Part,
    update::{Progress, UpdateError},
};

use crate::{
    app::{self, App},
    progress::update_error_text,
    screen::{
        Screen, Setup,
        setup::{
            KEY_REJECTED, Message, PRIVATE_LIBRARY, Page, Ready, accounts, connect_error_text,
            import_error_text, save_this_pc,
        },
    },
    studio_data::{
        API_KEY, Data, FakeCatalog, STEAM_ID, Unfinished, add_account, add_catalog,
        imported_catalog,
    },
};

pub(crate) struct State {
    pub group: &'static str,
    pub name: &'static str,
    pub how: How,
    pub note: Option<&'static str>,
    pub data: Data,
    /// What the app receives once it is open on `data`, as if it came from the clicks.
    pub steps: fn(&Path) -> Vec<app::Message>,
    pub answers: Answers,
    /// For the test, which opens every state.
    #[cfg_attr(not(test), allow(dead_code))]
    pub arrived: fn(&App) -> bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum How {
    Data,
    Answer,
}

impl How {
    pub fn label(self) -> &'static str {
        match self {
            How::Data => "Dati finti",
            How::Answer => "Dati finti e risposta simulata",
        }
    }
}

/// The work that the tools never do for real: the app waits for its answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Work {
    Connect,
    Download,
    Import,
    Prepare,
}

/// What the app gets back when it starts one of the works.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Answers {
    /// Nothing: the app keeps waiting.
    Never,
    /// These messages at once, and the app stays there.
    Still(Work, fn() -> Vec<Message>),
    /// Each work ends well after a while, up to Discover.
    Path,
}

#[derive(Debug, Clone)]
pub(crate) struct Reply {
    /// The files that the real work writes before it answers.
    pub writes: Option<Writes>,
    pub message: Message,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Writes {
    Account,
    Catalog,
}

impl Writes {
    pub fn write(self, dir: &Path, setup: &Setup) -> anyhow::Result<()> {
        match self {
            Writes::Account => {
                let typed = setup.account.steam_id.trim().parse();
                add_account(dir, typed.map_or(STEAM_ID, gamepalate_app::SteamId))
            }
            Writes::Catalog => add_catalog(dir),
        }
    }
}

const FIRST_RUN: &str = "Primo avvio";
/// The place in `STATES` of the whole setup, which has its own button too.
pub(crate) const WHOLE_SETUP: usize = 0;

const NEW: Unfinished = Unfinished {
    steam_client: Some(1),
    account: false,
    signals: false,
    catalog: FakeCatalog::Missing,
};
const CONNECTED: Unfinished = Unfinished {
    account: true,
    signals: true,
    ..NEW
};
const UNREAD: Unfinished = Unfinished {
    signals: false,
    catalog: FakeCatalog::Whole,
    ..CONNECTED
};

pub(crate) static STATES: &[State] = &[
    State {
        how: How::Answer,
        note: Some("Si percorre fino in fondo e si entra nell'app"),
        answers: Answers::Path,
        ..still(
            "Tutto il percorso, dall'inizio",
            Unfinished {
                steam_client: Some(3),
                ..NEW
            },
            |_| Vec::new(),
            |app| on(app, Page::Welcome),
        )
    },
    still(
        "Benvenuto",
        NEW,
        |_| Vec::new(),
        |app| on(app, Page::Welcome),
    ),
    still(
        "Tema",
        NEW,
        |_| setup([Message::Continue]),
        |app| on(app, Page::Theme),
    ),
    State {
        note: Some("Compare solo se c'è il client Steam"),
        ..still(
            "Questo PC",
            NEW,
            |_| setup([Message::Continue, Message::Continue]),
            |app| on(app, Page::ThisPc),
        )
    },
    still(
        "Account, uno sul PC",
        NEW,
        |dir| setup(to_account(dir)),
        |app| on(app, Page::Account) && app_setup(app).is_some_and(|it| it.accounts.listed()),
    ),
    still(
        "Account, più di uno sul PC",
        Unfinished {
            steam_client: Some(3),
            ..NEW
        },
        |dir| setup(to_account(dir)),
        |app| on(app, Page::Account) && app_setup(app).is_some_and(|it| it.accounts.listed()),
    ),
    still(
        "Account, senza client Steam",
        Unfinished {
            steam_client: None,
            ..NEW
        },
        |_| setup([Message::Continue, Message::Continue]),
        |app| on(app, Page::Account) && app_setup(app).is_some_and(|it| it.accounts.is_empty()),
    ),
    still(
        "Chiave, vuota",
        NEW,
        |dir| setup(to_key(dir)),
        |app| on(app, Page::Key) && app_setup(app).is_some_and(|it| it.account.key.is_empty()),
    ),
    State {
        how: How::Answer,
        ..still(
            "Chiave, verifica in corso",
            NEW,
            |dir| setup(connecting(dir)),
            |app| app_setup(app).is_some_and(|it| it.account.connecting),
        )
    },
    answered(
        "Chiave rifiutata",
        NEW,
        |dir| setup(connecting(dir)),
        Answers::Still(Work::Connect, || refused_key(KEY_REJECTED.to_string())),
        |app| key_error(app) == Some(KEY_REJECTED),
    ),
    answered(
        "Profilo inesistente",
        NEW,
        |dir| {
            let mut steps = to_account(dir);
            steps.extend([
                Message::Accounts(accounts::Message::UseAnother),
                Message::SteamId("https://steamcommunity.com/id/nessuno".to_string()),
                Message::Continue,
                Message::Key(API_KEY.to_string()),
                Message::Connect,
            ]);
            setup(steps)
        },
        Answers::Still(Work::Connect, || refused_key(no_profile())),
        |app| key_error(app) == Some(&no_profile()),
    ),
    answered(
        "Profilo privato",
        NEW,
        |dir| setup(connecting(dir)),
        Answers::Still(Work::Connect, || {
            let hidden = SteamError::LibraryHidden {
                steam_id: STEAM_ID.0,
            };
            refused_key(connect_error_text(&hidden.into()))
        }),
        |app| key_error(app) == Some(PRIVATE_LIBRARY),
    ),
    answered(
        "Steam non risponde",
        NEW,
        |dir| setup(connecting(dir)),
        Answers::Still(Work::Connect, || refused_key(steam_down())),
        |app| key_error(app) == Some(&steam_down()),
    ),
    still(
        "Paese",
        CONNECTED,
        |_| Vec::new(),
        |app| on(app, Page::Region),
    ),
    still(
        "Catalogo, prima di scaricare",
        CONNECTED,
        |_| setup([Message::Continue]),
        |app| on(app, Page::Catalog) && !downloading(app),
    ),
    answered(
        "Catalogo, lista dei giochi in lettura",
        CONNECTED,
        |_| setup([Message::Continue, Message::Download]),
        Answers::Still(Work::Download, || {
            vec![Message::Progress(Progress::ReadingApps {
                read: 90_000,
                first_part: true,
            })]
        }),
        |app| {
            downloading(app)
                && app_setup(app).is_some_and(|it| it.download.tracker.listing().is_some())
        },
    ),
    answered(
        "Catalogo, download a metà",
        CONNECTED,
        |_| setup([Message::Continue, Message::Download]),
        Answers::Still(Work::Download, || {
            vec![Message::Progress(first_part(FIRST_REQUESTS / 2))]
        }),
        |app| {
            downloading(app)
                && app_setup(app)
                    .and_then(|it| it.download.tracker.first_part())
                    .is_some_and(|first| !first.finished())
        },
    ),
    State {
        note: Some("Riaprendo l'app il download riprende da solo"),
        ..answered(
            "Catalogo, download interrotto",
            Unfinished {
                catalog: FakeCatalog::Interrupted,
                ..CONNECTED
            },
            |_| Vec::new(),
            Answers::Still(Work::Download, || {
                vec![Message::Progress(Progress::Resumed {
                    started_at: Timestamp(now().0 - 3_600_000),
                    responses: FIRST_REQUESTS / 2,
                })]
            }),
            |app| {
                downloading(app) && app_setup(app).is_some_and(|it| it.download.tracker.resuming())
            },
        )
    },
    answered(
        "Catalogo, download fallito",
        CONNECTED,
        |_| setup([Message::Continue, Message::Download]),
        Answers::Still(Work::Download, || {
            vec![Message::Downloaded(Err(update_error_text(
                &UpdateError::Stopped {
                    resume_before: Timestamp(now().0 + 24 * 3_600_000),
                    source: SteamError::SteamDown {
                        endpoint: "IStoreBrowseService/GetItems/v1".to_string(),
                        reason: "HTTP 503".to_string(),
                        source: None,
                    },
                },
            )))]
        }),
        |app| !downloading(app) && app_setup(app).is_some_and(|it| it.download.error.is_some()),
    ),
    answered(
        "Catalogo, file trascinato sulla finestra",
        CONNECTED,
        |_| setup([Message::Continue, Message::Hovering(true)]),
        Answers::Never,
        |app| on(app, Page::Catalog) && app_setup(app).is_some_and(|it| it.import.hovering),
    ),
    answered(
        "Catalogo, file importato",
        CONNECTED,
        |dir| {
            let mut steps = vec![Message::Continue];
            steps.extend(imported(dir));
            setup(steps)
        },
        Answers::Never,
        |app| {
            on(app, Page::Catalog)
                && app_setup(app).is_some_and(|it| {
                    matches!(it.import.result, Some(Ok(_))) && it.first_run.catalog == Part::Present
                })
        },
    ),
    answered(
        "Catalogo, file non valido",
        CONNECTED,
        |_| {
            setup([
                Message::Continue,
                Message::Import(PathBuf::from("catalog.sqlite")),
            ])
        },
        Answers::Still(Work::Import, || {
            let error = import_error_text(&CatalogFileError::NotACatalog(None));
            vec![Message::Imported(Err(error))]
        }),
        |app| {
            on(app, Page::Catalog)
                && app_setup(app).is_some_and(|it| matches!(it.import.result, Some(Err(_))))
        },
    ),
    answered(
        "Profilo, preparazione",
        UNREAD,
        |_| setup([Message::Prepare(true)]),
        Answers::Never,
        |app| matches!(ready(app), Some(Ready::Preparing)),
    ),
    answered(
        "Profilo, ore insufficienti",
        UNREAD,
        |_| setup([Message::Prepare(true)]),
        Answers::Still(Work::Prepare, || {
            vec![Message::Prepared(Ok(ReadyCheck {
                games: 412,
                library: 3,
                min_hours: gamepalate_app::Config::default().signals.min_hours,
                empty_profile: true,
            }))]
        }),
        |app| matches!(ready(app), Some(Ready::Empty { .. })),
    ),
    answered(
        "Profilo, preparazione fallita",
        UNREAD,
        |_| setup([Message::Prepare(true)]),
        Answers::Still(Work::Prepare, || {
            let error = SteamError::SteamDown {
                endpoint: "IStoreBrowseService/GetItems/v1".to_string(),
                reason: "HTTP 503".to_string(),
                source: None,
            };
            vec![Message::Prepared(Err(error.to_string()))]
        }),
        |app| matches!(ready(app), Some(Ready::Failed(_))),
    ),
    State {
        note: Some("Il file finto è rotto davvero"),
        ..still(
            "Dati rovinati",
            Unfinished {
                catalog: FakeCatalog::Broken,
                ..CONNECTED
            },
            |_| Vec::new(),
            |app| app_setup(app).is_some_and(|it| matches!(it.first_run.catalog, Part::Invalid(_))),
        )
    },
];

const fn still(
    name: &'static str,
    data: Unfinished,
    steps: fn(&Path) -> Vec<app::Message>,
    arrived: fn(&App) -> bool,
) -> State {
    State {
        group: FIRST_RUN,
        name,
        how: How::Data,
        note: None,
        data: Data::Setup(data),
        steps,
        answers: Answers::Never,
        arrived,
    }
}

const fn answered(
    name: &'static str,
    data: Unfinished,
    steps: fn(&Path) -> Vec<app::Message>,
    answers: Answers,
    arrived: fn(&App) -> bool,
) -> State {
    State {
        how: How::Answer,
        answers,
        ..still(name, data, steps, arrived)
    }
}

fn setup(steps: impl IntoIterator<Item = Message>) -> Vec<app::Message> {
    steps.into_iter().map(app::Message::Setup).collect()
}

fn to_account(dir: &Path) -> Vec<Message> {
    vec![
        Message::Continue,
        Message::Continue,
        Message::ThisPcAccounts(true),
        Message::ThisPcSaved(save_this_pc(dir, true, false)),
    ]
}

fn to_key(dir: &Path) -> Vec<Message> {
    let mut steps = to_account(dir);
    steps.push(Message::Continue);
    steps
}

fn connecting(dir: &Path) -> Vec<Message> {
    let mut steps = to_key(dir);
    steps.extend([Message::Key(API_KEY.to_string()), Message::Connect]);
    steps
}

/// The message of the finished import, once its files are written.
fn imported(dir: &Path) -> Option<Message> {
    let written = add_catalog(dir).and_then(|()| imported_catalog(dir));
    written.ok().map(|catalog| Message::Imported(Ok(catalog)))
}

fn refused_key(error: String) -> Vec<Message> {
    vec![Message::Connected(Err(error))]
}

fn no_profile() -> String {
    connect_error_text(&ConnectError::NoProfile("nessuno".to_string()))
}

fn steam_down() -> String {
    connect_error_text(&ConnectError::SteamDown)
}

const FIRST_REQUESTS: usize = 60;
const FIRST_APPS: usize = 12_000;

fn first_part(done: usize) -> Progress {
    Progress::FirstPart {
        done,
        total: FIRST_REQUESTS,
        apps: FIRST_APPS,
    }
}

fn now() -> Timestamp {
    Timestamp(jiff::Timestamp::now().as_millisecond())
}

/// The replies of the whole setup to one work, each with how long after the start it comes.
pub(crate) fn path_replies(work: Work, dir: &Path) -> Vec<(Duration, Reply)> {
    let at = Duration::from_millis;
    let says = |message| Reply {
        writes: None,
        message,
    };
    match work {
        Work::Connect => vec![(
            at(1200),
            Reply {
                writes: Some(Writes::Account),
                message: Message::Connected(Ok(())),
            },
        )],
        Work::Download => {
            let reading = (1..=4).map(|page| Progress::ReadingApps {
                read: page * 45_000,
                first_part: true,
            });
            let first = (0..=10).map(|part| first_part(part * FIRST_REQUESTS / 10));
            let steps: Vec<Progress> = reading.chain(first).chain([Progress::Writing]).collect();
            let end = at(300 * (steps.len() as u64 + 2));
            (1..)
                .map(|step| at(300 * step))
                .zip(steps.into_iter().map(Message::Progress).map(says))
                .chain([(
                    end,
                    Reply {
                        writes: Some(Writes::Catalog),
                        message: Message::Downloaded(Ok(())),
                    },
                )])
                .collect()
        }
        Work::Import => imported_catalog(dir)
            .map(|catalog| {
                (
                    at(900),
                    Reply {
                        writes: Some(Writes::Catalog),
                        message: Message::Imported(Ok(catalog)),
                    },
                )
            })
            .into_iter()
            .collect(),
        Work::Prepare => vec![(
            at(1500),
            says(Message::Prepared(Ok(ReadyCheck {
                games: 412,
                library: 45,
                min_hours: gamepalate_app::Config::default().signals.min_hours,
                empty_profile: false,
            }))),
        )],
    }
}

pub(crate) fn app_setup(app: &App) -> Option<&Setup> {
    match &app.screen {
        Screen::Setup(setup) => Some(setup),
        _ => None,
    }
}

/// The work that the app is waiting for.
pub(crate) fn work(app: &App) -> Option<Work> {
    let setup = app_setup(app)?;
    if setup.import.running {
        Some(Work::Import)
    } else if setup.account.connecting {
        Some(Work::Connect)
    } else if setup.download.running {
        Some(Work::Download)
    } else {
        matches!(setup.ready, Some(Ready::Preparing)).then_some(Work::Prepare)
    }
}

fn on(app: &App, page: Page) -> bool {
    app_setup(app).is_some_and(|setup| setup.page == page)
}

fn key_error(app: &App) -> Option<&str> {
    let setup = app_setup(app).filter(|setup| setup.page == Page::Key)?;
    setup.account.error.as_deref()
}

fn downloading(app: &App) -> bool {
    on(app, Page::Catalog) && work(app) == Some(Work::Download)
}

fn ready(app: &App) -> Option<&Ready> {
    let setup = app_setup(app).filter(|setup| setup.page == Page::Profile)?;
    setup.ready.as_ref()
}
