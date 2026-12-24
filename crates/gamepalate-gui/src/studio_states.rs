//! The states that the panel of the design tools opens. A row in `STATES` is all a state needs:
//! the panel and the test read the list.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gamepalate_app::{
    AppId, GameDetails, RecommendError, RefineMode, Region, SteamAccount, SteamError, Timestamp,
    VotesShow,
    account::ConnectError,
    catalog_file::CatalogFileError,
    discover::{Answer, Empty, ListAnswer, ListState, Side},
    ready::ReadyCheck,
    settings::KeySource,
    setup::Part,
    update::{Progress, UpdateError},
};
use gamepalate_core::{lists::ListId, search::SearchError};
use iced::{Task, widget::operation};

use crate::{
    app::{self, App, account, more_like, refresh::complete_text, search},
    font,
    progress::update_error_text,
    screen::{
        Screen, Setup,
        discover::{self, Discover, filters},
        library::{self, Library},
        list_edit::{self, Edit},
        profile::{self, Profile as ProfilePage, Remake},
        refine::{self, Refine},
        settings::{self, Export, Settings},
        setup::{
            Country, KEY_REJECTED, Message, PRIVATE_LIBRARY, Page, Ready, accounts,
            connect_error_text, import_error_text, save_this_pc,
        },
        showcase::{self, Popup, Showcase, media::Item},
        votes::{self, Votes},
    },
    studio_data::{
        ALL_VOTED, API_KEY, Data, EMPTY, FULL, FakeCatalog, NO_FAMILIES, NO_UPCOMING,
        NOTHING_SAVED, Profile, SCARCE, STEAM_ID, UNASKED, Unfinished, add_account, add_catalog,
        imported_catalog,
    },
};

pub(crate) struct State {
    pub group: &'static str,
    pub name: &'static str,
    pub how: How,
    pub note: Option<&'static str>,
    pub data: Data,
    /// What the app gets once it is open on `data`, in this order.
    pub steps: fn(&Path) -> Vec<Step>,
    pub answers: Answers,
    /// For the test, which opens every state.
    #[cfg_attr(not(test), allow(dead_code))]
    pub arrived: fn(&App) -> bool,
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Step {
    /// A message, as if it came from a click.
    Send(app::Message),
    /// A message that waits until the app has had the answers it needs.
    When(fn(&App) -> Option<app::Message>),
    /// What no message does: the toast set by hand, or a page scrolled down.
    Do(fn(&mut App) -> Task<app::Message>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum How {
    Data,
    Answer,
    Hand,
}

impl How {
    pub fn label(self) -> &'static str {
        match self {
            How::Data => "Dati finti",
            How::Answer => "Dati finti e risposta simulata",
            How::Hand => "Impostato a mano",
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
    Export,
    Remake,
}

/// What the app gets back when it starts one of the works.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Answers {
    /// Nothing: the app keeps waiting.
    Never,
    /// These messages at once, and the app stays there.
    Still(Work, fn() -> Vec<app::Message>),
    /// Each work ends well after a while, up to Discover.
    Path,
    /// Each answer of a task goes through this, which may change it or keep it from the app.
    Instead(fn(app::Message) -> Option<app::Message>),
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
            answer([Message::Progress(Progress::ReadingApps {
                read: 90_000,
                first_part: true,
            })])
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
            answer([Message::Progress(first_part(FIRST_REQUESTS / 2))])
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
                answer([Message::Progress(Progress::Resumed {
                    started_at: Timestamp(now().0 - 3_600_000),
                    responses: FIRST_REQUESTS / 2,
                })])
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
            answer([Message::Downloaded(Err(update_error_text(
                &UpdateError::Stopped {
                    resume_before: Timestamp(now().0 + 24 * 3_600_000),
                    source: SteamError::SteamDown {
                        endpoint: "IStoreBrowseService/GetItems/v1".to_string(),
                        reason: "HTTP 503".to_string(),
                        source: None,
                    },
                },
            )))])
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
            answer([Message::Imported(Err(error))])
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
            answer([Message::Prepared(Ok(ReadyCheck {
                games: 412,
                library: 3,
                min_hours: gamepalate_app::Config::default().signals.min_hours,
                empty_profile: true,
            }))])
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
            answer([Message::Prepared(Err(error.to_string()))])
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
    on_data(
        "Discover",
        "Gioco pronto",
        &FULL,
        |_| Vec::new(),
        |app| {
            discover(app)
                .is_some_and(|it| it.model.side() == Side::Released && it.model.current().is_some())
        },
    ),
    State {
        how: How::Answer,
        answers: Answers::Instead(search_unanswered),
        ..on_data(
            "Discover",
            "Caricamento",
            &FULL,
            |_| Vec::new(),
            |app| {
                discover(app)
                    .is_some_and(|it| matches!(it.model.released().state(), ListState::Loading))
            },
        )
    },
    on_data(
        "Discover",
        "Puntata",
        &FULL,
        |_| {
            filtered(vec![
                filters::Message::OnlyBets(true),
                filters::Message::Done,
            ])
        },
        |app| {
            discover(app).is_some_and(|it| {
                !it.panel_open && it.model.current().is_some_and(|game| game.bet())
            })
        },
    ),
    on_data(
        "Discover",
        "Vuoto per un filtro",
        &FULL,
        |_| min_reviews("10000000"),
        |app| {
            discover(app).is_some_and(|it| {
                it.model.current().is_none()
                    && it.model.released().options().filters.min_reviews == Some(10_000_000)
                    && matches!(it.model.empty(), Empty::Released { .. })
            })
        },
    ),
    on_data(
        "Discover",
        "Giochi quasi finiti",
        &FULL,
        |_| min_reviews("100000"),
        |app| {
            // The notice takes the place of the game
            discover(app).is_some_and(|it| it.model.running_low().is_some_and(|low| low.left > 0))
        },
    ),
    on_data(
        "Discover",
        "Catalogo esaurito",
        &ALL_VOTED,
        |_| Vec::new(),
        |app| {
            discover(app).is_some_and(|it| {
                it.model.current().is_none()
                    && it.model.released().options().filters.min_reviews.is_none()
                    && it.model.running_low().is_some_and(|low| low.left == 0)
            })
        },
    ),
    State {
        how: How::Answer,
        answers: Answers::Instead(search_failed),
        ..on_data(
            "Discover",
            "Errore",
            &FULL,
            |_| Vec::new(),
            |app| {
                discover(app)
                    .is_some_and(|it| matches!(it.model.released().state(), ListState::Failed(_)))
            },
        )
    },
    on_data(
        "Discover",
        "In arrivo, gioco pronto",
        &FULL,
        |_| upcoming(),
        |app| {
            discover(app)
                .is_some_and(|it| it.model.side() == Side::Upcoming && it.model.current().is_some())
        },
    ),
    on_data(
        "Discover",
        "In arrivo, nessun gioco nel catalogo",
        &NO_UPCOMING,
        |_| upcoming(),
        |app| {
            discover(app).is_some_and(|it| {
                it.model.current().is_none() && matches!(it.model.empty(), Empty::NoUpcomingGames)
            })
        },
    ),
    on_data(
        "Discover",
        "In arrivo, vuoto per un filtro",
        &FULL,
        |_| {
            let mut steps = upcoming();
            steps.push(Step::When(|app| {
                on_game(app, discover::Message::ToggleFilters)
            }));
            // No game has them all
            let tags = ["Racing", "Visual Novel", "Farming Sim"];
            steps.extend(tags.map(|tag| filter(filters::Message::AddTag(tag.to_string()))));
            steps.push(filter(filters::Message::Done));
            steps
        },
        |app| {
            discover(app).is_some_and(|it| {
                it.model.current().is_none()
                    && matches!(it.model.empty(), Empty::NoUpcomingMatch { .. })
            })
        },
    ),
    on_data(
        "Discover",
        "Filtri aperti",
        &FULL,
        |_| filtered(Vec::new()),
        |app| discover(app).is_some_and(|it| it.panel_open && it.model.current().is_some()),
    ),
    on_data(
        "Discover",
        "Menu di Save aperto",
        &FULL,
        |_| vec![Step::When(|app| on_game(app, discover::Message::Save))],
        |app| discover(app).is_some_and(|it| it.save_menu.is_open()),
    ),
    on_data(
        "Discover",
        "Menu di Note aperto",
        &FULL,
        |_| vec![Step::When(|app| on_game(app, discover::Message::Note))],
        |app| discover(app).is_some_and(|it| it.note_menu.is_open()),
    ),
    State {
        note: Some("I testi arrivano dallo store"),
        ..on_data(
            "Discover",
            "Foglio Description",
            &FULL,
            |_| {
                vec![Step::When(|app| {
                    on_gallery(app, showcase::Message::ToggleAbout)
                })]
            },
            |app| sheet(app) == Some(Popup::About),
        )
    },
    State {
        note: Some("Le recensioni arrivano dallo store"),
        ..on_data(
            "Discover",
            "Foglio Reviews",
            &FULL,
            |_| {
                vec![Step::When(|app| {
                    on_gallery(app, showcase::Message::ToggleReviews)
                })]
            },
            |app| sheet(app) == Some(Popup::Reviews),
        )
    },
    on_data(
        "Discover",
        "Foglio Tags",
        &FULL,
        |_| {
            vec![Step::When(|app| {
                on_gallery(app, showcase::Message::ToggleTags)
            })]
        },
        |app| sheet(app) == Some(Popup::Tags),
    ),
    State {
        note: Some("I dati arrivano dallo store"),
        ..on_data(
            "Discover",
            "Foglio Features",
            &FULL,
            |_| {
                vec![Step::When(|app| {
                    details(app)?;
                    on_gallery(app, showcase::Message::ToggleFeatureSheet)
                })]
            },
            |app| sheet(app) == Some(Popup::Features) && details(app).is_some(),
        )
    },
    State {
        note: Some("La schermata arriva dallo store"),
        ..on_data(
            "Discover",
            "Immagine ingrandita",
            &FULL,
            |_| {
                vec![
                    // The trailers come first in the gallery
                    Step::When(|app| {
                        let first = details(app)?.store.trailers.len();
                        on_gallery(app, showcase::Message::ShowScreenshot(first))
                    }),
                    Step::When(|app| {
                        gallery(app)?.current_screenshot()?;
                        on_gallery(app, showcase::Message::Zoom)
                    }),
                ]
            },
            |app| gallery(app).is_some_and(|it| it.is_open() && !it.is_popup_open()),
        )
    },
    State {
        note: Some("Arriva dallo store. Muto finché non accende l'audio"),
        ..on_data(
            "Discover",
            "Trailer in riproduzione",
            &FULL,
            |_| Vec::new(),
            |app| {
                gallery(app).is_some_and(|it| {
                    !it.is_open() && matches!(it.current_item(), Some(Item::Trailer(_)))
                })
            },
        )
    },
    on_data(
        "Refine",
        "Play, molti giochi",
        &FULL,
        |_| vec![go(app::Page::Refine)],
        |app| {
            refine(app).is_some_and(|it| it.mode == RefineMode::Play && it.list.lines().len() >= 10)
        },
    ),
    on_data(
        "Refine",
        "Buy, molti giochi",
        &FULL,
        |_| {
            vec![
                go(app::Page::Refine),
                Step::Send(app::Message::Refine(refine::Message::Mode(RefineMode::Buy))),
            ]
        },
        |app| {
            refine(app).is_some_and(|it| it.mode == RefineMode::Buy && it.list.lines().len() >= 10)
        },
    ),
    on_data(
        "Refine",
        "Pochi giochi",
        &SCARCE,
        |_| vec![go(app::Page::Refine)],
        |app| refine(app).is_some_and(|it| (1..=6).contains(&it.list.lines().len())),
    ),
    on_data(
        "Refine",
        "Vuoto",
        &EMPTY,
        |_| vec![go(app::Page::Refine)],
        |app| refine(app).is_some_and(|it| it.list.lines().is_empty()),
    ),
    on_data(
        "Refine",
        "Filtri aperti",
        &FULL,
        |_| {
            vec![
                go(app::Page::Refine),
                Step::Send(app::Message::Refine(refine::Message::ToggleFilters)),
            ]
        },
        |app| refine(app).is_some_and(|it| it.panel_open),
    ),
    on_data(
        "Votes",
        "Molti voti",
        &FULL,
        |_| vec![go(app::Page::Votes)],
        |app| votes(app).is_some_and(|it| it.shown.games.len() >= 10),
    ),
    on_data(
        "Votes",
        "Pochi voti",
        &SCARCE,
        |_| vec![go(app::Page::Votes)],
        |app| votes(app).is_some_and(|it| (1..=3).contains(&it.shown.games.len())),
    ),
    on_data(
        "Votes",
        "Nessun voto",
        &EMPTY,
        |_| vec![go(app::Page::Votes)],
        |app| votes(app).is_some_and(|it| it.shown.games.is_empty() && it.shown.empty.is_some()),
    ),
    on_data(
        "Votes",
        "Ricerca senza risultati",
        &FULL,
        |_| {
            vec![
                go(app::Page::Votes),
                on_votes(votes::Message::Search(NOTHING.to_string())),
            ]
        },
        |app| votes(app).is_some_and(|it| it.search == NOTHING && it.shown.games.is_empty()),
    ),
    on_data(
        "Votes",
        "Nessun gioco salvato",
        &NOTHING_SAVED,
        |_| {
            vec![
                go(app::Page::Votes),
                on_votes(votes::Message::Filter(VotesShow::Saved)),
            ]
        },
        |app| {
            votes(app).is_some_and(|it| it.filter == VotesShow::Saved && it.shown.games.is_empty())
        },
    ),
    on_data(
        "Votes",
        "Filtri aperti",
        &FULL,
        |_| {
            vec![
                go(app::Page::Votes),
                on_votes(votes::Message::ToggleFilters),
            ]
        },
        |app| votes(app).is_some_and(|it| it.panel_open),
    ),
    on_data(
        "Votes",
        "Lista, rinomina",
        &FULL,
        |_| list_edit(list_edit::Message::Rename),
        |app| {
            votes(app)
                .is_some_and(|it| matches!(it.list_edit.open, Some((_, Edit::Renaming { .. }))))
        },
    ),
    on_data(
        "Votes",
        "Lista, elimina",
        &FULL,
        |_| list_edit(list_edit::Message::Delete),
        |app| votes(app).is_some_and(|it| matches!(it.list_edit.open, Some((_, Edit::Deleting)))),
    ),
    on_data(
        "Library",
        "Molti giochi",
        &FULL,
        |_| vec![go(app::Page::Library)],
        |app| library(app).is_some_and(|it| it.shown.len() >= 30 && it.question.is_none()),
    ),
    on_data(
        "Library",
        "Pochi giochi",
        &SCARCE,
        |_| vec![go(app::Page::Library)],
        |app| library(app).is_some_and(|it| (1..=10).contains(&it.shown.len())),
    ),
    on_data(
        "Library",
        "Vuota",
        &EMPTY,
        |_| vec![go(app::Page::Library)],
        |app| library(app).is_some_and(|it| it.view.games.is_empty()),
    ),
    on_data(
        "Library",
        "Ricerca senza risultati",
        &FULL,
        |_| {
            vec![
                go(app::Page::Library),
                on_library(library::Message::Search(NOTHING.to_string())),
            ]
        },
        |app| {
            library(app).is_some_and(|it| {
                it.search == NOTHING && it.shown.is_empty() && !it.view.games.is_empty()
            })
        },
    ),
    on_data(
        "Library",
        "Popup di un gioco",
        &FULL,
        |_| library_popup(),
        |app| library(app).is_some_and(|it| it.open.is_some() && !it.tags_popup.open),
    ),
    on_data(
        "Library",
        "Popup con i tag",
        &FULL,
        |_| {
            let mut steps = library_popup();
            steps.push(on_library(library::Message::ToggleTags));
            steps
        },
        |app| library(app).is_some_and(|it| it.open.is_some() && it.tags_popup.open),
    ),
    on_data(
        "Library",
        "Nuova famiglia",
        &FULL,
        |_| {
            let mut steps = library_popup();
            steps.push(on_library(library::Message::NewFamily));
            steps
        },
        |app| library(app).is_some_and(|it| it.open.is_some() && it.new_family.is_some()),
    ),
    on_data(
        "Library",
        "Domanda sul client Steam",
        &UNASKED,
        |_| vec![go(app::Page::Library)],
        |app| library(app).is_some_and(|it| it.question.is_some()),
    ),
    on_data(
        "Profile",
        "Molti voti e famiglie",
        &FULL,
        |_| vec![go(app::Page::Profile)],
        |app| profile(app).is_some_and(|it| it.view.families.len() == 6),
    ),
    on_data(
        "Profile",
        "Poche famiglie",
        &SCARCE,
        |_| vec![go(app::Page::Profile)],
        |app| profile(app).is_some_and(|it| it.view.families.len() == 1),
    ),
    on_data(
        "Profile",
        "Vuoto",
        &EMPTY,
        |_| vec![go(app::Page::Profile)],
        |app| profile(app).is_some_and(|it| it.view.families.is_empty() && it.view.taste.is_none()),
    ),
    on_data(
        "Profile",
        "Editor di una famiglia",
        &FULL,
        |_| {
            vec![
                go(app::Page::Profile),
                on_profile(profile::Message::EditFamily("Big adventures".to_string())),
            ]
        },
        |app| {
            profile(app)
                .and_then(|it| it.editing.as_ref())
                .is_some_and(|it| it.family == "Big adventures")
        },
    ),
    on_data(
        "Profile",
        "Famiglie automatiche, conferma",
        &FULL,
        |_| remake(),
        |app| {
            profile(app)
                .is_some_and(|it| it.remake == Remake::Asking && it.remake_changes.is_some())
        },
    ),
    State {
        how: How::Answer,
        answers: Answers::Still(Work::Remake, Vec::new),
        ..on_data(
            "Profile",
            "Famiglie automatiche, in corso",
            &FULL,
            |_| {
                let mut steps = remake();
                steps.push(Step::When(|app| {
                    let asking = profile(app)?.remake == Remake::Asking;
                    asking.then(|| app::Message::Profile(profile::Message::ConfirmRemake))
                }));
                steps
            },
            |app| profile(app).is_some_and(|it| it.remake == Remake::Working),
        )
    },
    on_data(
        "Profile",
        "Tutti i tag",
        &FULL,
        |_| {
            vec![
                go(app::Page::Profile),
                on_profile(profile::Message::ToggleAllTags),
                Step::Do(|_| operation::snap_to_end("profile-page")),
            ]
        },
        |app| profile(app).is_some_and(|it| it.all_tags),
    ),
    on_data(
        "Settings",
        "Pagina intera",
        &FULL,
        |_| vec![go(app::Page::Settings)],
        |app| {
            settings(app)
                .is_some_and(|it| it.confirming.is_none() && matches!(it.export, Export::Idle))
        },
    ),
    on_data(
        "Settings",
        "Cambio di paese, conferma",
        &FULL,
        |_| {
            let abroad = Region::new("US").map(Country::of);
            let chosen = abroad.map(|it| on_settings(settings::Message::RegionChosen(it)));
            std::iter::once(go(app::Page::Settings))
                .chain(chosen)
                .collect()
        },
        |app| settings(app).is_some_and(|it| it.confirming.is_some()),
    ),
    State {
        how: How::Answer,
        answers: Answers::Still(Work::Export, Vec::new),
        ..on_data(
            "Settings",
            "Esportazione in corso",
            &FULL,
            |_| export(),
            |app| settings(app).is_some_and(|it| matches!(it.export, Export::Running(_))),
        )
    },
    State {
        how: How::Answer,
        answers: Answers::Still(Work::Export, || {
            let error = "There is not enough space on the disk".to_string();
            vec![app::Message::Settings(settings::Message::CatalogExported(
                false,
                Err(error),
            ))]
        }),
        ..on_data(
            "Settings",
            "Esportazione fallita",
            &FULL,
            |_| export(),
            |app| settings(app).is_some_and(|it| matches!(it.export, Export::Failed(..))),
        )
    },
    on_data(
        OVER,
        "Ricerca, vuota",
        &FULL,
        |_| vec![toggle_search()],
        |app| app.search.is_open() && !app.search.browsing() && app.search.text.is_empty(),
    ),
    on_data(
        OVER,
        "Ricerca con risultati",
        &FULL,
        |_| {
            vec![
                toggle_search(),
                Step::When(|app| {
                    let typed = search::Message::Input("the".to_string());
                    on_open_search(app, typed)
                }),
            ]
        },
        |app| app.search.is_open() && !app.search.found.is_empty(),
    ),
    on_data(
        OVER,
        "Ricerca senza risultati",
        &FULL,
        |_| {
            vec![
                toggle_search(),
                Step::When(|app| {
                    let typed = search::Message::Input(NOTHING.to_string());
                    on_open_search(app, typed)
                }),
            ]
        },
        |app| app.search.is_open() && app.search.text == NOTHING && app.search.found.is_empty(),
    ),
    on_data(
        OVER,
        "Sfoglia",
        &FULL,
        |_| {
            vec![
                toggle_search(),
                Step::When(|app| on_open_search(app, search::Message::SwitchMode)),
            ]
        },
        |app| app.search.is_open() && app.search.browsing(),
    ),
    on_data(
        OVER,
        "Pagina di un gioco",
        &FULL,
        |_| {
            vec![Step::When(|app| {
                let id = game(app)?;
                Some(on_discover(discover::Message::OpenSimilar(id)))
            })]
        },
        |app| app.chain.as_ref().is_some_and(|it| it.list().is_none()),
    ),
    on_data(
        OVER,
        "More like this",
        &FULL,
        |_| more_like_this(),
        |app| more_like_panel(app).is_some_and(|(_, it)| !it.places.is_empty()),
    ),
    on_data(
        OVER,
        "More like this, nessun gioco",
        &FULL,
        |_| {
            let mut steps = more_like_this();
            steps.push(Step::When(|app| {
                let (step, _) = more_like_panel(app)?;
                Some(app::Message::MoreLike(
                    step,
                    more_like::Message::OnSale(true),
                ))
            }));
            // Every tag lit: no game has them all
            let tags = [
                light::<0>, light::<1>, light::<2>, light::<3>, light::<4>, light::<5>, light::<6>,
                light::<7>, light::<8>,
            ];
            steps.extend(tags.map(Step::When));
            steps
        },
        |app| more_like_panel(app).is_some_and(|(_, it)| it.places.is_empty()),
    ),
    State {
        how: How::Answer,
        answers: Answers::Instead(invented_account),
        ..on_data(
            OVER,
            "Popup dell'account",
            &FULL,
            |_| {
                vec![Step::When(|app| {
                    app.account
                        .is_ready()
                        .then_some(app::Message::Account(account::Message::Toggle))
                })]
            },
            |app| app.account.is_open(),
        )
    },
    on_data(
        OVER,
        "Avviso con Undo",
        &FULL,
        |_| {
            vec![Step::When(|app| {
                // Only a game marked as played can be taken back from the toast
                on_game(app, discover::Message::Played)
            })]
        },
        |app| discover(app).is_some_and(|it| it.toasts.offers_undo()),
    ),
    State {
        how: How::Hand,
        note: Some("È l'avviso del catalogo completo, che viene da un aggiornamento"),
        ..on_data(
            OVER,
            "Avviso con icona",
            &FULL,
            |_| {
                vec![Step::Do(|app| {
                    app.toasts.show_with_icon(
                        font::CHECK,
                        complete_text(412),
                        app::Message::HideToast,
                    )
                })]
            },
            |app| app.toasts.shown().is_some_and(|(icon, _)| icon.is_some()),
        )
    },
    on_data(
        OVER,
        "Avviso sulle famiglie automatiche",
        &NO_FAMILIES,
        |_| Vec::new(),
        |app| app.families_notice.is_some() && discover(app).is_some(),
    ),
];

const fn still(
    name: &'static str,
    data: Unfinished,
    steps: fn(&Path) -> Vec<Step>,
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
    steps: fn(&Path) -> Vec<Step>,
    answers: Answers,
    arrived: fn(&App) -> bool,
) -> State {
    State {
        how: How::Answer,
        answers,
        ..still(name, data, steps, arrived)
    }
}

fn setup(steps: impl IntoIterator<Item = Message>) -> Vec<Step> {
    answer(steps).into_iter().map(Step::Send).collect()
}

fn answer(messages: impl IntoIterator<Item = Message>) -> Vec<app::Message> {
    messages.into_iter().map(app::Message::Setup).collect()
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

fn refused_key(error: String) -> Vec<app::Message> {
    answer([Message::Connected(Err(error))])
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
        Work::Export | Work::Remake => Vec::new(),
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
    match &app.screen {
        Screen::Settings(settings) if matches!(settings.export, Export::Running(_)) => {
            return Some(Work::Export);
        }
        Screen::Profile(profile) if profile.remake == Remake::Working => {
            return Some(Work::Remake);
        }
        _ => {}
    }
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

const OVER: &str = "Sopra le pagine";
/// What no game is called.
const NOTHING: &str = "zzzzzz";

const fn on_data(
    group: &'static str,
    name: &'static str,
    profile: &'static Profile,
    steps: fn(&Path) -> Vec<Step>,
    arrived: fn(&App) -> bool,
) -> State {
    State {
        group,
        name,
        how: How::Data,
        note: None,
        data: Data::Ready(profile),
        steps,
        answers: Answers::Never,
        arrived,
    }
}

fn go(page: app::Page) -> Step {
    Step::Send(app::Message::Navigate(page))
}

fn discover(app: &App) -> Option<&Discover> {
    match &app.screen {
        Screen::Discover(screen) => Some(screen),
        _ => None,
    }
}

fn refine(app: &App) -> Option<&Refine> {
    match &app.screen {
        Screen::Refine(screen) => Some(screen),
        _ => None,
    }
}

fn votes(app: &App) -> Option<&Votes> {
    match &app.screen {
        Screen::Votes(screen) => Some(screen),
        _ => None,
    }
}

fn library(app: &App) -> Option<&Library> {
    match &app.screen {
        Screen::Library(screen) => Some(screen),
        _ => None,
    }
}

fn profile(app: &App) -> Option<&ProfilePage> {
    match &app.screen {
        Screen::Profile(screen) => Some(screen),
        _ => None,
    }
}

fn settings(app: &App) -> Option<&Settings> {
    match &app.screen {
        Screen::Settings(screen) => Some(screen),
        _ => None,
    }
}

fn on_discover(message: discover::Message) -> app::Message {
    app::Message::Discover(message)
}

fn on_votes(message: votes::Message) -> Step {
    Step::Send(app::Message::Votes(message))
}

fn on_library(message: library::Message) -> Step {
    Step::Send(app::Message::Library(message))
}

fn on_profile(message: profile::Message) -> Step {
    Step::Send(app::Message::Profile(message))
}

fn on_settings(message: settings::Message) -> Step {
    Step::Send(app::Message::Settings(message))
}

fn toggle_search() -> Step {
    Step::Send(app::Message::Search(search::Message::Toggle))
}

/// `message`, once the search is over the page: a window takes a picture of it first.
fn on_open_search(app: &App, message: search::Message) -> Option<app::Message> {
    app.search
        .is_over_the_page()
        .then_some(app::Message::Search(message))
}

/// The game on Discover, once its search is answered.
fn game(app: &App) -> Option<AppId> {
    Some(discover(app)?.model.current()?.id())
}

/// `message`, once Discover has a game.
fn on_game(app: &App, message: discover::Message) -> Option<app::Message> {
    game(app)?;
    Some(on_discover(message))
}

fn filter(message: filters::Message) -> Step {
    Step::Send(on_discover(discover::Message::Filters(message)))
}

/// The panel of the filters, open on the first game, and then `messages`.
fn filtered(messages: Vec<filters::Message>) -> Vec<Step> {
    let open = Step::When(|app| on_game(app, discover::Message::ToggleFilters));
    std::iter::once(open)
        .chain(messages.into_iter().map(filter))
        .collect()
}

fn min_reviews(typed: &str) -> Vec<Step> {
    filtered(vec![
        filters::Message::Input(filters::Field::MinReviews, typed.to_string()),
        filters::Message::Done,
    ])
}

fn upcoming() -> Vec<Step> {
    vec![Step::When(|app| {
        on_game(app, discover::Message::Side(Side::Upcoming))
    })]
}

fn gallery(app: &App) -> Option<&Showcase> {
    let gallery = &discover(app)?.showcase;
    gallery.shown.map(|_| gallery)
}

fn details(app: &App) -> Option<&GameDetails> {
    let gallery = gallery(app)?;
    gallery.pages.details(gallery.shown?)
}

fn sheet(app: &App) -> Option<Popup> {
    gallery(app)?.popups.open
}

fn on_gallery(app: &App, message: showcase::Message) -> Option<app::Message> {
    gallery(app)?;
    Some(on_discover(discover::Message::Showcase(message)))
}

fn list_edit(then: list_edit::Message) -> Vec<Step> {
    vec![
        go(app::Page::Votes),
        on_votes(votes::Message::Filter(VotesShow::Saved)),
        on_votes(votes::Message::ListEdit(list_edit::Message::Open(ListId(
            1,
        )))),
        on_votes(votes::Message::ListEdit(then)),
    ]
}

fn library_popup() -> Vec<Step> {
    vec![
        go(app::Page::Library),
        Step::When(|app| {
            let library = library(app)?;
            let first = library.view.games.get(*library.shown.first()?)?;
            Some(app::Message::Library(library::Message::Open(first.id)))
        }),
    ]
}

fn remake() -> Vec<Step> {
    vec![
        go(app::Page::Profile),
        on_profile(profile::Message::AskRemake),
    ]
}

fn export() -> Vec<Step> {
    vec![
        go(app::Page::Settings),
        on_settings(settings::Message::ExportCatalog {
            with_archive: false,
        }),
        // The catalog is at the bottom of the page
        Step::Do(|_| operation::snap_to_end("settings-page")),
    ]
}

fn more_like_this() -> Vec<Step> {
    vec![Step::When(|app| on_game(app, discover::Message::MoreLike))]
}

fn more_like_panel(app: &App) -> Option<(app::chain::StepId, &more_like::MoreLikePanel)> {
    app.chain.as_ref()?.list()
}

fn light<const PLACE: usize>(app: &App) -> Option<app::Message> {
    let (step, panel) = more_like_panel(app)?;
    let tag = panel.list.tags.get(PLACE)?.id;
    Some(app::Message::MoreLike(step, more_like::Message::Tag(tag)))
}

/// The search of Discover never ends: its answer does not reach the app.
fn search_unanswered(message: app::Message) -> Option<app::Message> {
    match message {
        app::Message::Discover(discover::Message::Answered(Answer::Released(_))) => None,
        message => Some(message),
    }
}

fn search_failed(message: app::Message) -> Option<app::Message> {
    let app::Message::Discover(discover::Message::Answered(Answer::Released(ListAnswer::First {
        search,
        ..
    }))) = message
    else {
        return Some(message);
    };
    let error = RecommendError(SearchError::FamilyNotFound {
        name: "Dark places".to_string(),
        families: vec!["One more run".to_string(), "Thinking games".to_string()],
    });
    let answer = Answer::Released(ListAnswer::First {
        search,
        result: Err(error),
    });

    Some(on_discover(discover::Message::Answered(answer)))
}

/// The account of the Steam ID of the fake data, which Steam does not know.
fn invented_account(message: app::Message) -> Option<app::Message> {
    let app::Message::Account(account::Message::Loaded(load, _)) = message else {
        return Some(message);
    };
    let account = SteamAccount {
        steam_id: STEAM_ID,
        name: Some("Ada".to_string()),
        avatar: None,
        key: KeySource::Saved,
        key_ending: Some("0000".to_string()),
    };

    Some(app::Message::Account(account::Message::Loaded(
        load,
        Some(Box::new(account)),
    )))
}

/// The details of a game with one trailer and one screenshot, for the test: it has no network.
#[cfg(test)]
pub(crate) fn invented_details() -> GameDetails {
    use gamepalate_app::{ItemDetails, Trailer};

    GameDetails {
        store: ItemDetails {
            short_description: None,
            developers: vec!["Studio".to_string()],
            release_date: None,
            header_url: None,
            screenshot_urls: vec!["https://example.invalid/1.jpg".to_string()],
            trailers: vec![Trailer {
                name: "Trailer".to_string(),
                poster_url: None,
                thumbnail_url: None,
                manifest_url: "https://example.invalid/trailer.m3u8".to_string(),
            }],
            player_categories: Vec::new(),
            controller: None,
            italian: None,
            steam_deck: None,
            is_early_access: false,
        },
        modes: Vec::new(),
        deck: Vec::new(),
        protondb: None,
    }
}
