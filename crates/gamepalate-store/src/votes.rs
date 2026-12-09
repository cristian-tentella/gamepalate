use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use gamepalate_core::{
    ids::AppId,
    lists::ListId,
    timestamp::Timestamp,
    votes::{Vote, VoteKind, Votes},
};
use serde::Deserialize;

use crate::keys::parse_id_key;

const HEADER: &str = "\
# Votes on the recommended games. Every key is a Steam appid, the comment after it is only a reminder.
# gamepalate rewrites this file at every vote: comments added by hand are lost.
#
# would_try   you would try it, it counts as a signal
# later       not now: the game comes back in Discover after 7 days
# not_for_me  not for you, it leaves the recommendations
# bet = true  the vote was given to a bet
# searched = true  the vote was given to a game you looked up, not to a recommendation
# saved = true  you are thinking of buying it (only on would_try)
# lists = [..]   the lists of a saved game (ids from lists.toml)
# note        a few words of yours on the game
# at          when the vote was cast, in milliseconds since 1970 (for the last 24 hours and the 7 days of a later)
";

#[derive(Debug, thiserror::Error)]
pub enum VotesError {
    #[error("could not read the votes")]
    Io(#[from] std::io::Error),

    #[error("could not save the votes")]
    Write(#[source] std::io::Error),

    #[error("the votes file is not valid")]
    Toml(#[from] toml::de::Error),

    #[error("{0:?} is not an appid")]
    InvalidAppId(String),

    #[error("the vote for {appid} has date {date:?}, expected YYYY-MM-DD")]
    InvalidDate { appid: u32, date: String },

    #[error("the vote for {0} has bet = false, which can only be true")]
    BetNotTrue(u32),

    #[error("the vote for {0} has searched = false, which can only be true")]
    SearchedNotTrue(u32),

    #[error("the vote for {0} has saved = false, which can only be true")]
    SavedNotTrue(u32),

    #[error("the vote for {0} has saved = true, which only a would_try can have")]
    SavedNotWouldTry(u32),

    #[error("the vote for {0} has lists, which only a game with saved = true can have")]
    ListsNotSaved(u32),

    #[error("the vote for {0} has both saved and starred, which are the same: keep saved")]
    SavedTwice(u32),

    #[error("the vote for {0} has lists = [], which can only name some lists")]
    ListsEmpty(u32),

    #[error("the vote for {0} has note = \"\", which can only be some text")]
    NoteEmpty(u32),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VotesFile {
    #[serde(default)]
    votes: BTreeMap<String, VoteEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VoteEntry {
    vote: VoteKindEntry,
    date: String,
    at: Option<i64>,
    bet: Option<bool>,
    // Written until 0.23: read and dropped, so old files still open.
    #[allow(dead_code)]
    genre_ok: Option<bool>,
    searched: Option<bool>,
    saved: Option<bool>,
    // The name of `saved` until 0.31: read, and written as `saved`.
    starred: Option<bool>,
    lists: Option<Vec<u32>>,
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum VoteKindEntry {
    WouldTry,
    #[serde(alias = "maybe")]
    Later,
    NotForMe,
    // An old vote, only read to be converted: see `known`.
    Known,
}

impl VoteKindEntry {
    fn kind(&self) -> Option<VoteKind> {
        match self {
            VoteKindEntry::WouldTry => Some(VoteKind::WouldTry),
            VoteKindEntry::Later => Some(VoteKind::Later),
            VoteKindEntry::NotForMe => Some(VoteKind::NotForMe),
            VoteKindEntry::Known => None,
        }
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct ReadVotes {
    pub votes: Votes,
    /// The games of the old `known` votes, left out of `votes`.
    pub known: BTreeSet<AppId>,
}

pub fn load_votes(path: &Path) -> Result<ReadVotes, VotesError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse_votes(&text),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(ReadVotes::default()),
        Err(error) => Err(error.into()),
    }
}

/// Saves `votes` without the vote for `id`, and gives them back. Without a vote for `id` the
/// file is left as it is.
pub fn remove_vote(
    path: &Path,
    votes: &Votes,
    id: AppId,
    name: impl Fn(AppId) -> Option<String>,
) -> Result<Votes, VotesError> {
    let mut changed = votes.clone();
    if changed.remove(&id).is_some() {
        save_votes(path, &changed, name)?;
    }
    Ok(changed)
}

pub fn save_votes(
    path: &Path,
    votes: &Votes,
    name: impl Fn(AppId) -> Option<String>,
) -> Result<(), VotesError> {
    let text = votes_text(votes, name);
    parse_votes(&text)?;

    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    std::fs::write(&temporary, &text).map_err(VotesError::Write)?;
    std::fs::rename(&temporary, path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        VotesError::Write(error)
    })
}

fn votes_text(votes: &Votes, name: impl Fn(AppId) -> Option<String>) -> String {
    let mut text = format!("{HEADER}\n[votes]\n");
    for (&id, vote) in votes {
        let at = vote
            .at
            .map_or(String::new(), |at| format!(", at = {}", at.0));
        let bet = if vote.bet { ", bet = true" } else { "" };
        let searched = if vote.searched {
            ", searched = true"
        } else {
            ""
        };
        let saved = if vote.saved { ", saved = true" } else { "" };
        let lists = if vote.lists.is_empty() {
            String::new()
        } else {
            let ids: Vec<String> = vote.lists.iter().map(|id| id.0.to_string()).collect();
            format!(", lists = [{}]", ids.join(", "))
        };
        let note = vote.note.as_ref().map_or(String::new(), |note| {
            format!(", note = {}", toml::Value::String(note.clone()))
        });
        let _ = write!(
            text,
            "{} = {{ vote = \"{}\", date = \"{}\"{at}{bet}{searched}{saved}{lists}{note} }}",
            id.0,
            kind_name(vote.kind),
            vote.date
        );
        if let Some(name) = name(id) {
            let _ = write!(text, " # {}", name.replace(['\r', '\n'], " "));
        }
        text.push('\n');
    }
    text
}

/// The name of the vote in `votes.toml`, which the CLI uses too.
pub fn kind_name(kind: VoteKind) -> &'static str {
    match kind {
        VoteKind::WouldTry => "would_try",
        VoteKind::Later => "later",
        VoteKind::NotForMe => "not_for_me",
    }
}

fn parse_votes(text: &str) -> Result<ReadVotes, VotesError> {
    let file: VotesFile = toml::from_str(text)?;

    let mut read = ReadVotes::default();
    for (key, entry) in file.votes {
        let appid = parse_id_key(&key).ok_or(VotesError::InvalidAppId(key))?;
        match vote_from_entry(appid, entry)? {
            Some(vote) => {
                read.votes.insert(AppId(appid), vote);
            }
            None => {
                read.known.insert(AppId(appid));
            }
        }
    }
    Ok(read)
}

fn vote_from_entry(appid: u32, entry: VoteEntry) -> Result<Option<Vote>, VotesError> {
    if !is_date_shaped(&entry.date) {
        return Err(VotesError::InvalidDate {
            appid,
            date: entry.date,
        });
    }

    let bet = match entry.bet {
        None => false,
        Some(true) => true,
        Some(false) => return Err(VotesError::BetNotTrue(appid)),
    };
    let searched = match entry.searched {
        None => false,
        Some(true) => true,
        Some(false) => return Err(VotesError::SearchedNotTrue(appid)),
    };
    let saved = match (entry.saved, entry.starred) {
        (Some(_), Some(_)) => return Err(VotesError::SavedTwice(appid)),
        (None, None) => false,
        (Some(true), None) | (None, Some(true)) => true,
        (Some(false), None) | (None, Some(false)) => return Err(VotesError::SavedNotTrue(appid)),
    };
    if saved && !matches!(entry.vote.kind(), Some(VoteKind::WouldTry)) {
        return Err(VotesError::SavedNotWouldTry(appid));
    }
    let lists = match entry.lists {
        None => BTreeSet::new(),
        Some(_) if !saved => return Err(VotesError::ListsNotSaved(appid)),
        Some(lists) if lists.is_empty() => return Err(VotesError::ListsEmpty(appid)),
        Some(lists) => lists.into_iter().map(ListId).collect(),
    };

    let note = match entry.note {
        Some(note) if note.is_empty() => return Err(VotesError::NoteEmpty(appid)),
        note => note,
    };

    Ok(entry.vote.kind().map(|kind| Vote {
        kind,
        date: entry.date,
        at: entry.at.map(Timestamp),
        bet,
        searched,
        saved,
        lists,
        note,
    }))
}

fn is_date_shaped(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, &b)| match i {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_votes_reads_every_field() {
        let votes = parse_votes(
            r#"
            [votes]
            1234 = { vote = "would_try", date = "2026-10-07" }
            5678 = { vote = "not_for_me", date = "2026-10-08", bet = true } # a name
            "#,
        )
        .unwrap()
        .votes;

        assert_eq!(
            votes[&AppId(1234)],
            Vote::new(VoteKind::WouldTry, "2026-10-07")
        );
        assert_eq!(
            votes[&AppId(5678)],
            Vote {
                bet: true,
                ..Vote::new(VoteKind::NotForMe, "2026-10-08")
            }
        );
    }

    #[test]
    fn the_time_of_a_vote_survives_saving_and_loading() {
        let mut votes = Votes::new();
        votes.insert(
            AppId(10),
            Vote {
                at: Some(Timestamp(1_762_500_000_000)),
                bet: true,
                ..Vote::new(VoteKind::Later, "2026-11-07")
            },
        );
        votes.insert(AppId(20), Vote::new(VoteKind::NotForMe, "2026-10-07"));

        let text = votes_text(&votes, |_| None);

        assert!(text.contains(
            "10 = { vote = \"later\", date = \"2026-11-07\", at = 1762500000000, bet = true }"
        ));
        assert_eq!(parse_votes(&text).unwrap().votes, votes);
    }

    #[test]
    fn an_old_genre_ok_is_read_and_dropped() {
        let votes = parse_votes(
            r#"
            [votes]
            383870 = { vote = "not_for_me", date = "2026-11-13", at = 1794500000000, genre_ok = true } # Firewatch
            412020 = { vote = "not_for_me", date = "2026-11-13", genre_ok = false }
            620 = { vote = "would_try", date = "2026-11-13", genre_ok = true }
            "#,
        )
        .unwrap()
        .votes;

        assert_eq!(votes[&AppId(383870)].kind, VoteKind::NotForMe);
        assert_eq!(votes[&AppId(412020)].kind, VoteKind::NotForMe);
        assert_eq!(votes[&AppId(620)].kind, VoteKind::WouldTry);
        let text = votes_text(&votes, |_| None);
        assert!(!text.contains("genre_ok ="));
        assert!(text.contains(
            "383870 = { vote = \"not_for_me\", date = \"2026-11-13\", at = 1794500000000 }"
        ));
        assert_eq!(parse_votes(&text).unwrap().votes, votes);
    }

    #[test]
    fn a_vote_from_a_search_survives_saving_and_loading() {
        let votes = parse_votes(
            r#"
            [votes]
            1145360 = { vote = "would_try", date = "2026-11-13", searched = true } # Hades
            620 = { vote = "would_try", date = "2026-11-13" }
            "#,
        )
        .unwrap()
        .votes;

        assert!(votes[&AppId(1145360)].searched);
        assert!(!votes[&AppId(620)].searched);
        let text = votes_text(&votes, |_| None);
        assert!(text.contains(
            "1145360 = { vote = \"would_try\", date = \"2026-11-13\", searched = true }"
        ));
        assert!(text.contains("620 = { vote = \"would_try\", date = \"2026-11-13\" }"));
        assert_eq!(parse_votes(&text).unwrap().votes, votes);
    }

    #[test]
    fn parse_votes_rejects_searched_false() {
        let result = parse_votes(
            r#"votes = { 10 = { vote = "later", date = "2026-10-07", searched = false } }"#,
        );
        assert!(matches!(result, Err(VotesError::SearchedNotTrue(10))));
    }

    #[test]
    fn a_saved_vote_of_old_is_read_and_written_as_saved() {
        let votes = parse_votes(
            r#"
            [votes]
            1145360 = { vote = "would_try", date = "2026-11-16", at = 1794835200000, starred = true } # Disco Elysium
            620 = { vote = "would_try", date = "2026-11-16" }
            "#,
        )
        .unwrap()
        .votes;

        assert!(votes[&AppId(1145360)].saved);
        assert!(!votes[&AppId(620)].saved);
        let text = votes_text(&votes, |_| None);
        assert!(text.contains(
            "1145360 = { vote = \"would_try\", date = \"2026-11-16\", at = 1794835200000, saved = true }"
        ));
        assert!(!text.contains("starred"));
        assert!(text.contains("620 = { vote = \"would_try\", date = \"2026-11-16\" }"));
        assert_eq!(parse_votes(&text).unwrap().votes, votes);
    }

    #[test]
    fn saved_comes_after_the_other_signs() {
        let votes = Votes::from([(
            AppId(10),
            Vote {
                bet: true,
                searched: true,
                saved: true,
                ..Vote::new(VoteKind::WouldTry, "2026-11-16")
            },
        )]);

        let text = votes_text(&votes, |_| None);

        assert!(text.contains(
            "10 = { vote = \"would_try\", date = \"2026-11-16\", bet = true, searched = true, saved = true }"
        ));
    }

    #[test]
    fn parse_votes_rejects_saved_false() {
        for key in ["saved", "starred"] {
            let result = parse_votes(&format!(
                r#"votes = {{ 10 = {{ vote = "would_try", date = "2026-10-07", {key} = false }} }}"#
            ));
            assert!(matches!(result, Err(VotesError::SavedNotTrue(10))), "{key}");
        }
    }

    #[test]
    fn parse_votes_rejects_saved_on_another_vote() {
        for kind in ["not_for_me", "later"] {
            let text = format!(
                r#"votes = {{ 10 = {{ vote = "{kind}", date = "2026-10-07", saved = true }} }}"#
            );
            let error = parse_votes(&text).unwrap_err();
            assert!(matches!(error, VotesError::SavedNotWouldTry(10)));
            assert!(error.to_string().contains("10"));
        }
    }

    #[test]
    fn the_header_explains_saved() {
        assert!(
            HEADER.contains("# saved = true  you are thinking of buying it (only on would_try)")
        );
    }

    #[test]
    fn the_lists_of_a_saved_game_survive_saving_and_loading() {
        let votes = parse_votes(
            r#"
            [votes]
            1145360 = { vote = "would_try", date = "2026-11-16", at = 1794835200000, saved = true, lists = [5, 2] } # Disco Elysium
            620 = { vote = "would_try", date = "2026-11-16", saved = true }
            "#,
        )
        .unwrap()
        .votes;

        assert_eq!(
            votes[&AppId(1145360)].lists,
            BTreeSet::from([ListId(2), ListId(5)])
        );
        assert!(votes[&AppId(620)].lists.is_empty());
        let text = votes_text(&votes, |_| None);
        assert!(text.contains(
            "1145360 = { vote = \"would_try\", date = \"2026-11-16\", at = 1794835200000, saved = true, lists = [2, 5] }"
        ));
        assert!(
            text.contains("620 = { vote = \"would_try\", date = \"2026-11-16\", saved = true }")
        );
        assert_eq!(parse_votes(&text).unwrap().votes, votes);
    }

    #[test]
    fn parse_votes_rejects_lists_without_saved() {
        for vote in [
            r#"vote = "would_try", date = "2026-10-07", lists = [2]"#,
            r#"vote = "not_for_me", date = "2026-10-07", lists = [2]"#,
        ] {
            let error = parse_votes(&format!("votes = {{ 10 = {{ {vote} }} }}")).unwrap_err();
            assert!(matches!(error, VotesError::ListsNotSaved(10)));
            assert!(error.to_string().contains("10"));
        }
    }

    #[test]
    fn a_vote_with_both_saved_and_starred_is_refused() {
        let error = parse_votes(
            r#"votes = { 10 = { vote = "would_try", date = "2026-10-07", saved = true, starred = true } }"#,
        )
        .unwrap_err();
        assert!(matches!(error, VotesError::SavedTwice(10)));
        assert!(error.to_string().contains("10"));
    }

    #[test]
    fn parse_votes_rejects_empty_lists() {
        let result = parse_votes(
            r#"votes = { 10 = { vote = "would_try", date = "2026-10-07", saved = true, lists = [] } }"#,
        );
        assert!(matches!(result, Err(VotesError::ListsEmpty(10))));
    }

    #[test]
    fn the_header_explains_the_lists() {
        assert!(
            HEADER.contains("# lists = [..]   the lists of a saved game (ids from lists.toml)")
        );
    }

    fn two_votes() -> Votes {
        Votes::from([
            (AppId(10), Vote::new(VoteKind::WouldTry, "2026-11-13")),
            (AppId(20), Vote::new(VoteKind::NotForMe, "2026-11-13")),
        ])
    }

    #[test]
    fn removing_a_vote_leaves_the_others_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        save_votes(&path, &two_votes(), |_| None).unwrap();

        let votes = remove_vote(&path, &two_votes(), AppId(10), |_| None).unwrap();

        assert_eq!(votes.keys().copied().collect::<Vec<_>>(), [AppId(20)]);
        assert_eq!(load_votes(&path).unwrap().votes, votes);
    }

    #[test]
    fn removing_a_vote_that_is_not_there_leaves_the_file_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("votes.toml");
        std::fs::write(
            &path,
            "# by hand
",
        )
        .unwrap();

        let votes = remove_vote(&path, &two_votes(), AppId(30), |_| None).unwrap();

        assert_eq!(votes, two_votes());
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "# by hand
"
        );
    }

    #[test]
    fn an_old_maybe_is_read_as_a_later_and_saved_as_one() {
        let votes = parse_votes(
            r#"
            [votes]
            1496590 = { vote = "maybe", date = "2026-11-11", at = 1794404475152 } # Tchia
            2393760 = { vote = "later", date = "2026-11-11" }
            "#,
        )
        .unwrap()
        .votes;

        assert_eq!(votes[&AppId(1496590)].kind, VoteKind::Later);
        assert_eq!(votes[&AppId(2393760)].kind, VoteKind::Later);
        let text = votes_text(&votes, |_| None);
        assert!(
            text.contains(
                "1496590 = { vote = \"later\", date = \"2026-11-11\", at = 1794404475152 }"
            )
        );
        assert!(!text.contains("\"maybe\""));
    }

    #[test]
    fn an_old_known_is_read_apart_and_never_saved() {
        let read = parse_votes(
            r#"
            [votes]
            500 = { vote = "known", date = "2026-10-07", at = 1791000000000 } # Left 4 Dead
            620 = { vote = "would_try", date = "2026-10-07" }
            22370 = { vote = "known", date = "2026-10-08", bet = true }
            "#,
        )
        .unwrap();

        assert_eq!(read.known, BTreeSet::from([AppId(500), AppId(22370)]));
        assert_eq!(read.votes.keys().copied().collect::<Vec<_>>(), [AppId(620)]);
        let text = votes_text(&read.votes, |_| None);
        assert!(!text.contains("known"));
        assert!(!text.contains("500"));
    }

    #[test]
    fn parse_votes_orders_appids_numerically() {
        let votes = parse_votes(
            r#"
            [votes]
            100 = { vote = "later", date = "2026-10-07" }
            20 = { vote = "would_try", date = "2026-10-07" }
            3 = { vote = "later", date = "2026-10-07" }
            "#,
        )
        .unwrap()
        .votes;

        let appids: Vec<AppId> = votes.keys().copied().collect();
        assert_eq!(appids, [AppId(3), AppId(20), AppId(100)]);
    }

    #[test]
    fn parse_votes_without_the_section_is_empty() {
        assert_eq!(parse_votes("").unwrap(), ReadVotes::default());
    }

    #[test]
    fn parse_votes_rejects_an_appid_with_a_leading_zero() {
        let result = parse_votes(r#"votes = { "012" = { vote = "later", date = "2026-10-07" } }"#);
        assert!(matches!(result, Err(VotesError::InvalidAppId(key)) if key == "012"));
    }

    #[test]
    fn parse_votes_rejects_a_badly_shaped_date() {
        let result = parse_votes(r#"votes = { 10 = { vote = "later", date = "7/10/2026" } }"#);
        assert!(matches!(
            result,
            Err(VotesError::InvalidDate { appid: 10, .. })
        ));
    }

    #[test]
    fn parse_votes_rejects_bet_false() {
        let result =
            parse_votes(r#"votes = { 10 = { vote = "later", date = "2026-10-07", bet = false } }"#);
        assert!(matches!(result, Err(VotesError::BetNotTrue(10))));
    }

    #[test]
    fn parse_votes_rejects_an_unknown_vote_kind() {
        let result = parse_votes(r#"votes = { 10 = { vote = "si", date = "2026-10-07" } }"#);
        assert!(matches!(result, Err(VotesError::Toml(_))));
    }

    #[test]
    fn parse_votes_rejects_an_unknown_key() {
        let result = parse_votes(
            r#"votes = { 10 = { vote = "later", date = "2026-10-07", color = "red" } }"#,
        );
        assert!(matches!(result, Err(VotesError::Toml(_))));
    }

    #[test]
    fn a_note_survives_saving_and_loading() {
        let notes = [
            "Wait for a sale under 15 €",
            r#"A friend says "act two" is the good one, C:\games"#,
            "è bello, 日本語 ✓ 🎮",
            "written by hand\non two lines,\ta tab and 'quotes'",
        ];
        let mut votes = Votes::new();
        for (i, note) in notes.iter().enumerate() {
            votes.insert(
                AppId(10 + i as u32),
                Vote {
                    note: Some(note.to_string()),
                    ..Vote::new(VoteKind::Later, "2026-12-05")
                },
            );
        }
        votes.insert(AppId(99), Vote::new(VoteKind::WouldTry, "2026-12-05"));

        let text = votes_text(&votes, |_| Some("A name".to_string()));

        assert_eq!(parse_votes(&text).unwrap().votes, votes);
    }

    #[test]
    fn the_note_comes_after_the_other_signs() {
        let votes = Votes::from([(
            AppId(10),
            Vote {
                saved: true,
                lists: BTreeSet::from([ListId(2)]),
                note: Some("Wait for a sale".to_string()),
                ..Vote::new(VoteKind::WouldTry, "2026-12-05")
            },
        )]);

        let text = votes_text(&votes, |_| None);

        assert!(text.contains("saved = true, lists = [2], note = \"Wait for a sale\" }"));
    }

    #[test]
    fn parse_votes_rejects_an_empty_note() {
        let error =
            parse_votes(r#"votes = { 10 = { vote = "later", date = "2026-10-07", note = "" } }"#)
                .unwrap_err();
        assert!(matches!(error, VotesError::NoteEmpty(10)));
        assert!(error.to_string().contains("10"));
    }

    #[test]
    fn a_note_longer_than_the_limit_written_by_hand_is_read() {
        let long = "a".repeat(300);
        let votes = parse_votes(&format!(
            r#"votes = {{ 10 = {{ vote = "later", date = "2026-10-07", note = "{long}" }} }}"#
        ))
        .unwrap()
        .votes;
        assert_eq!(votes[&AppId(10)].note.as_deref(), Some(long.as_str()));
    }

    #[test]
    fn the_header_explains_the_note() {
        assert!(HEADER.contains("# note        a few words of yours on the game"));
    }

    #[test]
    fn load_votes_without_a_file_is_empty() {
        let read = load_votes(Path::new("does-not-exist/votes.toml")).unwrap();
        assert_eq!(read, ReadVotes::default());
    }
}
