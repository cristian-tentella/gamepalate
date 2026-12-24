use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt::Write as _,
    fs::{self, File},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::Context as _;
use gamepalate_app::{
    AppId, Currency, Discount, GuiSettings, Price, Region, ReleasePrecision, Reviews, SteamId,
    TagId, ThemeChoice, Timestamp, UpcomingGame, Vote, VoteKind,
    catalog_file::{ArchiveImport, ImportedCatalog},
    studio::{PREFIX, use_data_dir, use_key, use_root, use_steam_client},
};
use gamepalate_core::{
    catalog::{Catalog, Freshness, TagName},
    game::{Game, GameTag},
    lists::ListId,
    signals::{LibraryGame, RecentGame, SignalsReading},
    votes::Votes,
};
use gamepalate_store::{
    catalog::write_catalog,
    config::{
        load_config, save_region, save_steam_client_accounts, save_steam_client_hours,
        save_steam_id,
    },
    gui::{load_gui_settings, save_gui_settings},
    lists::save_lists,
    playtime::PLAYTIME_FILE,
    signals::save_reading,
    votes::save_votes,
};

// Public data of the store, one row each: the kind of row, then its fields between tabs.
const GAMES: &str = include_str!("studio_games.txt");
pub(crate) const STEAM_ID: SteamId = SteamId(76_561_198_000_000_000);
const ACCOUNT_ID_BASE: u64 = 76_561_197_960_265_728;
pub(crate) const API_KEY: &str = "00000000000000000000000000000000";

const LOCK_FILE: &str = "in-uso.lock";
// Another tool that is starting has its folder before its lock
const LEFTOVER_AGE: Duration = Duration::from_secs(60);

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;
const NEW_DAYS: i64 = gamepalate_app::NEW_DAYS as i64;

// The games the profiles take from: the ones that pass the filters Discover starts with
const KNOWN_REVIEWS: u32 = 1000;
const KNOWN_PERCENT: u8 = 75;

/// How much of everything a data folder has.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Profile {
    pub played: usize,
    pub borrowed: usize,
    pub votes: usize,
    /// Whether some votes are Later, whose games come back after a week.
    pub later: bool,
    pub saved: usize,
    pub lists: &'static [&'static str],
    pub families: &'static [FakeFamily],
    pub wishlist: usize,
    pub upcoming: usize,
    /// Games of the library never started.
    pub unplayed: usize,
    /// Whether nobody has said yet if the hours of the Steam client can be read.
    pub asks_steam_client: bool,
    /// What the archive says of the updates.
    pub archive: FakeArchive,
    /// An invented game, hard to show, which only its own state has.
    pub hard: Option<HardGame>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FakeArchive {
    Updated,
    /// An update that stopped halfway, after one that ended.
    Paused,
    /// The first download has its popular games, and the rest to come.
    FirstPart,
    /// The catalog came from someone else.
    Never,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HardGame {
    LongName,
    NoReviews,
    Free,
    Discounted,
    /// Both are not out yet, and are all there is on that side of Discover.
    NoPrice,
    Upcoming,
}

impl HardGame {
    /// Steam gives no game a number this high.
    pub const fn id(self) -> AppId {
        AppId(4_000_000_001 + self as u32)
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FakeFamily {
    name: &'static str,
    tag: TagId,
    automatic: bool,
}

const fn family(name: &'static str, tag: u32, automatic: bool) -> FakeFamily {
    FakeFamily {
        name,
        tag: TagId(tag),
        automatic,
    }
}

pub(crate) const FULL: Profile = Profile {
    played: 45,
    borrowed: 4,
    votes: 60,
    later: true,
    saved: 14,
    lists: &["Next sale", "Play with friends", "Short games"],
    families: &[
        family("Big adventures", 1695, false),
        family("Shooters", 1774, false),
        family("Building & managing", 599, false),
        family("Dark places", 1667, true),
        family("One more run", 1716, true),
        family("Thinking games", 1664, true),
    ],
    wishlist: 15,
    upcoming: usize::MAX,
    unplayed: 24,
    asks_steam_client: false,
    archive: FakeArchive::Updated,
    hard: None,
};

pub(crate) const SCARCE: Profile = Profile {
    played: 5,
    borrowed: 0,
    votes: 3,
    later: false,
    saved: 1,
    lists: &["Next sale"],
    families: &[family("Building & managing", 599, false)],
    wishlist: 2,
    upcoming: 4,
    unplayed: 3,
    asks_steam_client: false,
    archive: FakeArchive::Updated,
    hard: None,
};

pub(crate) const EMPTY: Profile = Profile {
    played: 0,
    borrowed: 0,
    votes: 0,
    later: false,
    saved: 0,
    lists: &[],
    families: &[],
    wishlist: 0,
    upcoming: 0,
    unplayed: 0,
    asks_steam_client: false,
    archive: FakeArchive::Updated,
    hard: None,
};

/// Every game that Discover would show is voted.
pub(crate) const ALL_VOTED: Profile = Profile {
    votes: usize::MAX,
    later: false,
    ..FULL
};

pub(crate) const NO_UPCOMING: Profile = Profile {
    upcoming: 0,
    ..FULL
};

pub(crate) const NOTHING_SAVED: Profile = Profile {
    saved: 0,
    lists: &[],
    ..FULL
};

/// The app makes the families by itself as it opens, and says so.
pub(crate) const NO_FAMILIES: Profile = Profile {
    families: &[],
    ..FULL
};

pub(crate) const UNASKED: Profile = Profile {
    asks_steam_client: true,
    ..FULL
};

pub(crate) const PAUSED: Profile = Profile {
    archive: FakeArchive::Paused,
    ..FULL
};

pub(crate) const FIRST_PART: Profile = Profile {
    archive: FakeArchive::FirstPart,
    ..FULL
};

pub(crate) const NEVER_UPDATED: Profile = Profile {
    archive: FakeArchive::Never,
    ..FULL
};

pub(crate) const LONG_NAME: Profile = hard(HardGame::LongName, FULL.upcoming);
pub(crate) const NO_REVIEWS: Profile = hard(HardGame::NoReviews, FULL.upcoming);
pub(crate) const FREE: Profile = hard(HardGame::Free, FULL.upcoming);
pub(crate) const DISCOUNTED: Profile = hard(HardGame::Discounted, FULL.upcoming);
pub(crate) const NO_PRICE: Profile = hard(HardGame::NoPrice, 0);
pub(crate) const COMING: Profile = hard(HardGame::Upcoming, 0);

const fn hard(game: HardGame, upcoming: usize) -> Profile {
    Profile {
        hard: Some(game),
        upcoming,
        ..FULL
    }
}

/// What the app finds when it opens.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Data {
    Ready(&'static Profile),
    Setup(Unfinished),
}

/// A data folder that the setup has not finished yet.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Unfinished {
    /// The accounts of the Steam client, or none without the client.
    pub steam_client: Option<usize>,
    /// Whether the Steam ID and the key are saved.
    pub account: bool,
    pub signals: bool,
    pub catalog: FakeCatalog,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FakeCatalog {
    Missing,
    /// The archive has an update that stopped halfway.
    Interrupted,
    Broken,
    Whole,
}

/// The folder of this run, with everything the tool writes. It goes away with the session.
pub(crate) struct Session {
    // Before `dir`: its file must be closed when the folder is deleted
    _lock: File,
    dir: tempfile::TempDir,
    folders: u32,
    /// The number of the folders that the app has open.
    current: u32,
}

impl Session {
    pub fn start() -> anyhow::Result<Session> {
        remove_leftovers(&std::env::temp_dir(), LEFTOVER_AGE);

        let dir = tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir()
            .context("could not create the folder of the design tools")?;
        let lock = File::create(dir.path().join(LOCK_FILE))?;
        lock.try_lock()?;
        use_root(dir.path());

        Ok(Session {
            _lock: lock,
            dir,
            folders: 0,
            current: 0,
        })
    }

    /// Writes a new data folder and makes it the one the app opens.
    pub fn open(&mut self, data: &Data, theme: ThemeChoice) -> anyhow::Result<PathBuf> {
        self.remove_old_folders();
        self.folders += 1;
        let folder = self.dir.path().join(format!("dati-{}", self.folders));
        let (steam_client, key) = match data {
            Data::Ready(profile) => {
                write_data_folder(&folder, profile, now())?;
                (Some(1), true)
            }
            Data::Setup(unfinished) => {
                write_unfinished_folder(&folder, unfinished, now())?;
                (unfinished.steam_client, unfinished.account)
            }
        };
        let gui = folder.join("gui.toml");
        let settings = GuiSettings {
            theme,
            ..load_gui_settings(&gui)
        };
        save_gui_settings(&gui, &settings)?;

        let steam = match steam_client {
            Some(accounts) => {
                let steam = self.dir.path().join(format!("steam-{}", self.folders));
                write_steam_client(&steam, accounts)?;
                vec![steam]
            }
            None => Vec::new(),
        };
        use_steam_client(steam);
        use_key(key.then_some(API_KEY));
        use_data_dir(&folder);
        self.current = self.folders;

        Ok(folder)
    }

    // The app still has the last ones open. What Windows keeps goes away at the next opening.
    fn remove_old_folders(&self) {
        let current = self.current.to_string();
        for entry in fs::read_dir(self.dir.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = entry.file_name().to_string_lossy().into_owned();
            let number = name
                .strip_prefix("dati-")
                .or_else(|| name.strip_prefix("steam-"));
            if number.is_some_and(|number| number != current) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

// The folders of the runs that did not end well. The ones in use have their lock taken.
fn remove_leftovers(temp: &Path, age: Duration) {
    let Ok(entries) = fs::read_dir(temp) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(PREFIX);
        // A link is not a folder here, so nothing outside `temp` goes away
        if !ours || !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() >= age);
        if old && !in_use(&entry.path()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn in_use(folder: &Path) -> bool {
    match File::open(folder.join(LOCK_FILE)) {
        Ok(lock) => lock.try_lock().is_err(),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

fn now() -> Timestamp {
    Timestamp(jiff::Timestamp::now().as_millisecond())
}

pub(crate) fn write_data_folder(
    dir: &Path,
    profile: &Profile,
    now: Timestamp,
) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    let mut store = Store::read(now)?;
    let picks = Picks::new(&store, profile);

    let votes = votes(&picks, profile, now)?;
    let reading = reading(&picks, now);
    let names: HashMap<AppId, &str> = store
        .games
        .iter()
        .map(|game| (game.id, game.name.as_str()))
        .collect();
    save_votes(&dir.join("votes.toml"), &votes, |id| {
        names.get(&id).map(|name| (*name).to_string())
    })?;
    let lists = (1..)
        .map(ListId)
        .zip(profile.lists.iter().map(|name| (*name).to_string()))
        .collect();
    save_lists(&dir.join("lists.toml"), &lists)?;
    save_reading(&dir.join("signals.json"), &reading)?;

    if !profile.families.is_empty() {
        let text = families_text(&store, &picks, profile, now)?;
        fs::write(dir.join("families.toml"), text)?;
    }
    save_gui_settings(
        &dir.join("gui.toml"),
        &GuiSettings {
            families_played: (!profile.families.is_empty()).then(|| picks.played.clone()),
            ..GuiSettings::default()
        },
    )?;

    let config = dir.join("config.toml");
    save_steam_id(&config, STEAM_ID)?;
    save_region(&config, Region::ITALY)?;
    if !profile.asks_steam_client {
        save_steam_client_hours(&config, true)?;
    }
    save_steam_client_accounts(&config, true)?;

    let mut upcoming = profile.upcoming;
    if let Some(hard) = profile.hard {
        // The upcoming ones are cut before the invented one goes in
        store.upcoming.truncate(upcoming);
        store.add(hard, now)?;
        upcoming = usize::MAX;
    }
    fs::write(dir.join(PLAYTIME_FILE), playtime_file(&store.games))?;
    write_store(dir, store, upcoming, Region::ITALY, now)?;
    write_archive(dir, profile.archive, &picks, now)
}

fn write_unfinished_folder(
    dir: &Path,
    unfinished: &Unfinished,
    now: Timestamp,
) -> anyhow::Result<()> {
    fs::create_dir_all(dir)?;
    if unfinished.account {
        save_steam_id(&dir.join("config.toml"), STEAM_ID)?;
    }
    if unfinished.signals {
        add_signals(dir)?;
    }
    match unfinished.catalog {
        FakeCatalog::Missing => {}
        FakeCatalog::Interrupted => {
            write_stopped_update(dir, 1, &[], now)?;
        }
        FakeCatalog::Broken => fs::write(dir.join("catalog.sqlite"), "not a catalog")?,
        FakeCatalog::Whole => add_catalog(dir)?,
    }

    Ok(())
}

/// What a connection to Steam leaves in the data folder.
pub(crate) fn add_account(dir: &Path, steam_id: SteamId) -> anyhow::Result<()> {
    save_steam_id(&dir.join("config.toml"), steam_id)?;
    use_key(Some(API_KEY));
    add_signals(dir)
}

fn add_signals(dir: &Path) -> anyhow::Result<()> {
    let now = now();
    let picks = Picks::new(&Store::read(now)?, &FULL);
    save_reading(&dir.join("signals.json"), &reading(&picks, now))?;

    Ok(())
}

/// What a finished download leaves in the data folder.
pub(crate) fn add_catalog(dir: &Path) -> anyhow::Result<()> {
    let now = now();
    let store = Store::read(now)?;
    fs::write(dir.join(PLAYTIME_FILE), playtime_file(&store.games))?;
    let update = dir.join("archive").join("000001");
    if update.exists() {
        fs::remove_dir_all(&update)?;
    }

    write_store(dir, store, FULL.upcoming, region_of(dir), now)?;
    write_completed_update(dir, 1, region_of(dir), now)
}

/// What the setup says of the file made by `add_catalog`.
pub(crate) fn imported_catalog(dir: &Path) -> anyhow::Result<ImportedCatalog> {
    let now = now();
    Ok(ImportedCatalog {
        games: Store::read(now)?.games.len(),
        prices_at: now,
        region: region_of(dir),
        archive: ArchiveImport::Imported { updates: 1 },
    })
}

fn region_of(dir: &Path) -> Region {
    load_config(&dir.join("config.toml")).map_or(Region::ITALY, |config| config.region)
}

fn write_store(
    dir: &Path,
    store: Store,
    upcoming: usize,
    region: Region,
    now: Timestamp,
) -> anyhow::Result<()> {
    let upcoming = store.upcoming.into_iter().take(upcoming).collect();
    let catalog = Catalog::new(
        store.games,
        store.tags,
        store.idf,
        Freshness {
            prices_updated_at: now,
            tags_updated_at: now,
            region,
        },
        Currency::italian(),
    )
    .with_upcoming(upcoming);
    write_catalog(&dir.join("catalog.sqlite"), &catalog, &HashMap::new())?;

    Ok(())
}

/// The last update of the archive ends now, as the real one leaves it.
pub(crate) fn end_update(dir: &Path) -> anyhow::Result<()> {
    let updates = fs::read_dir(dir.join("archive")).map_or(0, |updates| updates.count());
    write_completed_update(dir, updates.max(1), region_of(dir), now())
}

// Without a finished update in the archive the app says the Catalog was never updated.
fn write_completed_update(
    dir: &Path,
    number: usize,
    region: Region,
    now: Timestamp,
) -> anyhow::Result<()> {
    let update = dir.join("archive").join(format!("{number:06}"));
    fs::create_dir_all(&update)?;
    let at = iso(now)?;
    let expiry = iso(Timestamp(now.0 + 30 * DAY_MS))?;
    fs::write(
        update.join("update.json"),
        format!(
            r#"{{"startedAt":"{at}","full":true,"region":"{region}","nextExpiry":"{expiry}","completedAt":"{at}"}}"#
        ),
    )?;

    Ok(())
}

// `first` has the games of the first part of a first download, and nothing otherwise.
fn write_stopped_update(
    dir: &Path,
    number: u32,
    first: &[AppId],
    now: Timestamp,
) -> anyhow::Result<()> {
    let update = dir.join("archive").join(format!("{number:06}"));
    fs::create_dir_all(&update)?;
    let region = region_of(dir);
    let at = iso(Timestamp(now.0 - HOUR_MS))?;
    let first = if first.is_empty() {
        String::new()
    } else {
        let ids: Vec<String> = first.iter().map(|id| id.0.to_string()).collect();
        format!(r#","first":[{}]"#, ids.join(","))
    };
    fs::write(
        update.join("update.json"),
        format!(r#"{{"startedAt":"{at}","full":true,"region":"{region}"{first}}}"#),
    )?;

    Ok(())
}

fn write_archive(
    dir: &Path,
    archive: FakeArchive,
    picks: &Picks,
    now: Timestamp,
) -> anyhow::Result<()> {
    let region = region_of(dir);
    match archive {
        FakeArchive::Updated => write_completed_update(dir, 1, region, now),
        FakeArchive::Paused => {
            write_completed_update(dir, 1, region, Timestamp(now.0 - 2 * DAY_MS))?;
            write_stopped_update(dir, 2, &[], now)
        }
        FakeArchive::FirstPart => write_stopped_update(dir, 1, &picks.played, now),
        FakeArchive::Never => Ok(()),
    }
}

fn iso(at: Timestamp) -> anyhow::Result<String> {
    Ok(jiff::Timestamp::from_millisecond(at.0)?.to_string())
}

fn day(at: Timestamp) -> anyhow::Result<String> {
    Ok(iso(at)?.chars().take("2026-12-24".len()).collect())
}

/// The folder of a Steam client with `accounts` accounts, the last one used being ours.
pub(crate) fn write_steam_client(dir: &Path, accounts: usize) -> anyhow::Result<()> {
    const NAMES: [&str; 3] = ["Ada", "Grace", "Linus"];

    let config = dir.join("config");
    fs::create_dir_all(&config)?;
    let mut users = String::from("\"users\"\n{\n");
    for (place, name) in NAMES.iter().take(accounts).enumerate() {
        let id = STEAM_ID.0 + place as u64;
        let recent = u8::from(place == 0);
        let used = 1_790_000_000 - place * 1_000_000;
        writeln!(
            users,
            "\"{id}\" {{ \"AccountName\" \"{name}\" \"PersonaName\" \"{name}\" \
             \"MostRecent\" \"{recent}\" \"Timestamp\" \"{used}\" }}"
        )?;

        let own = dir
            .join("userdata")
            .join((id - ACCOUNT_ID_BASE).to_string())
            .join("config");
        fs::create_dir_all(&own)?;
        fs::write(
            own.join("localconfig.vdf"),
            format!(
                "\"UserLocalConfigStore\" {{ \"friends\" {{ \"PersonaName\" \"{name}\" }} }}\n"
            ),
        )?;
    }
    users.push_str("}\n");
    fs::write(config.join("loginusers.vdf"), users)?;

    Ok(())
}

/// What `studio_games.txt` has, with its dates moved to today.
struct Store {
    games: Vec<Game>,
    upcoming: Vec<UpcomingGame>,
    tags: BTreeMap<TagId, TagName>,
    idf: BTreeMap<TagId, f64>,
}

impl Store {
    fn read(now: Timestamp) -> anyhow::Result<Store> {
        let mut store = Store {
            games: Vec::new(),
            upcoming: Vec::new(),
            tags: BTreeMap::new(),
            idf: BTreeMap::new(),
        };
        let mut taken_at = now;
        for (number, line) in GAMES.lines().enumerate() {
            store
                .read_line(line, now, &mut taken_at)
                .with_context(|| format!("studio_games.txt, line {}", number + 1))?;
        }

        Ok(store)
    }

    // With the tags of the first game, so that it has a family like any other.
    fn add(&mut self, hard: HardGame, now: Timestamp) -> anyhow::Result<()> {
        const LONG: &str = "The Extraordinarily Long and Winding Chronicle of the Last \
            Lighthouse Keeper Beyond the Seven Silent Seas: Definitive Anniversary \
            Collector's Edition";
        let like = self.games.first().context("no game in the file")?;
        let tags = like.tags.clone();
        let release_date = Some(Timestamp(now.0 - 200 * DAY_MS));
        let id = hard.id();
        let name = match hard {
            HardGame::LongName => LONG,
            HardGame::NoReviews => "Quiet Harbor",
            HardGame::Free => "Paper Kingdoms",
            HardGame::Discounted => "Orbit Salvage",
            HardGame::NoPrice => "Ember Trail",
            HardGame::Upcoming => "Glass Orchard",
        }
        .to_string();
        let developers = vec!["Invented Studio".to_string()];

        if matches!(hard, HardGame::NoPrice | HardGame::Upcoming) {
            self.upcoming.push(UpcomingGame {
                id,
                name,
                price: (hard == HardGame::Upcoming).then(|| price(id, 2499, 0, now)),
                is_early_access: false,
                tags,
                developers,
                franchises: Vec::new(),
                release_date: Some(Timestamp(now.0 + 60 * DAY_MS)),
                release_precision: ReleasePrecision::Day,
            });
            return Ok(());
        }

        let (cents, percent) = match hard {
            HardGame::Free => (0, 0),
            HardGame::Discounted => (5999, 90),
            _ => (1999, 0),
        };
        let total = if hard == HardGame::NoReviews { 0 } else { 5200 };
        self.games.push(Game {
            id,
            name,
            price: price(id, cents, percent, now),
            reviews: Reviews {
                total,
                positive: total / 10 * 9,
            },
            is_early_access: false,
            tags,
            developers,
            franchises: Vec::new(),
            release_date,
        });

        Ok(())
    }

    fn read_line(
        &mut self,
        line: &str,
        now: Timestamp,
        taken_at: &mut Timestamp,
    ) -> anyhow::Result<()> {
        match line.split('\t').collect::<Vec<_>>()[..] {
            ["date", date] => *taken_at = midnight(date)?.context("no date")?,
            ["tag", id, english, italian, idf] => {
                let id = TagId(id.parse()?);
                self.tags.insert(
                    id,
                    TagName {
                        english: english.to_string(),
                        italian: italian.to_string(),
                    },
                );
                self.idf.insert(id, idf.parse()?);
            }
            [
                "game",
                id,
                name,
                cents,
                percent,
                total,
                positive,
                early,
                date,
                developers,
                franchises,
                tags,
            ] => {
                let id = AppId(id.parse()?);
                self.games.push(Game {
                    id,
                    name: name.trim().to_string(),
                    price: price(id, cents.parse()?, percent.parse()?, now),
                    reviews: Reviews {
                        total: total.parse()?,
                        positive: positive.parse()?,
                    },
                    is_early_access: early == "1",
                    tags: game_tags(tags)?,
                    developers: names(developers),
                    franchises: names(franchises),
                    release_date: midnight(date)?.map(|date| stay_new(date, *taken_at, now)),
                });
            }
            [
                "upcoming",
                id,
                name,
                cents,
                early,
                precision,
                date,
                developers,
                franchises,
                tags,
            ] => self.upcoming.push(UpcomingGame {
                id: AppId(id.parse()?),
                name: name.trim().to_string(),
                price: (!cents.is_empty()).then(|| cents.parse()).transpose()?.map(
                    |original_cents| Price {
                        original_cents,
                        discount: None,
                    },
                ),
                is_early_access: early == "1",
                tags: game_tags(tags)?,
                developers: names(developers),
                franchises: names(franchises),
                release_date: midnight(date)?.map(|date| stay_upcoming(date, now)),
                release_precision: match precision {
                    "day" => ReleasePrecision::Day,
                    "month" => ReleasePrecision::Month,
                    "quarter" => ReleasePrecision::Quarter,
                    "year" => ReleasePrecision::Year,
                    _ => ReleasePrecision::None,
                },
            }),
            _ => anyhow::bail!("not a row of the file"),
        }

        Ok(())
    }
}

fn midnight(date: &str) -> anyhow::Result<Option<Timestamp>> {
    if date.is_empty() {
        return Ok(None);
    }
    let at: jiff::Timestamp = format!("{date}T00:00:00Z").parse()?;
    Ok(Some(Timestamp(at.as_millisecond())))
}

// A game that was new when the file was made is as new today, or New releases would empty out.
fn stay_new(date: Timestamp, taken_at: Timestamp, now: Timestamp) -> Timestamp {
    if taken_at.0 - date.0 > NEW_DAYS * DAY_MS {
        return date;
    }
    Timestamp(date.0 + (now.0 - taken_at.0).max(0))
}

// The same day of a later year, when the date has passed.
fn stay_upcoming(date: Timestamp, now: Timestamp) -> Timestamp {
    let late = (now.0 + DAY_MS - date.0).max(0);
    let years = (late + 365 * DAY_MS - 1) / (365 * DAY_MS);
    Timestamp(date.0 + years * 365 * DAY_MS)
}

fn price(id: AppId, original_cents: u32, percent: u8, now: Timestamp) -> Price {
    let days = i64::from(id.0 / 10 % 13) + 1;
    Price {
        original_cents,
        discount: (percent > 0).then(|| Discount {
            percent,
            final_cents: original_cents * u32::from(100 - percent.min(100)) / 100,
            end: Some(Timestamp(now.0 + days * DAY_MS + 5 * HOUR_MS)),
        }),
    }
}

fn game_tags(text: &str) -> anyhow::Result<Vec<GameTag>> {
    text.split(' ')
        .map(|tag| {
            let (id, weight) = tag.split_once(':').context("a tag without its weight")?;
            Ok(GameTag {
                id: TagId(id.parse()?),
                weight: weight.parse()?,
            })
        })
        .collect()
}

fn names(text: &str) -> Vec<String> {
    text.split('|')
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .collect()
}

/// The games each part of a profile has.
struct Picks {
    played: Vec<AppId>,
    borrowed: Vec<AppId>,
    voted: Vec<AppId>,
    wishlist: Vec<AppId>,
    unplayed: Vec<AppId>,
}

impl Picks {
    fn new(store: &Store, profile: &Profile) -> Picks {
        let known: Vec<AppId> = store
            .games
            .iter()
            .filter(|game| {
                game.reviews.total >= KNOWN_REVIEWS
                    && game.reviews.positive_percent() >= Some(KNOWN_PERCENT)
            })
            .map(|game| game.id)
            .collect();
        // One game in three is taken, so Discover keeps well known games too. The file goes
        // around the genres, and so does what is taken.
        let place = |wanted: bool| {
            known
                .iter()
                .enumerate()
                .filter(move |(at, _)| (at % 3 == 0) == wanted)
                .map(|(_, id)| *id)
        };
        let mut taken = place(true).chain(place(false));

        let played = taken.by_ref().take(profile.played).collect();
        let borrowed = taken.by_ref().take(profile.borrowed).collect();
        let voted: Vec<AppId> = taken.by_ref().take(profile.votes).collect();
        let wishlist: Vec<AppId> = place(false)
            .step_by(7)
            .filter(|id| !voted.contains(id))
            .take(profile.wishlist)
            .collect();
        let unplayed = taken
            .filter(|id| !wishlist.contains(id))
            .take(profile.unplayed)
            .collect();

        Picks {
            played,
            borrowed,
            voted,
            wishlist,
            unplayed,
        }
    }
}

fn votes(picks: &Picks, profile: &Profile, now: Timestamp) -> anyhow::Result<Votes> {
    const KINDS: [VoteKind; 6] = [
        VoteKind::WouldTry,
        VoteKind::NotForMe,
        VoteKind::WouldTry,
        VoteKind::Later,
        VoteKind::NotForMe,
        VoteKind::WouldTry,
    ];
    const NOTES: [&str; 4] = [
        "Wait for a bigger discount",
        "Ask Grace if she wants to play this together",
        "Looks great, but only after the other two",
        "Try the demo first",
    ];

    let mut votes = Votes::default();
    let mut saved = 0;
    for (place, &id) in picks.voted.iter().enumerate() {
        let kind = match KINDS[place % KINDS.len()] {
            VoteKind::Later if !profile.later => VoteKind::NotForMe,
            kind => kind,
        };
        let at = Timestamp(now.0 - HOUR_MS - place as i64 * 31 * HOUR_MS);
        let save = kind == VoteKind::WouldTry && saved < profile.saved;
        let mut lists = BTreeSet::new();
        if save {
            // Every third saved game is in no list, and every fifth in two
            if !profile.lists.is_empty() && saved % 3 != 2 {
                lists.insert(ListId((saved % profile.lists.len()) as u32 + 1));
            }
            if !profile.lists.is_empty() && saved % 5 == 4 {
                lists.insert(ListId(1));
            }
            saved += 1;
        }
        let vote = Vote {
            kind,
            date: day(at)?,
            at: Some(at),
            bet: place % 7 == 3,
            searched: place % 11 == 5,
            saved: save,
            lists,
            note: (place % 8 == 2).then(|| NOTES[place / 8 % NOTES.len()].to_string()),
        };
        votes.insert(id, vote);
    }

    Ok(votes)
}

fn reading(picks: &Picks, now: Timestamp) -> SignalsReading {
    const HOURS: [f64; 12] = [
        412.0, 186.5, 97.0, 64.2, 48.0, 33.7, 25.1, 18.4, 11.0, 6.3, 2.2, 0.6,
    ];
    const RECENT: usize = 3;

    let played = |games: &[AppId], every_days: i64| -> Vec<LibraryGame> {
        games
            .iter()
            .enumerate()
            .map(|(place, &id)| LibraryGame {
                id,
                total_hours: HOURS[place % HOURS.len()],
                last_played: Some(Timestamp(
                    now.0 - 20 * HOUR_MS - place as i64 * every_days * DAY_MS,
                )),
            })
            .collect()
    };
    let mut library = played(&picks.played, 6);
    let recent = library
        .iter()
        .take(RECENT)
        .map(|game| RecentGame {
            id: game.id,
            total_hours: game.total_hours,
            recent_hours: 7.5,
        })
        .collect();
    library.extend(picks.unplayed.iter().map(|&id| LibraryGame {
        id,
        total_hours: 0.0,
        last_played: None,
    }));

    SignalsReading {
        read_at: now,
        library,
        borrowed: played(&picks.borrowed, 40),
        recent,
        wishlist: Some(picks.wishlist.clone()),
        followed: Some(Vec::new()),
        wishlist_added: picks
            .wishlist
            .iter()
            .zip(1..)
            .map(|(&id, place)| (id, Timestamp(now.0 - place * 17 * DAY_MS)))
            .collect(),
        wishlist_read_at: Some(now),
        followed_read_at: Some(now),
    }
}

fn families_text(
    store: &Store,
    picks: &Picks,
    profile: &Profile,
    now: Timestamp,
) -> anyhow::Result<String> {
    let mut text = String::new();
    for family in profile.families {
        let games: Vec<u32> = store
            .games
            .iter()
            .filter(|game| {
                picks.played.contains(&game.id) && game.tags.iter().any(|tag| tag.id == family.tag)
            })
            .map(|game| game.id.0)
            .take(9)
            .collect();
        writeln!(text, "[families.{:?}]\ngames = {games:?}", family.name)?;
        if family.automatic {
            writeln!(text, "automatic = {:?}", day(now)?)?;
        }
    }

    Ok(text)
}

// Times made up from the id: the real ones are a table of their own.
fn playtime_file(games: &[Game]) -> Vec<u8> {
    const MEDIANS: [u32; 7] = [90, 260, 540, 960, 1500, 2700, 6600];

    let ids: BTreeSet<u32> = games.iter().map(|game| game.id.0).collect();
    let mut file = b"GPPLAYTM".to_vec();
    let times = ids.iter().flat_map(|id| {
        let median = MEDIANS[(id / 10 % 7) as usize];
        [median / 2, median, median * 2]
    });
    for word in [1, 20_261_218, ids.len() as u32]
        .into_iter()
        .chain(ids.iter().copied())
        .chain(times)
    {
        file.extend(word.to_le_bytes());
    }
    file
}

/// The folder and the key are one for the whole process: a test that changes them runs again
/// in a process of its own, and here only sees how it went.
#[cfg(test)]
pub(crate) fn alone(test: &str) -> bool {
    const ALONE: &str = "GAMEPALATE_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return true;
    }

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
    false
}

#[cfg(test)]
mod tests {
    use gamepalate_app::{
        Gamepalate, LooseningKind, MoreLikeOptions,
        discover::{Answer, DiscoverModel, Empty, Input, ListOptions},
        setup::{FirstRun, steam_accounts},
    };

    use super::*;

    fn folder(profile: &Profile) -> (tempfile::TempDir, Gamepalate) {
        let dir = tempfile::tempdir().unwrap();
        write_data_folder(dir.path(), profile, now()).unwrap();
        let gamepalate = Gamepalate::open(Some(dir.path().to_path_buf())).unwrap();
        (dir, gamepalate)
    }

    fn answer(
        gamepalate: &Gamepalate,
        model: &mut DiscoverModel,
        effects: gamepalate_app::discover::Effects,
    ) {
        let mut requests = effects.requests;
        while let Some(request) = requests.pop() {
            let answer: Answer = gamepalate.discover_answer(request);
            requests.extend(model.update(Input::Answer(answer)).requests);
        }
    }

    fn discover(gamepalate: &Gamepalate) -> DiscoverModel {
        let (mut model, effects) = DiscoverModel::open(gamepalate.discover_start(None));
        answer(gamepalate, &mut model, effects);
        model
    }

    #[test]
    fn the_file_has_only_whole_rows_and_no_game_twice() {
        let store = Store::read(now()).unwrap();
        let ids: BTreeSet<AppId> = store
            .games
            .iter()
            .map(|game| game.id)
            .chain(store.upcoming.iter().map(|game| game.id))
            .collect();

        assert_eq!(ids.len(), store.games.len() + store.upcoming.len());
        for tag in store.games.iter().flat_map(|game| &game.tags) {
            assert!(store.tags.contains_key(&tag.id), "{:?}", tag.id);
        }
    }

    #[test]
    fn the_dates_stay_new_and_upcoming_in_the_years_to_come() {
        let later = Timestamp(now().0 + 900 * DAY_MS);
        let store = Store::read(later).unwrap();

        let new = |game: &&Game| {
            game.release_date
                .is_some_and(|date| date.0 <= later.0 && later.0 - date.0 <= NEW_DAYS * DAY_MS)
        };
        assert!(store.games.iter().filter(new).count() >= 10);
        for date in store.upcoming.iter().filter_map(|game| game.release_date) {
            assert!(date > later);
            assert!(date.0 < later.0 + 4 * 365 * DAY_MS);
        }
    }

    #[test]
    fn the_three_profiles_open_with_what_they_say() {
        for (profile, families) in [(FULL, 6), (SCARCE, 1), (EMPTY, 0)] {
            let (dir, gamepalate) = folder(&profile);

            assert!(FirstRun::check(Some(dir.path().to_path_buf())).ready());
            assert_eq!(gamepalate.family_names().len(), families, "{profile:?}");
            assert_eq!(gamepalate.lists().len(), profile.lists.len());
            assert_eq!(gamepalate.has_upcoming_games(), profile.upcoming > 0);
            assert!(gamepalate.has_playtimes());
            assert_eq!(gamepalate.pending_update(), None);
            let library = gamepalate.library_view();
            let games = library.games.len();
            assert!(games >= profile.played, "{games} of {profile:?}");
        }
    }

    #[test]
    fn the_full_profile_opens_discover_on_a_game() {
        let (_dir, gamepalate) = folder(&FULL);

        let model = discover(&gamepalate);

        assert!(model.current().is_some());
        assert!(model.running_low().is_none());
    }

    #[test]
    fn a_narrow_filter_leaves_few_games() {
        let (_dir, gamepalate) = folder(&FULL);
        let mut model = discover(&gamepalate);
        let mut options = gamepalate.discover_options();
        options.filters.min_reviews = Some(100_000);

        let effects = model.update(Input::Search(ListOptions::Released(options)));
        answer(&gamepalate, &mut model, effects);

        let low = model.running_low().unwrap();
        assert!(low.left > 0);
        let kinds: Vec<LooseningKind> = low.loosenings.iter().map(|step| step.kind).collect();
        assert_eq!(kinds[0], LooseningKind::NewReleases);
        assert!(kinds.contains(&LooseningKind::MinReviews(50_000)));
    }

    #[test]
    fn with_every_game_voted_none_is_left() {
        let (_dir, gamepalate) = folder(&ALL_VOTED);

        let model = discover(&gamepalate);

        assert!(model.current().is_none());
        assert_eq!(model.running_low().unwrap().left, 0);
        assert!(matches!(model.empty(), Empty::Released { .. }));
    }

    #[test]
    fn more_like_this_has_games_to_show() {
        let (_dir, gamepalate) = folder(&FULL);
        let game = discover(&gamepalate).current().unwrap().id();

        let more = gamepalate
            .more_like(game, &MoreLikeOptions::default())
            .unwrap();

        assert!(more.rows.len() >= 20, "{}", more.rows.len());
        assert!(!more.rows[0].shared.is_empty());
    }

    #[tokio::test]
    async fn an_update_refuses_to_start() {
        let (dir, gamepalate) = folder(&SCARCE);
        let plan = gamepalate_app::refresh::Plan {
            prices: true,
            renewal: true,
        };

        let result = gamepalate_app::refresh::refresh(&gamepalate, plan, |_| {}).await;

        let error = result.err().unwrap().to_string();
        assert_eq!(error, gamepalate_app::SteamError::Studio.to_string());
        let updates = fs::read_dir(dir.path().join("archive")).unwrap().count();
        assert_eq!(updates, 1);
    }

    #[test]
    fn the_leftovers_go_away_and_the_folders_in_use_stay() {
        let temp = tempfile::tempdir().unwrap();
        let make = |name: &str| {
            let dir = temp.path().join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join("votes.toml"), "").unwrap();
            dir
        };
        let left = make(&format!("{PREFIX}a"));
        File::create(left.join(LOCK_FILE)).unwrap();
        let without_lock = make(&format!("{PREFIX}b"));
        let used = make(&format!("{PREFIX}c"));
        let lock = File::create(used.join(LOCK_FILE)).unwrap();
        lock.try_lock().unwrap();
        let other = make("gamepalate");

        remove_leftovers(temp.path(), LEFTOVER_AGE);
        assert!(left.exists() && without_lock.exists());

        remove_leftovers(temp.path(), Duration::ZERO);
        assert!(!left.exists() && !without_lock.exists());
        assert!(used.exists() && other.exists());
    }

    #[test]
    fn a_session_opens_its_folders_and_deletes_them() {
        if !alone("studio_data::tests::a_session_opens_its_folders_and_deletes_them") {
            return;
        }
        let mut session = Session::start().unwrap();
        let root = session.dir.path().to_path_buf();
        assert_eq!(gamepalate_app::studio::root(), root);

        let first = session
            .open(&Data::Ready(&FULL), ThemeChoice::Dark)
            .unwrap();
        let second = session
            .open(&Data::Ready(&EMPTY), ThemeChoice::Dark)
            .unwrap();

        assert!(first != second && second.starts_with(&root));
        assert_eq!(FirstRun::check(None).data_dir, Some(second.clone()));
        assert_eq!(Gamepalate::open(None).unwrap().data_dir(), second.as_path());
        assert_eq!(steam_accounts(&second)[0].steam_id, STEAM_ID);

        // Only the folders in use and the ones before them are there
        session
            .open(&Data::Ready(&EMPTY), ThemeChoice::Dark)
            .unwrap();
        assert!(!first.exists() && second.exists());
        assert!(!root.join("steam-1").exists() && root.join("steam-2").exists());

        drop(session);
        assert!(!root.exists());
    }

    #[test]
    fn the_steam_client_has_the_accounts_asked_for() {
        for accounts in 0..=3 {
            let dir = tempfile::tempdir().unwrap();
            write_steam_client(dir.path(), accounts).unwrap();

            let users = fs::read_to_string(dir.path().join("config/loginusers.vdf")).unwrap();
            assert_eq!(users.matches("PersonaName").count(), accounts);
        }
    }
}
