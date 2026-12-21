use std::{path::Path, sync::Arc};

use gamepalate_core::{
    catalog::Catalog, config::Config, corrections::Corrections, families::Families,
    game_vector::GameVector, lists::Lists, off_catalog::OffCatalogGames, search::SearchInputs,
    signals::Signals, votes::Votes,
};

use crate::{
    audience::{AUDIENCE_FILE, load_audience},
    catalog::{CatalogError, load_catalog},
    config::{ConfigError, load_config},
    corrections::{CorrectionsError, load_corrections},
    families::{FamiliesError, load_families},
    known::{KnownConverted, convert_known},
    lists::{ListsError, load_lists},
    off_catalog::load_off_catalog_games,
    playtime::{PLAYTIME_FILE, load_playtimes},
    signals::{SignalsError, load_signals},
    votes::{ReadVotes, VotesError, load_votes},
};

#[derive(Debug, thiserror::Error)]
pub enum DataFilesError {
    #[error(transparent)]
    Config(#[from] ConfigError),

    #[error(transparent)]
    Catalog(#[from] CatalogError),

    #[error(transparent)]
    Corrections(#[from] CorrectionsError),

    #[error(transparent)]
    Families(#[from] FamiliesError),

    #[error(transparent)]
    Signals(#[from] SignalsError),

    #[error(transparent)]
    Votes(#[from] VotesError),

    #[error(transparent)]
    Lists(#[from] ListsError),

    #[error("the vote for {appid} has list {list}, which is not in lists.toml")]
    UnknownList { appid: u32, list: u32 },
}

#[derive(Debug, Clone)]
pub struct DataFiles {
    pub config: Config,
    pub catalog: Catalog,
    pub corrections: Corrections,
    pub families: Families,
    pub signals: Signals,
    pub votes: Votes,
    pub lists: Lists,
    pub off_catalog: OffCatalogGames,
    pub known_converted: Option<KnownConverted>,
    pub audience_problem: Option<String>,
    pub playtime_problem: Option<String>,
}

pub fn load_data_files(dir: &Path) -> Result<DataFiles, DataFilesError> {
    let mut files = load_without_edits(dir)?;
    files.load_edits(dir)?;
    Ok(files)
}

/// The data files without the votes, lists, corrections and families, which are empty until
/// [`DataFiles::load_edits`]: the catalog takes a while, and the user may change those meanwhile.
pub fn load_without_edits(dir: &Path) -> Result<DataFiles, DataFilesError> {
    let config = load_config(&dir.join("config.toml"))?;
    let signals = load_signals(&dir.join("signals.json"))?;

    without_edits(dir, config, signals)
}

pub fn load_data_files_with(
    dir: &Path,
    config: Config,
    signals: Signals,
) -> Result<DataFiles, DataFilesError> {
    let mut files = without_edits(dir, config, signals)?;
    files.load_edits(dir)?;
    Ok(files)
}

fn without_edits(
    dir: &Path,
    config: Config,
    signals: Signals,
) -> Result<DataFiles, DataFilesError> {
    let mut catalog = load_catalog(&dir.join("catalog.sqlite"))?;
    let audience_problem = match load_audience(&dir.join(AUDIENCE_FILE)) {
        Ok(Some(audience)) => {
            catalog = catalog.with_audience(Arc::new(audience));
            None
        }
        Ok(None) => None,
        Err(error) => Some(error.to_string()),
    };
    let playtime_problem = match load_playtimes(&dir.join(PLAYTIME_FILE)) {
        Ok(Some(playtimes)) => {
            catalog = catalog.with_playtimes(Arc::new(playtimes));
            None
        }
        Ok(None) => None,
        Err(error) => Some(error.to_string()),
    };
    let off_catalog = load_off_catalog_games(&dir.join("off-catalog-tags.json"));

    Ok(DataFiles {
        config,
        catalog,
        corrections: Corrections::default(),
        families: Families::default(),
        signals,
        votes: Votes::default(),
        lists: Lists::default(),
        off_catalog,
        known_converted: None,
        audience_problem,
        playtime_problem,
    })
}

// An id that lists.toml lacks would leave the game in a list without a name.
fn check_lists(votes: &Votes, lists: &Lists) -> Result<(), DataFilesError> {
    for (id, vote) in votes {
        if let Some(list) = vote.lists.iter().find(|list| !lists.contains_key(list)) {
            return Err(DataFilesError::UnknownList {
                appid: id.0,
                list: list.0,
            });
        }
    }
    Ok(())
}

impl DataFiles {
    /// Reads what the user changes: the votes, lists, corrections and families.
    pub fn load_edits(&mut self, dir: &Path) -> Result<(), DataFilesError> {
        self.corrections = load_corrections(&dir.join("corrections.toml"))?;
        self.families = load_families(&dir.join("families.toml"))?;
        let ReadVotes { votes, known } = load_votes(&dir.join("votes.toml"))?;
        self.votes = votes;
        self.lists = load_lists(&dir.join("lists.toml"))?;
        check_lists(&self.votes, &self.lists)?;
        self.known_converted = convert_known(dir, &known, self)?;
        Ok(())
    }

    pub fn search_inputs<'a>(&'a self, game_vectors: &'a [GameVector]) -> SearchInputs<'a> {
        SearchInputs {
            catalog: &self.catalog,
            game_vectors,
            signals: &self.signals,
            votes: &self.votes,
            corrections: &self.corrections,
            families: &self.families,
            off_catalog: &self.off_catalog,
            config: &self.config,
        }
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_core::{
        ids::AppId,
        lists::ListId,
        votes::{Vote, VoteKind},
    };

    use super::*;

    fn saved_in(lists: &[u32]) -> Votes {
        Votes::from([(
            AppId(620),
            Vote {
                saved: true,
                lists: lists.iter().copied().map(ListId).collect(),
                ..Vote::new(VoteKind::WouldTry, "2026-11-25")
            },
        )])
    }

    #[test]
    fn every_list_of_a_vote_is_in_the_lists_file() {
        let lists = Lists::from([(ListId(2), "Co-op".to_string())]);

        assert!(check_lists(&saved_in(&[2]), &lists).is_ok());
        let error = check_lists(&saved_in(&[2, 9]), &lists).unwrap_err();
        assert!(matches!(
            error,
            DataFilesError::UnknownList {
                appid: 620,
                list: 9
            }
        ));
        assert_eq!(
            error.to_string(),
            "the vote for 620 has list 9, which is not in lists.toml"
        );
    }

    fn folder_with_catalog() -> tempfile::TempDir {
        use gamepalate_core::{
            catalog::{Catalog, Freshness},
            currency::Currency,
            region::Region,
            timestamp::Timestamp,
        };
        use std::collections::{BTreeMap, HashMap};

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
        crate::catalog::write_catalog(
            &dir.path().join("catalog.sqlite"),
            &catalog,
            &HashMap::new(),
        )
        .unwrap();
        dir
    }

    fn load_with_signals(dir: &Path) -> DataFiles {
        let signals = Signals {
            read_at: gamepalate_core::timestamp::Timestamp(0),
            library: Vec::new(),
            borrowed: Vec::new(),
            recent: Vec::new(),
            wishlist: Vec::new(),
            followed: Vec::new(),
        };
        load_data_files_with(dir, Config::default(), signals).unwrap()
    }

    fn audience_file() -> Vec<u8> {
        let mut bytes = b"GPAUDIEN".to_vec();
        for word in [1u32, 20261212, 1, 1, 620] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(0.25f32.to_le_bytes());
        bytes
    }

    #[test]
    fn without_the_audience_file_the_table_is_empty_and_nothing_is_said() {
        let dir = folder_with_catalog();

        let files = load_with_signals(dir.path());

        assert!(files.catalog.audience().is_empty());
        assert_eq!(files.audience_problem, None);
    }

    #[test]
    fn the_audience_file_is_attached_to_the_catalog() {
        let dir = folder_with_catalog();
        std::fs::write(dir.path().join(AUDIENCE_FILE), audience_file()).unwrap();

        let files = load_with_signals(dir.path());

        assert_eq!(
            files
                .catalog
                .audience()
                .get(gamepalate_core::ids::AppId(620)),
            Some(&[0.25][..])
        );
        assert_eq!(files.audience_problem, None);
    }

    #[test]
    fn a_broken_audience_file_leaves_the_table_empty_and_says_why() {
        let dir = folder_with_catalog();
        let bytes = audience_file();
        std::fs::write(dir.path().join(AUDIENCE_FILE), &bytes[..bytes.len() - 2]).unwrap();

        let files = load_with_signals(dir.path());

        assert!(files.catalog.audience().is_empty());
        assert!(files.audience_problem.is_some());
    }

    #[test]
    fn playtimes_are_empty_without_a_file_and_with_a_broken_one_and_the_audience_goes_on() {
        let dir = folder_with_catalog();
        let files = load_with_signals(dir.path());
        assert!(files.catalog.playtimes().is_empty());
        assert_eq!(files.playtime_problem, None);

        let mut good = b"GPPLAYTM".to_vec();
        for word in [1u32, 20261218, 1, 620, 60, 120, 300] {
            good.extend(word.to_le_bytes());
        }
        std::fs::write(dir.path().join(PLAYTIME_FILE), &good).unwrap();
        let files = load_with_signals(dir.path());
        assert_eq!(files.catalog.playtimes().len(), 1);
        assert_eq!(files.playtime_problem, None);

        std::fs::write(dir.path().join(PLAYTIME_FILE), &good[..good.len() - 2]).unwrap();
        std::fs::write(dir.path().join(AUDIENCE_FILE), audience_file()).unwrap();
        let files = load_with_signals(dir.path());
        assert!(files.catalog.playtimes().is_empty());
        assert!(files.playtime_problem.is_some());
        assert_eq!(files.audience_problem, None);
        assert_eq!(files.catalog.audience().len(), 1);
    }
}
