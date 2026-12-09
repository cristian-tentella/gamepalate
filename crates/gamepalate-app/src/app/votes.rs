use std::{
    cmp::Reverse,
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use gamepalate_core::{
    catalog::Catalog,
    filters::{FilterContext, FilterOptions, chosen_filters, first_failed, owned_games},
    game::{Price, ReleasePrecision, Reviews},
    ids::AppId,
    lists::{ListId, Lists},
    off_catalog::OffCatalogGames,
    search::SearchInputs,
    taste::game_name,
    timestamp::Timestamp,
    votes::{Vote, VoteKind, Votes, cast, cast_in_last_day, standing},
};
use gamepalate_store::votes::{VotesError, remove_vote, save_votes};

use super::{Gamepalate, RecommendError};
use crate::log::failed;

#[derive(Debug, Clone, PartialEq)]
pub struct VotedGame {
    pub id: AppId,
    pub name: String,
    pub vote: Vote,
    pub price: Option<Price>,
    pub reviews: Option<Reviews>,
    pub store_url: String,
    /// In the library, borrowed, played recently or played elsewhere.
    pub owned: bool,
    pub release_date: Option<Timestamp>,
    /// How much of the date Steam shows: the whole day for a game already out.
    pub release_precision: ReleasePrecision,
    /// Still to come out: it has a date and no reviews.
    pub upcoming: bool,
}

impl VotedGame {
    /// A game you have cannot be saved, and S leaves it alone.
    pub fn may_save(&self) -> bool {
        !self.owned
    }
}

#[derive(Debug, thiserror::Error)]
#[error("could not save the vote in {}", path.display())]
pub struct VoteError {
    pub(super) path: PathBuf,
    #[source]
    pub(super) source: VotesError,
}

/// Why the note of a vote did not change.
#[derive(Debug, thiserror::Error)]
pub enum NoteError {
    #[error("only a game with a vote can have a note")]
    NoVote,
    #[error(transparent)]
    Vote(#[from] VoteError),
}

/// What changes in Save on a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveChange {
    Save,
    /// Unsaves the game, and takes it out of every list.
    Unsave,
    /// Puts the game in the list, which saves it.
    AddTo(ListId),
    /// Takes the game out of the list. It stays saved.
    RemoveFrom(ListId),
}

impl SaveChange {
    pub fn saves(self) -> bool {
        matches!(self, SaveChange::Save | SaveChange::AddTo(_))
    }
}

/// Why Save did not change.
#[derive(Debug, thiserror::Error)]
pub enum SaveError {
    #[error("a game you have cannot be saved")]
    Owned,
    #[error("the list is gone")]
    NoList,
    #[error(transparent)]
    Vote(#[from] VoteError),
}

fn saved_vote(
    path: &Path,
    votes: &Votes,
    id: AppId,
    vote: Vote,
    name: impl Fn(AppId) -> Option<String>,
) -> Result<Votes, VoteError> {
    let mut changed = votes.clone();
    cast(&mut changed, id, vote);
    save_votes(path, &changed, name).map_err(|source| VoteError {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(changed)
}

/// The votes with the note of `id` set to `note`, normalized; without a vote, nothing is saved.
fn noted_vote(
    path: &Path,
    votes: &Votes,
    id: AppId,
    note: Option<String>,
    name: impl Fn(AppId) -> Option<String>,
) -> Result<Votes, NoteError> {
    let vote = votes.get(&id).ok_or(NoteError::NoVote)?;
    let mut changed = votes.clone();
    changed.insert(
        id,
        Vote {
            note: note.as_deref().and_then(note_text),
            ..vote.clone()
        },
    );
    save_votes(path, &changed, name).map_err(|source| VoteError {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(changed)
}

/// The votes with `change` made to Save on `id`. Save needs a Would try: the game gets
/// `new_vote`, a Would try, when it has none that counts. Unsaving takes the game out of
/// its lists; leaving its last list keeps it saved. A game you have cannot be saved, nor put in a
/// list. Without a change, or with an error, nothing is saved.
#[allow(clippy::too_many_arguments)]
fn saved_change(
    path: &Path,
    votes: &Votes,
    lists: &Lists,
    id: AppId,
    change: SaveChange,
    owned: bool,
    new_vote: Vote,
    name: impl Fn(AppId) -> Option<String>,
) -> Result<Votes, SaveError> {
    if change.saves() && owned {
        return Err(SaveError::Owned);
    }
    if let SaveChange::AddTo(list) = change
        && !lists.contains_key(&list)
    {
        return Err(SaveError::NoList);
    }
    let now = new_vote.at.unwrap_or(Timestamp(0));
    let mut changed = votes.clone();
    match standing(votes, id, now) {
        Some(vote) if vote.kind == VoteKind::WouldTry => {
            let mut saved = vote.clone();
            match change {
                SaveChange::Save => saved.saved = true,
                SaveChange::Unsave => {
                    saved.saved = false;
                    saved.lists.clear();
                }
                SaveChange::AddTo(list) => {
                    saved.saved = true;
                    saved.lists.insert(list);
                }
                SaveChange::RemoveFrom(list) => {
                    saved.lists.remove(&list);
                }
            }
            if new_vote.note.is_some() {
                saved.note = new_vote.note.clone();
            }
            if saved == *vote {
                return Ok(changed);
            }
            changed.insert(id, saved);
        }
        _ if change.saves() => cast(
            &mut changed,
            id,
            Vote {
                kind: VoteKind::WouldTry,
                saved: true,
                lists: match change {
                    SaveChange::AddTo(list) => [list].into(),
                    _ => Default::default(),
                },
                ..new_vote
            },
        ),
        _ => return Ok(changed),
    }
    save_votes(path, &changed, name).map_err(|source| VoteError {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(changed)
}

/// The lists of `id`, None when it is not saved.
fn lists_of_saved(votes: &Votes, id: AppId, now: Timestamp) -> Option<BTreeSet<ListId>> {
    standing(votes, id, now)
        .filter(|vote| vote.saved)
        .map(|vote| vote.lists.clone())
}

pub(super) fn voted_games(
    votes: &Votes,
    catalog: &Catalog,
    off_catalog: &OffCatalogGames,
    owned: &BTreeSet<AppId>,
    now: Timestamp,
) -> Vec<VotedGame> {
    let mut games: Vec<VotedGame> = votes
        .iter()
        .map(|(&id, vote)| {
            let game = catalog.game(id);
            let upcoming = catalog.upcoming_game(id);
            VotedGame {
                id,
                name: game_name(id, catalog, off_catalog),
                vote: vote.clone(),
                price: game
                    .map(|game| game.price)
                    .or_else(|| upcoming.and_then(|game| game.price))
                    .map(|price| price.as_of(now)),
                reviews: game.map(|game| game.reviews),
                store_url: format!("https://store.steampowered.com/app/{}/", id.0),
                owned: owned.contains(&id),
                release_date: game
                    .and_then(|game| game.release_date)
                    .or_else(|| upcoming.and_then(|game| game.release_date)),
                release_precision: upcoming
                    .map_or(ReleasePrecision::Day, |game| game.release_precision),
                upcoming: upcoming.is_some(),
            }
        })
        .collect();
    games.sort_by_cached_key(|game| (Reverse(game.vote.date.clone()), game.name.to_lowercase()));
    games
}

/// The voted games the chosen filters leave in. Without filters, all of them; with one, only
/// the games of the Catalog, since the others have no price, reviews or tags to judge.
pub(super) fn votes_passing(
    inputs: &SearchInputs,
    options: &FilterOptions,
    now: Timestamp,
) -> Result<BTreeSet<AppId>, RecommendError> {
    games_passing(inputs, inputs.votes.keys().copied(), options, now)
}

/// The games among `games` that the chosen filters leave in, as [`votes_passing`] does.
pub(super) fn games_passing(
    inputs: &SearchInputs,
    games: impl Iterator<Item = AppId>,
    options: &FilterOptions,
    now: Timestamp,
) -> Result<BTreeSet<AppId>, RecommendError> {
    let filters =
        chosen_filters(options, inputs.catalog).map_err(|error| RecommendError(error.into()))?;
    if filters.is_empty() {
        return Ok(games.collect());
    }
    let context = FilterContext::new(
        inputs.signals,
        inputs.families,
        inputs.votes,
        inputs.corrections,
    );
    Ok(games
        .filter(|&id| {
            inputs
                .catalog
                .game(id)
                .is_some_and(|game| first_failed(game, &filters, &context, now).is_none())
        })
        .collect())
}

/// The most characters of a note.
pub const MAX_NOTE_CHARS: usize = 140;

/// A note as it is kept: one line, trimmed, cut at [`MAX_NOTE_CHARS`] characters. None when
/// nothing is left, which is no note.
pub fn note_text(text: &str) -> Option<String> {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let note: String = line.chars().take(MAX_NOTE_CHARS).collect();
    let note = note.trim_end();
    (!note.is_empty()).then(|| note.to_string())
}

impl Gamepalate {
    /// `searched` marks a vote given to a game looked up by name rather than recommended.
    /// `note` is kept as it is given (see [`note_text`]); without one, the note the game had stays.
    pub fn vote(
        &self,
        id: AppId,
        kind: VoteKind,
        bet: bool,
        searched: bool,
        note: Option<String>,
    ) -> Result<(), VoteError> {
        let mut votes = self.write_votes();
        let now = jiff::Zoned::now();
        let date = now.date().to_string();
        let at = Timestamp(now.timestamp().as_millisecond());
        *votes = saved_vote(
            &self.data_dir.join("votes.toml"),
            &votes,
            id,
            Vote {
                at: Some(at),
                bet,
                searched,
                note,
                ..Vote::new(kind, &date)
            },
            |id| self.saved_name(id),
        )
        .inspect_err(failed("could not save the vote"))?;
        Ok(())
    }

    /// Saves a game or unsaves it, or puts the game in a list or takes it out. A
    /// Save needs a Would try: a game with another vote or none gets one, with `bet` and
    /// `searched` as `vote` would give it. Unsaving leaves the Would try and empties
    /// the lists; leaving the last list keeps it saved. A game you have cannot be saved nor put in a
    /// list, and nothing is saved.
    pub fn save(
        &self,
        id: AppId,
        change: SaveChange,
        bet: bool,
        searched: bool,
        note: Option<String>,
    ) -> Result<(), SaveError> {
        let owned = change.saves()
            && self.with_inputs(|inputs| {
                owned_games(inputs.signals, inputs.corrections).contains(&id)
            });
        let mut votes = self.write_votes();
        let lists = self.lock_lists();
        let now = jiff::Zoned::now();
        let new_vote = Vote {
            at: Some(Timestamp(now.timestamp().as_millisecond())),
            bet,
            searched,
            note,
            ..Vote::new(VoteKind::WouldTry, &now.date().to_string())
        };
        *votes = saved_change(
            &self.data_dir.join("votes.toml"),
            &votes,
            &lists,
            id,
            change,
            owned,
            new_vote,
            |id| self.saved_name(id),
        )
        .inspect_err(failed("could not change the saved game"))?;
        Ok(())
    }

    /// Changes the note of the game's vote, and takes it off when `note` is None or empty. The
    /// game needs a vote, or nothing is saved.
    pub fn set_note(&self, id: AppId, note: Option<String>) -> Result<(), NoteError> {
        let mut votes = self.write_votes();
        *votes = noted_vote(&self.data_dir.join("votes.toml"), &votes, id, note, |id| {
            self.saved_name(id)
        })
        .inspect_err(failed("could not save the note"))?;
        Ok(())
    }

    /// Takes the vote off the game, which goes back to having none. Without a vote, nothing changes.
    pub fn remove_vote(&self, id: AppId) -> Result<(), VoteError> {
        let mut votes = self.write_votes();
        let path = self.data_dir.join("votes.toml");
        *votes = remove_vote(&path, &votes, id, |id| self.saved_name(id))
            .map_err(|source| VoteError { path, source })
            .inspect_err(failed("could not remove the vote"))?;
        Ok(())
    }

    pub(super) fn saved_name(&self, id: AppId) -> Option<String> {
        let name = game_name(id, &self.files.catalog, &self.files.off_catalog);
        (name != format!("#{}", id.0)).then_some(name)
    }

    pub fn votes_in_last_day(&self) -> usize {
        cast_in_last_day(
            &self.lock_votes(),
            Timestamp(jiff::Timestamp::now().as_millisecond()),
        )
    }

    /// The lists of a saved game, None when it is not saved.
    pub fn saved_lists(&self, id: AppId) -> Option<BTreeSet<ListId>> {
        lists_of_saved(
            &self.lock_votes(),
            id,
            Timestamp(jiff::Timestamp::now().as_millisecond()),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use gamepalate_core::{
        catalog::Freshness,
        config::Config,
        corrections::Corrections,
        currency::Currency,
        families::Families,
        game::{Discount, Game},
        off_catalog::OffCatalogGame,
        region::Region,
        signals::{LibraryGame, RecentGame, Signals},
    };

    use super::*;

    fn vote_in(path: &Path, votes: &Votes) -> Result<Votes, VoteError> {
        saved_vote(
            path,
            votes,
            AppId(620),
            Vote {
                at: Some(Timestamp(1_762_500_000_000)),
                bet: true,
                ..Vote::new(VoteKind::WouldTry, "2026-10-30")
            },
            |_| Some("Portal 2".to_string()),
        )
    }

    #[test]
    fn a_vote_is_saved_in_the_votes_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = vote_in(&path, &Votes::new()).unwrap();

        assert_eq!(votes.len(), 1);
        assert_eq!(
            gamepalate_store::votes::load_votes(&path).unwrap().votes,
            votes
        );
        assert!(std::fs::read_to_string(&path).unwrap().contains(
            "620 = { vote = \"would_try\", date = \"2026-10-30\", at = 1762500000000, bet = true } # Portal 2"
        ));
    }

    #[test]
    fn a_note_is_one_trimmed_line_of_at_most_140_characters() {
        assert_eq!(
            note_text(
                "  a 
	 b   c "
            ),
            Some("a b c".to_string())
        );
        assert_eq!(
            note_text(
                " 
 "
            ),
            None
        );
        assert_eq!(note_text(""), None);
        let long = "é".repeat(300);
        let note = note_text(&long).unwrap();
        assert_eq!(note.chars().count(), MAX_NOTE_CHARS);
        assert_eq!(note, "é".repeat(140));
        assert_eq!(
            note_text(&format!("{} x", "a".repeat(139))),
            Some("a".repeat(139))
        );
    }

    fn noted(path: &Path, votes: &Votes, note: Option<&str>) -> Result<Votes, NoteError> {
        noted_vote(path, votes, AppId(620), note.map(str::to_string), |_| None)
    }

    #[test]
    fn a_note_is_set_on_a_vote_and_taken_off() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let votes = vote_in(&path, &Votes::new()).unwrap();

        let votes = noted(&path, &votes, Some("  wait   for a sale ")).unwrap();
        assert_eq!(votes[&AppId(620)].note.as_deref(), Some("wait for a sale"));
        assert_eq!(
            gamepalate_store::votes::load_votes(&path).unwrap().votes,
            votes
        );

        let votes = noted(&path, &votes, Some("   ")).unwrap();
        assert_eq!(votes[&AppId(620)].note, None);
        assert!(votes[&AppId(620)].bet);
    }

    #[test]
    fn a_note_on_a_game_without_a_vote_is_refused_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let error = noted(&path, &Votes::new(), Some("x")).unwrap_err();

        assert!(matches!(error, NoteError::NoVote));
        assert!(!path.exists());
    }

    #[test]
    fn a_change_of_vote_keeps_the_note() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let vote = |kind, note: Option<&str>| Vote {
            note: note.map(str::to_string),
            ..Vote::new(kind, "2026-12-09")
        };
        let name = |_| None;

        let votes = saved_vote(
            &path,
            &Votes::new(),
            AppId(1),
            vote(VoteKind::Later, Some("why")),
            name,
        )
        .unwrap();
        let votes = saved_vote(
            &path,
            &votes,
            AppId(1),
            vote(VoteKind::WouldTry, None),
            name,
        )
        .unwrap();
        assert_eq!(votes[&AppId(1)].note.as_deref(), Some("why"));

        let votes = saved_vote(
            &path,
            &votes,
            AppId(1),
            vote(VoteKind::NotForMe, Some("new")),
            name,
        )
        .unwrap();
        assert_eq!(votes[&AppId(1)].note.as_deref(), Some("new"));
        let votes = saved_vote(
            &path,
            &votes,
            AppId(1),
            vote(VoteKind::WouldTry, None),
            name,
        )
        .unwrap();
        assert_eq!(votes[&AppId(1)].note.as_deref(), Some("new"));
    }

    const NOW: i64 = 1_794_835_200_000;

    #[test]
    fn only_a_saved_game_has_lists_to_read() {
        let would_try = Vote::new(VoteKind::WouldTry, "2026-11-16");
        let saved = Vote {
            saved: true,
            lists: [ListId(2)].into(),
            ..would_try.clone()
        };
        let votes = Votes::from([(AppId(1), saved), (AppId(2), would_try)]);
        let lists = |id| lists_of_saved(&votes, AppId(id), Timestamp(NOW));

        assert_eq!(lists(1), Some([ListId(2)].into()));
        assert_eq!(lists(2), None);
        assert_eq!(lists(3), None);
    }

    fn save_in(
        path: &Path,
        votes: &Votes,
        saved: bool,
        owned: bool,
        searched: bool,
    ) -> Result<Votes, SaveError> {
        let change = if saved {
            SaveChange::Save
        } else {
            SaveChange::Unsave
        };
        change_in(path, votes, change, owned, searched)
    }

    fn change_in(
        path: &Path,
        votes: &Votes,
        change: SaveChange,
        owned: bool,
        searched: bool,
    ) -> Result<Votes, SaveError> {
        saved_change(
            path,
            votes,
            &two_lists(),
            AppId(620),
            change,
            owned,
            Vote {
                at: Some(Timestamp(NOW)),
                bet: true,
                searched,
                ..Vote::new(VoteKind::WouldTry, "2026-11-16")
            },
            |_| Some("Portal 2".to_string()),
        )
    }

    fn voted_as(kind: VoteKind, saved: bool) -> Votes {
        Votes::from([(
            AppId(620),
            Vote {
                at: Some(Timestamp(NOW - 1000)),
                saved,
                ..Vote::new(kind, "2026-11-15")
            },
        )])
    }

    #[test]
    fn a_save_on_a_game_without_a_vote_gives_a_would_try() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = save_in(&path, &Votes::new(), true, false, true).unwrap();

        let vote = &votes[&AppId(620)];
        assert_eq!(vote.kind, VoteKind::WouldTry);
        assert!(vote.saved && vote.searched);
        assert_eq!(vote.at, Some(Timestamp(NOW)));
        assert_eq!(
            gamepalate_store::votes::load_votes(&path).unwrap().votes,
            votes
        );
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("searched = true, saved = true } # Portal 2")
        );
    }

    #[test]
    fn a_save_from_a_recommendation_keeps_the_bet() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = save_in(&path, &Votes::new(), true, false, false).unwrap();

        assert!(votes[&AppId(620)].bet);
        assert!(!votes[&AppId(620)].searched);
    }

    #[test]
    fn a_save_turns_a_not_for_me_and_a_later_into_a_would_try() {
        for kind in [VoteKind::NotForMe, VoteKind::Later] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("votes.toml");

            let votes = save_in(&path, &voted_as(kind, false), true, false, false).unwrap();

            let vote = &votes[&AppId(620)];
            assert_eq!(vote.kind, VoteKind::WouldTry);
            assert!(vote.saved);
            assert_eq!(vote.at, Some(Timestamp(NOW)));
        }
    }

    #[test]
    fn a_save_on_a_would_try_keeps_the_vote_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let before = voted_as(VoteKind::WouldTry, false);

        let votes = save_in(&path, &before, true, false, true).unwrap();

        assert_eq!(
            votes[&AppId(620)],
            Vote {
                saved: true,
                ..before[&AppId(620)].clone()
            }
        );
    }

    #[test]
    fn taking_the_save_off_leaves_the_would_try() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let before = voted_as(VoteKind::WouldTry, true);

        let votes = save_in(&path, &before, false, false, false).unwrap();

        assert_eq!(votes[&AppId(620)].kind, VoteKind::WouldTry);
        assert!(!votes[&AppId(620)].saved);
        assert!(!std::fs::read_to_string(&path).unwrap().contains(", saved"));
    }

    #[test]
    fn taking_the_save_off_a_game_without_one_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        for before in [
            Votes::new(),
            voted_as(VoteKind::WouldTry, false),
            voted_as(VoteKind::NotForMe, false),
        ] {
            let votes = save_in(&path, &before, false, false, false).unwrap();
            assert_eq!(votes, before);
        }
        assert!(!path.exists());
    }

    #[test]
    fn a_save_on_a_saved_game_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let before = voted_as(VoteKind::WouldTry, true);

        assert_eq!(save_in(&path, &before, true, false, false).unwrap(), before);
        assert!(!path.exists());
    }

    #[test]
    fn a_game_you_have_gets_no_save_and_nothing_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        for before in [Votes::new(), voted_as(VoteKind::WouldTry, false)] {
            let error = save_in(&path, &before, true, true, false).unwrap_err();
            assert!(matches!(error, SaveError::Owned));
        }
        assert!(!path.exists());
    }

    #[test]
    fn a_game_you_have_can_lose_its_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let before = voted_as(VoteKind::WouldTry, true);

        let votes = save_in(&path, &before, false, true, false).unwrap();

        assert!(!votes[&AppId(620)].saved);
    }

    #[test]
    fn removing_the_vote_takes_the_save_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let votes = save_in(&path, &Votes::new(), true, false, false).unwrap();

        let votes = remove_vote(&path, &votes, AppId(620), |_| None).unwrap();

        assert!(votes.is_empty());
        assert!(!std::fs::read_to_string(&path).unwrap().contains(", saved"));
    }

    fn two_lists() -> Lists {
        Lists::from([
            (ListId(2), "Co-op".to_string()),
            (ListId(5), "On sale".to_string()),
        ])
    }

    fn in_lists(lists: &[u32]) -> Votes {
        let mut votes = voted_as(VoteKind::WouldTry, true);
        if let Some(vote) = votes.get_mut(&AppId(620)) {
            vote.lists = lists.iter().copied().map(ListId).collect();
        }
        votes
    }

    fn lists_of(votes: &Votes) -> Vec<ListId> {
        votes[&AppId(620)].lists.iter().copied().collect()
    }

    #[test]
    fn a_list_on_a_game_without_a_vote_gives_a_saved_would_try() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = change_in(
            &path,
            &Votes::new(),
            SaveChange::AddTo(ListId(2)),
            false,
            true,
        )
        .unwrap();

        let vote = &votes[&AppId(620)];
        assert_eq!(vote.kind, VoteKind::WouldTry);
        assert!(vote.saved && vote.searched);
        assert_eq!(lists_of(&votes), [ListId(2)]);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("saved = true, lists = [2] } # Portal 2")
        );
        assert_eq!(
            gamepalate_store::votes::load_votes(&path).unwrap().votes,
            votes
        );
    }

    #[test]
    fn a_list_turns_a_not_for_me_into_a_saved_would_try() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = change_in(
            &path,
            &voted_as(VoteKind::NotForMe, false),
            SaveChange::AddTo(ListId(5)),
            false,
            false,
        )
        .unwrap();

        let vote = &votes[&AppId(620)];
        assert_eq!(vote.kind, VoteKind::WouldTry);
        assert!(vote.saved && vote.bet);
        assert_eq!(vote.at, Some(Timestamp(NOW)));
        assert_eq!(lists_of(&votes), [ListId(5)]);
    }

    #[test]
    fn a_list_saves_a_would_try_and_keeps_the_vote_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        let before = voted_as(VoteKind::WouldTry, false);

        let votes = change_in(&path, &before, SaveChange::AddTo(ListId(2)), false, true).unwrap();

        assert_eq!(
            votes[&AppId(620)],
            Vote {
                saved: true,
                lists: [ListId(2)].into(),
                ..before[&AppId(620)].clone()
            }
        );
    }

    #[test]
    fn a_second_list_adds_to_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = change_in(
            &path,
            &in_lists(&[2]),
            SaveChange::AddTo(ListId(5)),
            false,
            false,
        )
        .unwrap();

        assert_eq!(lists_of(&votes), [ListId(2), ListId(5)]);
    }

    #[test]
    fn leaving_the_last_list_keeps_the_save() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = change_in(
            &path,
            &in_lists(&[2]),
            SaveChange::RemoveFrom(ListId(2)),
            false,
            false,
        )
        .unwrap();

        assert!(votes[&AppId(620)].saved);
        assert!(votes[&AppId(620)].lists.is_empty());
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains(", lists =")
        );
    }

    #[test]
    fn taking_the_save_off_empties_the_lists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let votes = change_in(&path, &in_lists(&[2, 5]), SaveChange::Unsave, false, false).unwrap();

        assert_eq!(votes[&AppId(620)].kind, VoteKind::WouldTry);
        assert!(!votes[&AppId(620)].saved);
        assert!(votes[&AppId(620)].lists.is_empty());
    }

    #[test]
    fn a_list_change_that_changes_nothing_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        for (before, change) in [
            (in_lists(&[2]), SaveChange::AddTo(ListId(2))),
            (in_lists(&[2]), SaveChange::RemoveFrom(ListId(5))),
            (in_lists(&[2]), SaveChange::Save),
            (Votes::new(), SaveChange::RemoveFrom(ListId(2))),
            (
                voted_as(VoteKind::NotForMe, false),
                SaveChange::RemoveFrom(ListId(2)),
            ),
        ] {
            let votes = change_in(&path, &before, change, false, false).unwrap();
            assert_eq!(votes, before);
        }
        assert!(!path.exists());
    }

    #[test]
    fn a_list_that_is_gone_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        let error = change_in(
            &path,
            &Votes::new(),
            SaveChange::AddTo(ListId(9)),
            false,
            false,
        )
        .unwrap_err();

        assert!(matches!(error, SaveError::NoList));
        assert!(!path.exists());
    }

    #[test]
    fn a_game_you_have_gets_no_list_and_nothing_is_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");

        for before in [Votes::new(), in_lists(&[2])] {
            let error =
                change_in(&path, &before, SaveChange::AddTo(ListId(5)), true, false).unwrap_err();
            assert!(matches!(error, SaveError::Owned));
        }
        assert!(!path.exists());

        let votes = change_in(
            &path,
            &in_lists(&[2]),
            SaveChange::RemoveFrom(ListId(2)),
            true,
            false,
        )
        .unwrap();
        assert!(votes[&AppId(620)].lists.is_empty());
    }

    #[test]
    fn a_game_you_have_cannot_get_a_save() {
        let mut game = VotedGame {
            id: AppId(1),
            name: "Hades".to_string(),
            vote: Vote::new(VoteKind::WouldTry, "2026-10-01"),
            price: None,
            reviews: None,
            store_url: String::new(),
            owned: false,
            release_date: None,
            release_precision: ReleasePrecision::Day,
            upcoming: false,
        };
        assert!(game.may_save());
        game.owned = true;
        assert!(!game.may_save());
    }

    #[test]
    fn a_save_that_cannot_be_saved_names_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("votes.toml");

        let error = save_in(&path, &Votes::new(), true, false, false).unwrap_err();

        assert_eq!(
            error.to_string(),
            format!("could not save the vote in {}", path.display())
        );
    }

    #[test]
    fn a_vote_that_cannot_be_saved_names_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("votes.toml");

        let error = vote_in(&path, &Votes::new()).err().unwrap();

        assert_eq!(
            error.to_string(),
            format!("could not save the vote in {}", path.display())
        );
    }

    #[test]
    fn the_voted_games_come_newest_first_with_todays_price() {
        let mut votes = Votes::new();
        cast(
            &mut votes,
            AppId(1),
            Vote::new(VoteKind::Later, "2026-10-01"),
        );
        cast(
            &mut votes,
            AppId(2),
            Vote {
                bet: true,
                ..Vote::new(VoteKind::WouldTry, "2026-10-30")
            },
        );
        let mut catalog_game = Game {
            id: AppId(1),
            name: "Subnautica".to_string(),
            price: Price {
                original_cents: 2999,
                discount: Some(Discount {
                    percent: 75,
                    final_cents: 749,
                    end: Some(Timestamp(10)),
                }),
            },
            reviews: Reviews {
                total: 100,
                positive: 95,
            },
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        };
        let catalog = catalog(vec![catalog_game.clone()]);

        let games = voted_games(
            &votes,
            &catalog,
            &OffCatalogGames::new(),
            &BTreeSet::new(),
            Timestamp(20),
        );

        assert_eq!(games.len(), 2);
        assert_eq!(games[0].id, AppId(2));
        assert_eq!(games[0].name, "#2");
        assert!(games[0].vote.bet);
        assert_eq!(games[0].price, None);
        assert_eq!(games[1].name, "Subnautica");
        assert_eq!(games[1].vote.kind, VoteKind::Later);
        catalog_game.price.discount = None;
        assert_eq!(games[1].price, Some(catalog_game.price));
        assert_eq!(games[1].reviews, Some(catalog_game.reviews));
        assert_eq!(games[1].store_url, "https://store.steampowered.com/app/1/");
    }

    #[test]
    fn a_voted_game_out_of_the_catalog_keeps_its_name() {
        let mut votes = Votes::new();
        cast(
            &mut votes,
            AppId(72850),
            Vote::new(VoteKind::NotForMe, "2026-10-01"),
        );
        let off_catalog = OffCatalogGames::from([(
            AppId(72850),
            OffCatalogGame {
                tags: Vec::new(),
                name: Some("Skyrim".to_string()),
            },
        )]);

        let games = voted_games(
            &votes,
            &catalog(Vec::new()),
            &off_catalog,
            &BTreeSet::new(),
            Timestamp(0),
        );

        assert_eq!(games[0].name, "Skyrim");
        assert_eq!(games[0].price, None);
    }

    #[test]
    fn a_voted_upcoming_game_has_its_date_and_precision() {
        use gamepalate_core::game::UpcomingGame;

        let votes = Votes::from([(AppId(30), Vote::new(VoteKind::WouldTry, "2026-11-30"))]);
        let catalog = catalog(Vec::new()).with_upcoming(vec![UpcomingGame {
            id: AppId(30),
            name: "Coming".to_string(),
            price: None,
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: Some(Timestamp(500)),
            release_precision: ReleasePrecision::Quarter,
        }]);

        let games = voted_games(
            &votes,
            &catalog,
            &OffCatalogGames::new(),
            &BTreeSet::new(),
            Timestamp(0),
        );

        assert_eq!(games[0].name, "Coming");
        assert!(games[0].upcoming);
        assert_eq!(games[0].release_date, Some(Timestamp(500)));
        assert_eq!(games[0].release_precision, ReleasePrecision::Quarter);
        assert_eq!(games[0].reviews, None);
    }

    fn game(id: u32, original_cents: u32, discount: Option<Discount>) -> Game {
        Game {
            id: AppId(id),
            name: format!("game {id}"),
            price: Price {
                original_cents,
                discount,
            },
            reviews: Reviews {
                total: 100,
                positive: 90,
            },
            is_early_access: false,
            tags: Vec::new(),
            developers: Vec::new(),
            franchises: Vec::new(),
            release_date: None,
        }
    }

    fn voted(ids: &[u32]) -> Votes {
        let mut votes = Votes::new();
        for &id in ids {
            cast(
                &mut votes,
                AppId(id),
                Vote::new(VoteKind::WouldTry, "2026-10-01"),
            );
        }
        votes
    }

    fn owned_signals() -> Signals {
        let library = |id| LibraryGame {
            id: AppId(id),
            total_hours: 3.0,
            last_played: None,
        };
        Signals {
            read_at: Timestamp(0),
            library: vec![library(1)],
            borrowed: vec![library(2)],
            recent: vec![RecentGame {
                id: AppId(3),
                total_hours: 1.0,
                recent_hours: 1.0,
            }],
            wishlist: Vec::new(),
            followed: Vec::new(),
        }
    }

    #[test]
    fn a_voted_game_is_owned_when_the_library_lends_or_played_it() {
        let votes = voted(&[1, 2, 3, 4, 5]);
        let corrections = Corrections {
            played_elsewhere: BTreeSet::from([AppId(4)]),
            ..Corrections::default()
        };
        let owned = owned_games(&owned_signals(), &corrections);

        let games = voted_games(
            &votes,
            &catalog(Vec::new()),
            &OffCatalogGames::new(),
            &owned,
            Timestamp(0),
        );

        let owned_ids: Vec<u32> = games
            .iter()
            .filter(|game| game.owned)
            .map(|game| game.id.0)
            .collect();
        assert_eq!(owned_ids.len(), 4);
        assert!(!games.iter().find(|game| game.id == AppId(5)).unwrap().owned);
    }

    fn passing(
        votes: &Votes,
        catalog: &Catalog,
        options: &FilterOptions,
    ) -> Result<BTreeSet<AppId>, RecommendError> {
        let signals = owned_signals();
        let corrections = Corrections::default();
        let families = Families::default();
        let off_catalog = OffCatalogGames::new();
        let config = Config::default();
        let inputs = SearchInputs {
            catalog,
            game_vectors: &[],
            signals: &signals,
            votes,
            corrections: &corrections,
            families: &families,
            off_catalog: &off_catalog,
            config: &config,
        };
        votes_passing(&inputs, options, Timestamp(20))
    }

    #[test]
    fn without_filters_every_vote_passes_even_off_the_catalog() {
        let votes = voted(&[1, 2, 99]);
        let catalog = catalog(vec![game(1, 1000, None), game(2, 3000, None)]);

        let ids = passing(&votes, &catalog, &FilterOptions::default()).unwrap();

        assert_eq!(ids, BTreeSet::from([AppId(1), AppId(2), AppId(99)]));
    }

    #[test]
    fn a_price_limit_keeps_the_cheap_games_and_drops_the_off_catalog_ones() {
        let votes = voted(&[1, 2, 99]);
        let catalog = catalog(vec![game(1, 1000, None), game(2, 3000, None)]);
        let options = FilterOptions {
            max_price_cents: Some(2000),
            ..FilterOptions::default()
        };

        let ids = passing(&votes, &catalog, &options).unwrap();

        assert_eq!(ids, BTreeSet::from([AppId(1)]));
    }

    #[test]
    fn the_games_given_pass_the_filters_even_unvoted() {
        let catalog = catalog(vec![game(1, 1000, None), game(2, 3000, None)]);
        let signals = owned_signals();
        let corrections = Corrections::default();
        let families = Families::default();
        let off_catalog = OffCatalogGames::new();
        let config = Config::default();
        let votes = Votes::new();
        let inputs = SearchInputs {
            catalog: &catalog,
            game_vectors: &[],
            signals: &signals,
            votes: &votes,
            corrections: &corrections,
            families: &families,
            off_catalog: &off_catalog,
            config: &config,
        };
        let options = FilterOptions {
            max_price_cents: Some(2000),
            ..FilterOptions::default()
        };
        let games = [AppId(1), AppId(2), AppId(99)];

        let all = games_passing(
            &inputs,
            games.into_iter(),
            &FilterOptions::default(),
            Timestamp(20),
        );
        let cheap = games_passing(&inputs, games.into_iter(), &options, Timestamp(20));

        assert_eq!(all.unwrap(), BTreeSet::from(games));
        assert_eq!(cheap.unwrap(), BTreeSet::from([AppId(1)]));
    }

    #[test]
    fn an_ended_discount_is_not_a_discount() {
        let discount = |end| Discount {
            percent: 50,
            final_cents: 500,
            end: Some(Timestamp(end)),
        };
        let votes = voted(&[1, 2]);
        let catalog = catalog(vec![
            game(1, 1000, Some(discount(100))),
            game(2, 1000, Some(discount(10))),
        ]);
        let options = FilterOptions {
            only_discounted: true,
            ..FilterOptions::default()
        };

        let ids = passing(&votes, &catalog, &options).unwrap();

        assert_eq!(ids, BTreeSet::from([AppId(1)]));
    }

    #[test]
    fn an_unknown_tag_names_itself() {
        let options = FilterOptions {
            tags: vec!["Nope".to_string()],
            ..FilterOptions::default()
        };

        let error = passing(&voted(&[1]), &catalog(Vec::new()), &options).unwrap_err();

        assert_eq!(error.to_string(), "no tag named \"Nope\"");
    }

    fn catalog(games: Vec<Game>) -> Catalog {
        Catalog::new(
            games,
            BTreeMap::new(),
            BTreeMap::new(),
            Freshness {
                prices_updated_at: Timestamp(0),
                tags_updated_at: Timestamp(0),
                region: Region::ITALY,
            },
            Currency::italian(),
        )
    }
}
