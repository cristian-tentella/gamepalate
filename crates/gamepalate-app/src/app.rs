mod account;
mod browse;
mod config;
mod discover;
mod edits;
mod families;
mod game_order;
mod library;
mod lists;
mod media;
mod more_like;
mod refine;
mod votes;
mod votes_list;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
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
    data_files::{DataFiles, DataFilesError, load_without_edits},
    gui::{GuiSettings, load_gui_settings, save_gui_settings},
    signals::load_reading,
};

use crate::{
    capsules::CapsuleFinder,
    catalog_search::NameIndex,
    data_dir,
    details::StoreDetails,
    families::{CreatedFamilies, renamed_choice},
    images::{ImageCache, cache_dir},
    log::{audience_problem, failed, known_converted, playtime_problem},
};
pub use browse::BrowseRow;
use edits::Edits;
pub use lists::ListError;
pub use more_like::{MoreLike, MoreLikeOrder, MoreLikeRow};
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
    edits: Arc<Edits>,
    play_matches: Mutex<Option<(u64, HashMap<AppId, f64>)>>,
    buy_matches: Mutex<Option<(u64, HashMap<AppId, f64>)>>,
    /// When each game went in the wishlist, from the reading of the Signals.
    wishlist_added: BTreeMap<AppId, Timestamp>,
    created_families: Option<CreatedFamilies>,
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
        Gamepalate::open_with(dir, Arc::default())
    }

    /// Opens the folder again, after an update or a change of the settings. The new facade shares
    /// the votes, lists, corrections and families with this one: a change made through either is
    /// in both, so neither saves over the other.
    pub fn reopen(&self) -> Result<Gamepalate, OpenError> {
        Gamepalate::open_with(self.data_dir.clone(), Arc::clone(&self.edits))
    }

    fn open_with(dir: PathBuf, edits: Arc<Edits>) -> Result<Gamepalate, OpenError> {
        let mut files =
            load_without_edits(&dir).inspect_err(failed("could not read the data files"))?;
        let created_families = edits
            .load(&dir, &mut files)
            .inspect_err(failed("could not read the data files"))?;
        known_converted(files.known_converted);
        audience_problem(files.audience_problem.as_deref());
        playtime_problem(files.playtime_problem.as_deref());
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
            edits,
            play_matches: Mutex::new(None),
            buy_matches: Mutex::new(None),
            wishlist_added,
            created_families,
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
        self.edits.revision()
    }

    fn write_votes(&self) -> MutexGuard<'_, Votes> {
        self.edits.write_votes()
    }

    fn write_lists(&self) -> MutexGuard<'_, Lists> {
        self.edits.write_lists()
    }

    fn write_corrections(&self) -> MutexGuard<'_, Corrections> {
        self.edits.write_corrections()
    }

    fn write_families(&self) -> MutexGuard<'_, Families> {
        self.edits.write_families()
    }

    fn lock_votes(&self) -> MutexGuard<'_, Votes> {
        self.edits.lock_votes()
    }

    fn lock_lists(&self) -> MutexGuard<'_, Lists> {
        self.edits.lock_lists()
    }

    fn lock_corrections(&self) -> MutexGuard<'_, Corrections> {
        self.edits.lock_corrections()
    }

    fn lock_families(&self) -> MutexGuard<'_, Families> {
        self.edits.lock_families()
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
    use std::{
        fs,
        sync::atomic::{AtomicBool, Ordering},
    };

    use gamepalate_core::{
        catalog::{Catalog, Freshness},
        currency::Currency,
        lists::ListId,
        region::Region,
        votes::VoteKind,
    };
    use gamepalate_store::{
        catalog::write_catalog, corrections::load_corrections, families::load_families,
        lists::load_lists, votes::load_votes,
    };

    use super::*;
    use crate::{families::FamilyChange, library::GameCorrection};

    fn data_folder() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::new(
            Vec::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        );
        write_catalog(
            &dir.path().join("catalog.sqlite"),
            &catalog,
            &HashMap::new(),
        )
        .unwrap();
        fs::write(
            dir.path().join("config.toml"),
            "steam_id = \"76561198000000000\"\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("signals.json"),
            r#"{"readAt":0,"library":[],"recent":[],"wishlist":[],"followed":[]}"#,
        )
        .unwrap();
        dir
    }

    fn open(dir: &Path) -> Gamepalate {
        Gamepalate::open(Some(dir.to_path_buf())).unwrap()
    }

    fn vote(gamepalate: &Gamepalate, id: u32) {
        gamepalate
            .vote(AppId(id), VoteKind::WouldTry, false, false, None)
            .unwrap();
    }

    fn ids(votes: &Votes) -> Vec<u32> {
        votes.keys().map(|id| id.0).collect()
    }

    #[test]
    fn a_vote_from_the_facade_before_the_update_is_not_lost() {
        let dir = data_folder();
        let before = open(dir.path());
        vote(&before, 1);

        let after = before.reopen().unwrap();
        vote(&before, 2);
        vote(&after, 3);

        let saved = || load_votes(&dir.path().join("votes.toml")).unwrap().votes;
        assert_eq!(ids(&saved()), [1, 2, 3]);

        before.set_note(AppId(3), Some("co-op".into())).unwrap();
        after.remove_vote(AppId(1)).unwrap();
        before
            .save(AppId(2), SaveChange::Save, false, false, None)
            .unwrap();

        let saved = saved();
        assert_eq!(ids(&saved), [2, 3]);
        assert_eq!(saved[&AppId(3)].note.as_deref(), Some("co-op"));
        assert!(saved[&AppId(2)].saved);
        assert_eq!(*after.lock_votes(), saved);
        assert_eq!(*before.lock_votes(), saved);
    }

    #[test]
    fn votes_cast_while_the_folder_opens_again_are_kept() {
        let dir = data_folder();
        let before = open(dir.path());

        let reopened = AtomicBool::new(false);

        let (after, cast) = std::thread::scope(|scope| {
            let voting = scope.spawn(|| {
                let mut cast = 0;
                while !reopened.load(Ordering::SeqCst) {
                    cast += 1;
                    vote(&before, cast);
                }
                cast
            });
            let after = before.reopen();
            reopened.store(true, Ordering::SeqCst);
            (after.unwrap(), voting.join().unwrap())
        });
        vote(&after, cast + 1);

        let saved = load_votes(&dir.path().join("votes.toml")).unwrap().votes;
        assert_eq!(ids(&saved), (1..=cast + 1).collect::<Vec<_>>());
    }

    #[test]
    fn lists_corrections_and_families_are_the_same_before_and_after_the_update() {
        let dir = data_folder();
        let before = open(dir.path());
        let after = before.reopen().unwrap();
        let hidden = GameCorrection {
            multiplier: None,
            hidden: true,
        };

        before.create_list("Co-op").unwrap();
        after.create_list("On sale").unwrap();
        before.correct_game(AppId(1), hidden).unwrap();
        after.set_played_elsewhere(AppId(2), true).unwrap();
        before
            .change_families(&FamilyChange::HoldOut { game: AppId(1) })
            .unwrap();
        after
            .change_families(&FamilyChange::HoldOut { game: AppId(2) })
            .unwrap();

        let lists = load_lists(&dir.path().join("lists.toml")).unwrap();
        assert_eq!(
            lists,
            Lists::from([(ListId(1), "Co-op".into()), (ListId(2), "On sale".into())])
        );
        let corrections = load_corrections(&dir.path().join("corrections.toml")).unwrap();
        assert!(corrections.hidden_games.contains(&AppId(1)));
        assert!(corrections.played_elsewhere.contains(&AppId(2)));
        let families = load_families(&dir.path().join(FAMILIES_FILE)).unwrap();
        for gamepalate in [&before, &after] {
            assert_eq!(gamepalate.lists(), lists);
            assert_eq!(*gamepalate.lock_corrections(), corrections);
            assert_eq!(*gamepalate.lock_families(), families);
        }
    }

    #[test]
    fn opening_again_reads_what_another_program_wrote() {
        let dir = data_folder();
        let before = open(dir.path());
        vote(&before, 1);
        let revision = before.revision();

        let same = before.reopen().unwrap();
        assert_eq!(same.revision(), revision);

        vote(&open(dir.path()), 2);
        let after = before.reopen().unwrap();
        assert_eq!(ids(&after.lock_votes()), [1, 2]);
        assert!(before.revision() > revision);
    }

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
