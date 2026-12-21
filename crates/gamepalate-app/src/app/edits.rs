use std::{
    path::Path,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

use gamepalate_core::{corrections::Corrections, families::Families, lists::Lists, votes::Votes};
use gamepalate_store::data_files::{DataFiles, DataFilesError};

use super::FAMILIES_FILE;
use crate::families::{CreatedFamilies, families_on_open};

/// What the user changes while the app runs, shared by every facade on the same folder: each
/// change saves the whole file from here, so two copies would save over each other.
///
/// Who takes more than one lock takes them in the order of the fields.
#[derive(Debug, Default)]
pub(super) struct Edits {
    votes: Mutex<Votes>,
    lists: Mutex<Lists>,
    corrections: Mutex<Corrections>,
    families: Mutex<Families>,
    gui_saving: Mutex<()>,
    revision: AtomicU64,
}

impl Edits {
    /// Reads the files of `dir` again, here and in `files`, with everything locked: no change
    /// falls between the reading and the use. Gives the families made now, if any.
    pub(super) fn load(
        &self,
        dir: &Path,
        files: &mut DataFiles,
    ) -> Result<Option<CreatedFamilies>, DataFilesError> {
        let mut votes = self.lock_votes();
        let mut lists = self.lock_lists();
        let mut corrections = self.lock_corrections();
        let mut families = self.lock_families();
        files.load_edits(dir)?;
        let created = families_on_open(
            &dir.join(FAMILIES_FILE),
            files,
            &jiff::Zoned::now().date().to_string(),
        );

        if *votes != files.votes
            || *lists != files.lists
            || *corrections != files.corrections
            || *families != files.families
        {
            self.changing();
            votes.clone_from(&files.votes);
            lists.clone_from(&files.lists);
            corrections.clone_from(&files.corrections);
            families.clone_from(&files.families);
        }
        Ok(created)
    }

    pub(super) fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    // The revision goes up before the change, so whoever reads it during the change sees it
    // too, and with the lock taken, so whoever holds the lock reads the revision of what it sees
    fn changing(&self) {
        self.revision.fetch_add(1, Ordering::SeqCst);
    }

    pub(super) fn write_votes(&self) -> MutexGuard<'_, Votes> {
        let votes = self.lock_votes();
        self.changing();
        votes
    }

    pub(super) fn write_lists(&self) -> MutexGuard<'_, Lists> {
        let lists = self.lock_lists();
        self.changing();
        lists
    }

    pub(super) fn write_corrections(&self) -> MutexGuard<'_, Corrections> {
        let corrections = self.lock_corrections();
        self.changing();
        corrections
    }

    pub(super) fn write_families(&self) -> MutexGuard<'_, Families> {
        let families = self.lock_families();
        self.changing();
        families
    }

    pub(super) fn lock_votes(&self) -> MutexGuard<'_, Votes> {
        locked(&self.votes)
    }

    pub(super) fn lock_lists(&self) -> MutexGuard<'_, Lists> {
        locked(&self.lists)
    }

    pub(super) fn lock_corrections(&self) -> MutexGuard<'_, Corrections> {
        locked(&self.corrections)
    }

    pub(super) fn lock_families(&self) -> MutexGuard<'_, Families> {
        locked(&self.families)
    }

    pub(super) fn lock_gui_settings(&self) -> MutexGuard<'_, ()> {
        locked(&self.gui_saving)
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
