mod account;
mod browse;
mod config;
mod discover;
mod families;
mod game_order;
mod library;
mod lists;
mod media;
mod refine;
mod votes;
mod votes_list;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use gamepalate_core::{
    corrections::Corrections,
    families::Families,
    filters::TagNameError,
    game::UpcomingGame,
    game_vector::{GameVector, game_vectors},
    ids::AppId,
    lists::Lists,
    playtime::{PlaytimeBand, playtime_band},
    search::{
        Continuation, Recommendation, SearchError, SearchInputs, SearchOptions, recommend,
        recommend_from,
    },
    timestamp::Timestamp,
    upcoming::{UpcomingList, UpcomingOptions, upcoming},
    votes::Votes,
};
use gamepalate_steam::{
    images::{ImageDownloader, ImageError},
    transport::{SteamError, Transport},
};
use gamepalate_store::{
    data_files::{DataFiles, DataFilesError, load_data_files},
    gui::{GuiSettings, load_gui_settings, save_gui_settings},
    signals::load_reading,
};

use crate::{
    capsules::CapsuleFinder,
    catalog_search::NameIndex,
    data_dir,
    details::StoreDetails,
    families::{CreatedFamilies, families_on_open, renamed_choice},
    images::{ImageCache, cache_dir},
    log::{audience_problem, failed, known_converted, playtime_problem},
};
pub use browse::BrowseRow;
pub use lists::ListError;
pub use refine::{RefineGame, RefineList, RefineLists};
pub use votes::{
    MAX_NOTE_CHARS, NoteError, SaveChange, SaveError, VoteError, VotedGame, note_text,
};
pub use votes_list::{BetsSummary, SectionOf, VotesCounts, VotesEmpty, VotesList, VotesSection};

pub(crate) const GUI_FILE: &str = "gui.toml";
const FAMILIES_FILE: &str = "families.toml";

#[derive(Debug)]
pub struct Gamepalate {
    data_dir: PathBuf,
    files: DataFiles,
    votes: Mutex<Votes>,
    lists: Mutex<Lists>,
    corrections: Mutex<Corrections>,
    families: Mutex<Families>,
    revision: AtomicU64,
    play_matches: Mutex<Option<(u64, HashMap<AppId, f64>)>>,
    buy_matches: Mutex<Option<(u64, HashMap<AppId, f64>)>>,
    /// When each game went in the wishlist, from the reading of the Signals.
    wishlist_added: BTreeMap<AppId, Timestamp>,
    created_families: Option<CreatedFamilies>,
    gui_saving: Mutex<()>,
    vectors: Vec<GameVector>,
    names: NameIndex,
    images: Arc<ImageCache>,
    store: Arc<StoreDetails>,
    capsules: Arc<CapsuleFinder>,
}

impl Gamepalate {
    pub fn open(data_dir: Option<PathBuf>) -> Result<Gamepalate, OpenError> {
        let dir = data_dir
            .or_else(data_dir::resolve)
            .ok_or(OpenError::DataDirNotFound)?;
        let mut files =
            load_data_files(&dir).inspect_err(failed("could not read the data files"))?;
        known_converted(files.known_converted);
        audience_problem(files.audience_problem.as_deref());
        playtime_problem(files.playtime_problem.as_deref());
        let created_families = families_on_open(
            &dir.join(FAMILIES_FILE),
            &mut files,
            &jiff::Zoned::now().date().to_string(),
        );
        let vectors = game_vectors(&files.catalog);
        let wishlist_added = load_reading(&dir.join("signals.json"))
            .map(|reading| reading.wishlist_added)
            .unwrap_or_default();
        let names = NameIndex::new(&files.catalog);
        let images = ImageCache::new(cache_dir(), ImageDownloader::new()?);

        let store = StoreDetails::new(
            Transport::new(None)?.with_interval(Duration::ZERO),
            Transport::new(None)?,
            files.config.region,
        );
        let capsules = CapsuleFinder::new(
            Transport::new(None)?.with_interval(Duration::ZERO),
            files.config.region,
            files
                .signals
                .ids()
                .into_iter()
                .chain(files.corrections.played_elsewhere.iter().copied())
                .collect::<BTreeSet<AppId>>()
                .into_iter()
                .collect(),
        );

        Ok(Gamepalate {
            data_dir: dir,
            votes: Mutex::new(files.votes.clone()),
            lists: Mutex::new(files.lists.clone()),
            corrections: Mutex::new(files.corrections.clone()),
            families: Mutex::new(files.families.clone()),
            revision: AtomicU64::new(0),
            play_matches: Mutex::new(None),
            buy_matches: Mutex::new(None),
            wishlist_added,
            created_families,
            gui_saving: Mutex::new(()),
            files,
            vectors,
            names,
            images: Arc::new(images),
            store: Arc::new(store),
            capsules: Arc::new(capsules),
        })
    }

    pub fn recommend(&self, options: &SearchOptions) -> Result<Recommendation, RecommendError> {
        self.with_inputs(|inputs| {
            recommend(
                inputs,
                options,
                Timestamp(jiff::Timestamp::now().as_millisecond()),
            )
        })
        .map_err(RecommendError)
        .inspect_err(failed("could not recommend"))
    }

    pub fn recommend_after(
        &self,
        options: &SearchOptions,
        continuation: &Continuation,
    ) -> Result<Recommendation, RecommendError> {
        self.with_inputs(|inputs| {
            recommend_from(
                inputs,
                options,
                continuation.clone(),
                Timestamp(jiff::Timestamp::now().as_millisecond()),
            )
        })
        .map_err(RecommendError)
        .inspect_err(failed("could not recommend"))
    }

    /// The first page of the upcoming games for Discover.
    pub fn upcoming(&self, options: &UpcomingOptions) -> Result<UpcomingList, RecommendError> {
        self.upcoming_after(options, &HashSet::new())
    }

    /// The page of the upcoming games after `shown`, the games of the pages before.
    pub fn upcoming_after(
        &self,
        options: &UpcomingOptions,
        shown: &HashSet<AppId>,
    ) -> Result<UpcomingList, RecommendError> {
        self.with_inputs(|inputs| {
            upcoming(
                inputs,
                options,
                shown,
                Timestamp(jiff::Timestamp::now().as_millisecond()),
            )
        })
        .map_err(RecommendError)
        .inspect_err(failed("could not list the upcoming games"))
    }

    /// Whether the catalog has upcoming games at all: a catalog from before 0.37.0 has none until
    /// the next update builds it again.
    pub fn has_upcoming_games(&self) -> bool {
        !self.files.catalog.upcoming().is_empty()
    }

    /// A game still to come out, with the price of today if it has one.
    pub fn upcoming_game(&self, id: AppId) -> Option<UpcomingGame> {
        let now = Timestamp(jiff::Timestamp::now().as_millisecond());
        self.files
            .catalog
            .upcoming_game(id)
            .map(|game| UpcomingGame {
                price: game.price.map(|price| price.as_of(now)),
                ..game.clone()
            })
    }

    /// How long people typically play the game, from `playtime.bin`. `None` without the file or
    /// without the game in it.
    pub fn playtime_band(&self, id: AppId) -> Option<PlaytimeBand> {
        self.files
            .catalog
            .playtimes()
            .get(id)
            .map(|minutes| playtime_band(minutes.median))
    }

    /// Whether `playtime.bin` is there: without it the lists can't be filtered by playtime.
    pub fn has_playtimes(&self) -> bool {
        !self.files.catalog.playtimes().is_empty()
    }

    /// Whether `other` has the same table of playtimes: with another one a list filtered by
    /// playtime is out of date.
    pub fn same_playtimes(&self, other: &Gamepalate) -> bool {
        self.files.catalog.playtimes() == other.files.catalog.playtimes()
    }

    /// Goes up at every change of the votes, lists, corrections or families: what a page made of them
    /// before is out of date.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    // The revision goes up before the change, so whoever reads it during the change sees it
    // too, and with the lock taken, so whoever holds the lock reads the revision of what it sees
    fn write_votes(&self) -> MutexGuard<'_, Votes> {
        let votes = self.lock_votes();
        self.revision.fetch_add(1, Ordering::SeqCst);
        votes
    }

    // Taken after the votes, when both are needed
    fn write_lists(&self) -> MutexGuard<'_, Lists> {
        let lists = self.lock_lists();
        self.revision.fetch_add(1, Ordering::SeqCst);
        lists
    }

    fn write_corrections(&self) -> MutexGuard<'_, Corrections> {
        let corrections = self.lock_corrections();
        self.revision.fetch_add(1, Ordering::SeqCst);
        corrections
    }

    fn write_families(&self) -> MutexGuard<'_, Families> {
        let families = self.lock_families();
        self.revision.fetch_add(1, Ordering::SeqCst);
        families
    }

    fn lock_votes(&self) -> MutexGuard<'_, Votes> {
        self.votes
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_lists(&self) -> MutexGuard<'_, Lists> {
        self.lists
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_corrections(&self) -> MutexGuard<'_, Corrections> {
        self.corrections
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_families(&self) -> MutexGuard<'_, Families> {
        self.families
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn with_inputs<R>(&self, f: impl FnOnce(&SearchInputs) -> R) -> R {
        let votes = self.lock_votes();
        let corrections = self.lock_corrections();
        let families = self.lock_families();
        f(&SearchInputs {
            votes: &votes,
            corrections: &corrections,
            families: &families,
            ..self.files.search_inputs(&self.vectors)
        })
    }

    // The played games of the day the families were made, to tell later how many are new.
    fn remember_played(&self, played: &[AppId]) -> Option<Option<Vec<AppId>>> {
        let mut before = None;
        let _ = self.change_gui_settings(|settings| {
            before = Some(settings.families_played.replace(played.to_vec()));
        });
        before
    }

    // The family chosen in Discover follows a rename, or goes back to all when it is gone.
    fn follow_renamed(&self, renamed: &[(String, Option<String>)]) -> Option<Option<String>> {
        let mut discover_family = None;
        if !renamed.is_empty() {
            let _ = self.change_gui_settings(|settings| {
                let choice = renamed_choice(&settings.search.family, renamed);
                if choice != settings.search.family {
                    discover_family = Some(std::mem::replace(&mut settings.search.family, choice));
                }
            });
        }
        discover_family
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("could not find the user data folder: set GAMEPALATE_DATA_DIR")]
    DataDirNotFound,

    #[error(transparent)]
    DataFiles(#[from] DataFilesError),

    #[error(transparent)]
    Images(#[from] ImageError),

    #[error(transparent)]
    Steam(#[from] SteamError),
}

impl OpenError {
    pub fn unreadable_catalog(&self) -> bool {
        matches!(self, OpenError::DataFiles(DataFilesError::Catalog(_)))
    }
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("{}", search_error_text(.0))]
pub struct RecommendError(pub SearchError);

fn search_error_text(error: &SearchError) -> String {
    match error {
        SearchError::FamilyNotFound { name, families } => format!(
            "no family named \"{name}\": the families are {}",
            families.join(", ")
        ),
        SearchError::TagName(TagNameError::NotFound(name)) => format!("no tag named \"{name}\""),
        SearchError::TagName(TagNameError::Ambiguous(name)) => {
            format!("more than one tag matches \"{name}\": write the full name")
        }
        SearchError::EmptySignalsProfile => {
            "the signals give an empty profile: no game above the hours threshold has tags"
                .to_string()
        }
    }
}

pub(crate) fn change_settings(
    path: &Path,
    change: impl FnOnce(&mut GuiSettings),
) -> std::io::Result<()> {
    let mut settings = load_gui_settings(path);
    change(&mut settings);
    save_gui_settings(path, &settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_existing_families_when_one_is_missing() {
        let error = RecommendError(SearchError::FamilyNotFound {
            name: "Puzzle".to_string(),
            families: vec!["Roguelike".to_string(), "Strategy".to_string()],
        });

        assert_eq!(
            error.to_string(),
            "no family named \"Puzzle\": the families are Roguelike, Strategy"
        );
    }

    #[test]
    fn asks_for_the_full_name_of_an_ambiguous_tag() {
        let error = RecommendError(SearchError::TagName(TagNameError::Ambiguous(
            "rogue".to_string(),
        )));

        assert_eq!(
            error.to_string(),
            "more than one tag matches \"rogue\": write the full name"
        );
    }
}
