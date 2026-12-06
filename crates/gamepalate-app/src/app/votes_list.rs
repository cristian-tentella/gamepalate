use std::collections::BTreeSet;

use gamepalate_core::{
    filters::{FilterOptions, owned_games},
    ids::AppId,
    lists::{ListId, Lists},
    timestamp::Timestamp,
    votes::{Vote, VoteKind},
};
use gamepalate_store::gui::{VotesOrder, VotesSettings, VotesShow};

use super::{
    Gamepalate, RecommendError, VotedGame,
    game_order::{GameOrder, OrderKey, sort_games},
    votes::{voted_games, votes_passing},
};
use crate::log::failed;

/// The list Votes shows, with everything the window needs to draw it.
#[derive(Debug, Clone, PartialEq)]
pub struct VotesList {
    /// The games to show, in order.
    pub games: Vec<VotedGame>,
    /// Saved with lists: one section for each list in the order of `lists.toml`, then the games in
    /// none. Without sections, empty: no search, a segment other than Saved or no lists.
    pub sections: Vec<VotesSection>,
    /// How many games each segment has, with Bets only and the filters but not the search.
    pub counts: VotesCounts,
    pub bets: Option<BetsSummary>,
    /// Why there are no games to show; `None` when there are.
    pub empty: Option<VotesEmpty>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VotesSection {
    pub of: SectionOf,
    /// The games of the section that the list shows, in order. A game in two lists is in both.
    pub games: Vec<AppId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionOf {
    List {
        id: ListId,
        /// The saved games in the list, whatever the list shows.
        saved: usize,
    },
    /// The saved games in no list; only when there are some.
    NoList,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VotesCounts {
    pub saved: usize,
    pub would_try: usize,
    pub not_for_me: usize,
    pub all: usize,
}

impl VotesCounts {
    pub fn of(self, show: VotesShow) -> usize {
        match show {
            VotesShow::Saved => self.saved,
            VotesShow::WouldTry => self.would_try,
            VotesShow::NotForMe => self.not_for_me,
            VotesShow::All => self.all,
        }
    }
}

/// How the Bets went, since the first one. Only with Bets only on and no search.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BetsSummary {
    pub would_try: usize,
    pub bets: usize,
    /// The share of Would try among the other votes since the first Bet; `None` if there are none.
    pub others: Option<f64>,
}

/// Why Votes has no game to show. The order is the order the reasons win in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VotesEmpty {
    NoVotes,
    Search,
    /// Bets only or a filter leaves nothing in the segment.
    Filtered(VotesShow),
    NoSaved,
    Segment(VotesShow),
}

const SEGMENTS: [VotesShow; 4] = [
    VotesShow::Saved,
    VotesShow::WouldTry,
    VotesShow::NotForMe,
    VotesShow::All,
];

fn keeps(show: VotesShow, vote: &Vote) -> bool {
    match show {
        VotesShow::Saved => vote.kind == VoteKind::WouldTry && vote.saved,
        VotesShow::WouldTry => vote.kind == VoteKind::WouldTry,
        VotesShow::NotForMe => vote.kind == VoteKind::NotForMe,
        VotesShow::All => true,
    }
}

/// The segment of a vote; a Later has none of its own, so it shows in All. A saved vote goes to
/// Saved, the segment that tells most about it.
fn segment_of_vote(vote: &Vote) -> VotesShow {
    [VotesShow::Saved, VotesShow::WouldTry, VotesShow::NotForMe]
        .into_iter()
        .find(|&show| keeps(show, vote))
        .unwrap_or(VotesShow::All)
}

/// Saved and Would try are the games to buy.
fn to_buy(show: VotesShow) -> bool {
    matches!(show, VotesShow::Saved | VotesShow::WouldTry)
}

/// The segment a game opens in: that of its vote, or All for a game to buy that you own.
fn segment_of(vote: &Vote, owned: bool) -> VotesShow {
    match segment_of_vote(vote) {
        show if owned && to_buy(show) => VotesShow::All,
        show => show,
    }
}

/// Which games of a segment the list shows, besides the segment itself.
#[derive(Clone, Copy)]
struct Shown<'a> {
    only_bets: bool,
    /// The games that pass the filters of the panel, when some are chosen.
    passing: Option<&'a BTreeSet<AppId>>,
}

impl Shown<'_> {
    fn keeps(self, game: &VotedGame) -> bool {
        (!self.only_bets || game.vote.bet)
            && self
                .passing
                .is_none_or(|passing| passing.contains(&game.id))
    }

    /// A game you bought after voting it leaves Saved and Would try, which are the games to buy,
    /// and stays in All.
    fn in_segment(self, show: VotesShow, game: &VotedGame) -> bool {
        keeps(show, &game.vote) && !(game.owned && to_buy(show)) && self.keeps(game)
    }
}

fn order_of(order: VotesOrder) -> GameOrder {
    match order {
        VotesOrder::Newest => GameOrder::Newest,
        VotesOrder::Price => GameOrder::Price,
        VotesOrder::Discount => GameOrder::Discount,
    }
}

fn bets_summary(games: &[&VotedGame]) -> Option<BetsSummary> {
    let first = games
        .iter()
        .filter(|game| game.vote.bet)
        .map(|game| game.vote.date.as_str())
        .min()?;
    let (bets, others): (Vec<&Vote>, Vec<&Vote>) = games
        .iter()
        .map(|game| &game.vote)
        .filter(|vote| vote.kind.label().is_some() && !vote.searched)
        .filter(|vote| vote.bet || vote.date.as_str() >= first)
        .partition(|vote| vote.bet);
    let would_try = |votes: &[&Vote]| votes.iter().filter(|vote| vote.kind.is_yes()).count();

    Some(BetsSummary {
        would_try: would_try(&bets),
        bets: bets.len(),
        others: (!others.is_empty()).then(|| would_try(&others) as f64 / others.len() as f64),
    })
}

fn saved_in(games: &[&VotedGame], list: ListId) -> usize {
    games
        .iter()
        .filter(|game| game.vote.saved && game.vote.lists.contains(&list))
        .count()
}

fn sections(rows: &[&VotedGame], all: &[&VotedGame], lists: &Lists) -> Vec<VotesSection> {
    let mut sections: Vec<VotesSection> = lists
        .keys()
        .map(|&id| VotesSection {
            of: SectionOf::List {
                id,
                saved: saved_in(all, id),
            },
            games: rows
                .iter()
                .filter(|game| game.vote.lists.contains(&id))
                .map(|game| game.id)
                .collect(),
        })
        .collect();
    let no_list: Vec<AppId> = rows
        .iter()
        .filter(|game| game.vote.lists.is_empty())
        .map(|game| game.id)
        .collect();
    if !no_list.is_empty() {
        sections.push(VotesSection {
            of: SectionOf::NoList,
            games: no_list,
        });
    }
    sections
}

fn empty_reason(no_votes: bool, show: VotesShow, filtered: bool, searching: bool) -> VotesEmpty {
    if no_votes {
        VotesEmpty::NoVotes
    } else if searching {
        VotesEmpty::Search
    } else if filtered {
        VotesEmpty::Filtered(show)
    } else if show == VotesShow::Saved {
        VotesEmpty::NoSaved
    } else {
        VotesEmpty::Segment(show)
    }
}

/// The list of Votes: `games` are all the voted games, `passing` the ones that pass the filters of
/// `settings` (`None` when none is chosen) and `search` a text to look for among all the votes.
fn votes_list(
    games: &[VotedGame],
    passing: Option<&BTreeSet<AppId>>,
    lists: &Lists,
    settings: &VotesSettings,
    search: &str,
) -> VotesList {
    let mut all: Vec<&VotedGame> = games.iter().collect();
    all.sort_by_key(|game| game.id);
    let shown = Shown {
        only_bets: settings.only_bets,
        passing,
    };
    let search = search.trim().to_lowercase();
    let searching = !search.is_empty();

    let mut rows: Vec<&VotedGame> = all
        .iter()
        .copied()
        .filter(|game| {
            if searching {
                game.name.to_lowercase().contains(&search)
            } else {
                shown.in_segment(settings.show, game)
            }
        })
        .collect();
    sort_games(&mut rows, order_of(settings.order), |game| OrderKey {
        price: game.price,
        added: Some(game.vote.date.as_str()),
        name: &game.name,
    });

    let count = |show| {
        all.iter()
            .filter(|game| shown.in_segment(show, game))
            .count()
    };
    let [saved, would_try, not_for_me, every] = SEGMENTS.map(count);
    let sections = if !searching && settings.show == VotesShow::Saved && !lists.is_empty() {
        sections(&rows, &all, lists)
    } else {
        Vec::new()
    };
    let bets = if settings.only_bets && !searching {
        bets_summary(&all)
    } else {
        None
    };
    let empty = rows.is_empty().then(|| {
        empty_reason(
            all.is_empty(),
            settings.show,
            settings.only_bets || passing.is_some(),
            searching,
        )
    });

    VotesList {
        games: rows.into_iter().cloned().collect(),
        sections,
        counts: VotesCounts {
            saved,
            would_try,
            not_for_me,
            all: every,
        },
        bets,
        empty,
    }
}

impl Gamepalate {
    /// The list Votes shows for `settings`, with the votes whose name has `search` in it. The
    /// segment is `settings.show`, the one shown, which is not always the one saved. A search looks
    /// among all the votes, and ignores the segment, Bets only and the filters. Filters that cannot
    /// be applied are an error.
    pub fn votes_list(
        &self,
        settings: &VotesSettings,
        search: &str,
    ) -> Result<VotesList, RecommendError> {
        let now = Timestamp(jiff::Timestamp::now().as_millisecond());
        self.with_inputs(|inputs| {
            let games = voted_games(
                inputs.votes,
                inputs.catalog,
                inputs.off_catalog,
                &owned_games(inputs.signals, inputs.corrections),
                now,
            );
            let passing = if settings.filters == FilterOptions::default() {
                None
            } else {
                Some(votes_passing(inputs, &settings.filters, now)?)
            };
            let lists = self.lock_lists();
            Ok(votes_list(
                &games,
                passing.as_ref(),
                &lists,
                settings,
                search,
            ))
        })
        .inspect_err(failed("could not filter the votes"))
    }

    /// The segment a voted game opens Votes in: that of its vote, or All for a game to buy that you
    /// own. `None` without a vote.
    pub fn voted_segment(&self, id: AppId) -> Option<VotesShow> {
        self.with_inputs(|inputs| {
            let vote = inputs.votes.get(&id)?;
            let owned = owned_games(inputs.signals, inputs.corrections).contains(&id);
            Some(segment_of(vote, owned))
        })
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_core::game::{Discount, Price, ReleasePrecision};

    use super::*;

    fn voted(id: u32, name: &str, kind: VoteKind, date: &str, bet: bool) -> VotedGame {
        VotedGame {
            id: AppId(id),
            name: name.to_string(),
            vote: Vote {
                bet,
                ..Vote::new(kind, date)
            },
            price: None,
            reviews: None,
            store_url: String::new(),
            owned: false,
            release_date: None,
            release_precision: ReleasePrecision::Day,
            upcoming: false,
        }
    }

    fn priced(mut game: VotedGame, cents: u32, percent: Option<u8>) -> VotedGame {
        game.price = Some(Price {
            original_cents: cents,
            discount: percent.map(|percent| Discount {
                percent,
                final_cents: cents * u32::from(100 - percent) / 100,
                end: None,
            }),
        });
        game
    }

    fn games() -> Vec<VotedGame> {
        vec![
            priced(
                voted(1, "Subnautica", VoteKind::WouldTry, "2026-10-01", false),
                2999,
                Some(75),
            ),
            priced(
                voted(2, "Satisfactory", VoteKind::WouldTry, "2026-10-12", true),
                3899,
                None,
            ),
            priced(
                voted(3, "GRIME", VoteKind::Later, "2026-10-20", false),
                2099,
                Some(60),
            ),
            voted(4, "Skyrim", VoteKind::WouldTry, "2026-09-01", false),
            voted(5, "Northgard", VoteKind::NotForMe, "2026-10-15", true),
        ]
    }

    fn ids(numbers: &[u32]) -> Vec<AppId> {
        numbers.iter().copied().map(AppId).collect()
    }

    fn set(numbers: &[u32]) -> BTreeSet<AppId> {
        numbers.iter().copied().map(AppId).collect()
    }

    fn settings(show: VotesShow, order: VotesOrder) -> VotesSettings {
        VotesSettings {
            show,
            order,
            ..VotesSettings::default()
        }
    }

    fn bets_only(show: VotesShow) -> VotesSettings {
        VotesSettings {
            only_bets: true,
            ..settings(show, VotesOrder::Newest)
        }
    }

    fn list_of(games: &[VotedGame], show: VotesShow, order: VotesOrder, search: &str) -> VotesList {
        votes_list(games, None, &Lists::new(), &settings(show, order), search)
    }

    fn shown(list: &VotesList) -> Vec<AppId> {
        list.games.iter().map(|game| game.id).collect()
    }

    fn rows(games: &[VotedGame], show: VotesShow, order: VotesOrder, search: &str) -> Vec<AppId> {
        shown(&list_of(games, show, order, search))
    }

    fn newest(games: &[VotedGame], show: VotesShow) -> Vec<AppId> {
        rows(games, show, VotesOrder::Newest, "")
    }

    #[test]
    fn shows_the_votes_of_one_kind_newest_first() {
        assert_eq!(newest(&games(), VotesShow::WouldTry), ids(&[2, 1, 4]));
    }

    #[test]
    fn the_order_of_the_input_does_not_matter() {
        let mut reversed = games();
        reversed.reverse();

        assert_eq!(
            newest(&reversed, VotesShow::All),
            newest(&games(), VotesShow::All)
        );
    }

    #[test]
    fn a_game_voted_into_another_kind_leaves_the_filter() {
        let mut games = games();
        games[1].vote.kind = VoteKind::NotForMe;

        assert_eq!(newest(&games, VotesShow::WouldTry), ids(&[1, 4]));
    }

    #[test]
    fn sorts_by_price_with_the_games_out_of_the_store_last() {
        assert_eq!(
            rows(&games(), VotesShow::All, VotesOrder::Price, ""),
            ids(&[1, 3, 2, 5, 4])
        );
    }

    #[test]
    fn sorts_by_discount_then_by_price() {
        assert_eq!(
            rows(&games(), VotesShow::All, VotesOrder::Discount, ""),
            ids(&[1, 3, 2, 5, 4])
        );
    }

    #[test]
    fn bets_only_keeps_only_the_bets_of_the_segment() {
        let games = games();
        let list = |show| votes_list(&games, None, &Lists::new(), &bets_only(show), "");

        assert_eq!(shown(&list(VotesShow::All)), ids(&[5, 2]));
        assert_eq!(shown(&list(VotesShow::WouldTry)), ids(&[2]));
        assert_eq!(list(VotesShow::All).counts.not_for_me, 1);
    }

    #[test]
    fn the_search_looks_among_all_the_votes() {
        assert_eq!(
            rows(&games(), VotesShow::NotForMe, VotesOrder::Newest, " sat "),
            ids(&[2])
        );
    }

    #[test]
    fn the_search_orders_what_it_finds() {
        assert_eq!(
            rows(&games(), VotesShow::NotForMe, VotesOrder::Price, "s"),
            ids(&[1, 2, 4])
        );
    }

    fn saved(mut game: VotedGame) -> VotedGame {
        game.vote.saved = true;
        game
    }

    fn with_saved() -> Vec<VotedGame> {
        let mut games = games();
        games[1].vote.saved = true;
        games.extend([
            saved(voted(7, "Tunic", VoteKind::WouldTry, "2026-10-25", true)),
            saved(voted(8, "Celeste", VoteKind::WouldTry, "2026-10-30", false)),
            saved(voted(6, "Hades", VoteKind::WouldTry, "2026-10-05", false)),
        ]);
        games
    }

    fn game_mut(games: &mut [VotedGame], id: u32) -> &mut VotedGame {
        games.iter_mut().find(|game| game.id == AppId(id)).unwrap()
    }

    #[test]
    fn the_saved_segment_keeps_the_would_try_votes_with_the_save() {
        let games = with_saved();
        let list = list_of(&games, VotesShow::Saved, VotesOrder::Newest, "");

        assert_eq!(shown(&list), ids(&[8, 7, 2, 6]));
        assert_eq!(list.counts.saved, 4);
        assert_eq!(list.counts.would_try, 6);
        assert_eq!(list.counts.all, 8);
    }

    const CO_OP: ListId = ListId(2);
    const ON_SALE: ListId = ListId(5);

    fn some_lists() -> Lists {
        Lists::from([
            (CO_OP, "Co-op".to_string()),
            (ON_SALE, "On sale".to_string()),
        ])
    }

    /// Tunic and Hades in Co-op, Tunic in On sale too; Satisfactory and Celeste in no list.
    fn with_lists() -> Vec<VotedGame> {
        let mut games = with_saved();
        game_mut(&mut games, 7).vote.lists = [CO_OP, ON_SALE].into();
        game_mut(&mut games, 6).vote.lists = [CO_OP].into();
        games
    }

    fn saved_sections(games: &[VotedGame], lists: &Lists) -> Vec<VotesSection> {
        votes_list(
            games,
            None,
            lists,
            &settings(VotesShow::Saved, VotesOrder::Newest),
            "",
        )
        .sections
    }

    fn list_section(id: ListId, saved: usize, games: &[u32]) -> VotesSection {
        VotesSection {
            of: SectionOf::List { id, saved },
            games: ids(games),
        }
    }

    fn no_list(games: &[u32]) -> VotesSection {
        VotesSection {
            of: SectionOf::NoList,
            games: ids(games),
        }
    }

    #[test]
    fn saved_shows_a_section_for_each_list_and_no_list_last() {
        assert_eq!(
            saved_sections(&with_lists(), &some_lists()),
            vec![
                list_section(CO_OP, 2, &[7, 6]),
                list_section(ON_SALE, 1, &[7]),
                no_list(&[8, 2]),
            ]
        );
    }

    #[test]
    fn a_list_without_games_is_a_section_with_none_saved() {
        let mut lists = some_lists();
        lists.insert(ListId(9), "Later".to_string());

        assert_eq!(
            saved_sections(&with_lists(), &lists)[2],
            list_section(ListId(9), 0, &[])
        );
    }

    #[test]
    fn a_list_whose_games_are_all_hidden_still_says_how_many_it_has() {
        let games = with_lists();
        let passing = set(&[8, 6]);
        let list = votes_list(
            &games,
            Some(&passing),
            &some_lists(),
            &settings(VotesShow::Saved, VotesOrder::Newest),
            "",
        );

        assert_eq!(
            list.sections,
            vec![
                list_section(CO_OP, 2, &[6]),
                list_section(ON_SALE, 1, &[]),
                no_list(&[8]),
            ]
        );
    }

    #[test]
    fn a_section_of_no_list_needs_games() {
        let mut games = vec![saved(voted(
            6,
            "Hades",
            VoteKind::WouldTry,
            "2026-10-05",
            false,
        ))];
        game_mut(&mut games, 6).vote.lists = [CO_OP].into();

        assert_eq!(
            saved_sections(&games, &some_lists()),
            vec![list_section(CO_OP, 1, &[6]), list_section(ON_SALE, 0, &[])]
        );
    }

    #[test]
    fn without_lists_there_are_no_sections() {
        assert_eq!(saved_sections(&with_lists(), &Lists::new()), vec![]);
    }

    #[test]
    fn only_saved_without_a_search_has_sections() {
        let games = with_lists();
        let lists = some_lists();
        let list = |show, search| {
            votes_list(
                &games,
                None,
                &lists,
                &settings(show, VotesOrder::Newest),
                search,
            )
        };

        assert!(!list(VotesShow::Saved, "").sections.is_empty());
        assert!(list(VotesShow::Saved, "tunic").sections.is_empty());
        assert!(list(VotesShow::WouldTry, "").sections.is_empty());
        assert!(list(VotesShow::All, "").sections.is_empty());
    }

    #[test]
    fn the_games_of_a_section_follow_the_order() {
        let games = with_lists();
        let list = votes_list(
            &games,
            None,
            &some_lists(),
            &settings(VotesShow::Saved, VotesOrder::Price),
            "",
        );

        assert_eq!(list.sections[0].games, ids(&[6, 7]));
    }

    #[test]
    fn the_saved_count_follows_bets_only_and_the_filters() {
        let games = with_saved();
        let passing = set(&[2, 8]);
        let by_filters = |order| {
            votes_list(
                &games,
                Some(&passing),
                &Lists::new(),
                &settings(VotesShow::Saved, order),
                "",
            )
        };

        let bets = votes_list(
            &games,
            None,
            &Lists::new(),
            &bets_only(VotesShow::Saved),
            "",
        );
        assert_eq!(bets.counts.saved, 2);
        assert_eq!(shown(&bets), ids(&[7, 2]));
        assert_eq!(by_filters(VotesOrder::Newest).counts.saved, 2);
        assert_eq!(shown(&by_filters(VotesOrder::Price)), ids(&[2, 8]));
    }

    #[test]
    fn a_game_that_loses_the_save_leaves_the_saved_segment() {
        let mut games = with_saved();
        game_mut(&mut games, 7).vote.saved = false;

        assert_eq!(newest(&games, VotesShow::Saved), ids(&[8, 2, 6]));
    }

    #[test]
    fn a_saved_vote_opens_on_the_saved_segment() {
        let mut vote = Vote::new(VoteKind::WouldTry, "2026-11-16");
        vote.saved = true;

        assert_eq!(segment_of_vote(&vote), VotesShow::Saved);
        assert_eq!(
            segment_of_vote(&Vote::new(VoteKind::WouldTry, "2026-11-16")),
            VotesShow::WouldTry
        );
    }

    #[test]
    fn a_later_has_no_filter_and_shows_only_in_all() {
        assert_eq!(
            segment_of_vote(&Vote::new(VoteKind::Later, "2026-10-20")),
            VotesShow::All
        );
        for show in [VotesShow::WouldTry, VotesShow::NotForMe] {
            assert!(!newest(&games(), show).contains(&AppId(3)));
        }
        assert!(newest(&games(), VotesShow::All).contains(&AppId(3)));
    }

    #[test]
    fn counts_the_votes_of_each_segment() {
        let counts = list_of(&games(), VotesShow::All, VotesOrder::Newest, "").counts;

        assert_eq!(counts.would_try, 3);
        assert_eq!(counts.not_for_me, 1);
        assert_eq!(counts.all, 5);
        assert_eq!(counts.of(VotesShow::WouldTry), 3);
        assert_eq!(counts.of(VotesShow::Saved), 0);
    }

    #[test]
    fn the_counts_ignore_the_search() {
        let counts = list_of(&games(), VotesShow::All, VotesOrder::Newest, "sat").counts;

        assert_eq!(counts.all, 5);
    }

    #[test]
    fn a_vote_opens_on_its_own_chip() {
        assert_eq!(
            segment_of_vote(&Vote::new(VoteKind::WouldTry, "2026-11-13")),
            VotesShow::WouldTry
        );
        assert_eq!(
            segment_of_vote(&Vote::new(VoteKind::NotForMe, "2026-11-13")),
            VotesShow::NotForMe
        );
    }

    fn summary(games: &[VotedGame], only_bets: bool, search: &str) -> Option<BetsSummary> {
        let settings = VotesSettings {
            only_bets,
            ..VotesSettings::default()
        };

        votes_list(games, None, &Lists::new(), &settings, search).bets
    }

    fn bets(would_try: usize, bets: usize, others: Option<f64>) -> Option<BetsSummary> {
        Some(BetsSummary {
            would_try,
            bets,
            others,
        })
    }

    #[test]
    fn the_bets_summary_compares_with_the_votes_since_the_first_bet() {
        let mut games = games();
        games.push(voted(6, "Tunic", VoteKind::NotForMe, "2026-10-25", false));

        assert_eq!(summary(&games, true, ""), bets(1, 2, Some(0.0)));
        assert_eq!(summary(&[], true, ""), None);
    }

    #[test]
    fn the_bets_summary_leaves_out_the_laters() {
        let mut games = games();
        games.push(voted(7, "Tchia", VoteKind::Later, "2026-10-26", true));

        assert_eq!(summary(&games, true, ""), bets(1, 2, None));
    }

    #[test]
    fn the_bets_summary_leaves_out_the_votes_from_a_search() {
        let mut games = games();
        let mut found = voted(8, "Hades", VoteKind::WouldTry, "2026-10-27", false);
        found.vote.searched = true;
        games.push(found);

        assert_eq!(summary(&games, true, ""), bets(1, 2, None));
    }

    #[test]
    fn the_bets_summary_shows_only_with_bets_only_and_without_a_search() {
        assert_eq!(summary(&games(), false, ""), None);
        assert_eq!(summary(&games(), true, "sat"), None);
        assert!(summary(&games(), true, "").is_some());
    }

    #[test]
    fn the_bets_summary_counts_every_vote_not_only_the_shown_ones() {
        let passing = set(&[5]);
        let settings = bets_only(VotesShow::NotForMe);
        let list = votes_list(&games(), Some(&passing), &Lists::new(), &settings, "");

        assert_eq!(list.bets, bets(1, 2, None));
        assert_eq!(shown(&list), ids(&[5]));
    }

    fn reason(
        games: &[VotedGame],
        settings: &VotesSettings,
        passing: Option<&BTreeSet<AppId>>,
        search: &str,
    ) -> Option<VotesEmpty> {
        votes_list(games, passing, &Lists::new(), settings, search).empty
    }

    #[test]
    fn a_list_with_games_has_no_reason_to_be_empty() {
        assert_eq!(
            reason(
                &games(),
                &settings(VotesShow::All, VotesOrder::Newest),
                None,
                ""
            ),
            None
        );
    }

    #[test]
    fn says_why_the_list_is_empty() {
        let not_for_me = settings(VotesShow::NotForMe, VotesOrder::Newest);
        let one = vec![voted(1, "Hades", VoteKind::WouldTry, "2026-10-01", false)];

        assert_eq!(
            reason(&[], &not_for_me, None, ""),
            Some(VotesEmpty::NoVotes)
        );
        assert_eq!(
            reason(&one, &not_for_me, None, ""),
            Some(VotesEmpty::Segment(VotesShow::NotForMe))
        );
        assert_eq!(
            reason(&one, &not_for_me, None, " nothing "),
            Some(VotesEmpty::Search)
        );
    }

    #[test]
    fn the_saved_segment_says_why_it_is_empty() {
        let saved = settings(VotesShow::Saved, VotesOrder::Newest);
        let one = vec![voted(1, "Hades", VoteKind::WouldTry, "2026-10-01", false)];
        let none = set(&[]);

        assert_eq!(reason(&one, &saved, None, ""), Some(VotesEmpty::NoSaved));
        assert_eq!(
            reason(&one, &saved, Some(&none), ""),
            Some(VotesEmpty::Filtered(VotesShow::Saved))
        );
        assert_eq!(reason(&one, &saved, None, "zzz"), Some(VotesEmpty::Search));
        assert_eq!(reason(&[], &saved, None, ""), Some(VotesEmpty::NoVotes));
    }

    #[test]
    fn says_when_no_vote_matches_the_filters() {
        let one = vec![voted(1, "Hades", VoteKind::WouldTry, "2026-10-01", false)];
        let none = set(&[]);

        for show in SEGMENTS {
            let reason = reason(&one, &settings(show, VotesOrder::Newest), Some(&none), "");

            assert_eq!(reason, Some(VotesEmpty::Filtered(show)));
        }
        assert_eq!(
            reason(&one, &bets_only(VotesShow::All), None, ""),
            Some(VotesEmpty::Filtered(VotesShow::All))
        );
        assert_eq!(
            reason(
                &one,
                &settings(VotesShow::All, VotesOrder::Newest),
                Some(&none),
                "zzz"
            ),
            Some(VotesEmpty::Search)
        );
    }

    #[test]
    fn the_filters_keep_only_the_passing_games_of_the_segment() {
        let games = games();
        let passing = set(&[1, 3, 5]);
        let list = |show| {
            votes_list(
                &games,
                Some(&passing),
                &Lists::new(),
                &settings(show, VotesOrder::Newest),
                "",
            )
        };

        assert_eq!(shown(&list(VotesShow::WouldTry)), ids(&[1]));
        assert_eq!(shown(&list(VotesShow::All)), ids(&[3, 5, 1]));
        assert_eq!(list(VotesShow::All).counts.would_try, 1);
        assert_eq!(list(VotesShow::All).counts.all, 3);
    }

    #[test]
    fn the_filters_keep_the_order() {
        let passing = set(&[1, 2, 3]);
        let list = votes_list(
            &games(),
            Some(&passing),
            &Lists::new(),
            &settings(VotesShow::All, VotesOrder::Price),
            "",
        );

        assert_eq!(shown(&list), ids(&[1, 3, 2]));
    }

    #[test]
    fn the_search_ignores_the_filters() {
        let passing = set(&[1]);
        let list = votes_list(
            &games(),
            Some(&passing),
            &Lists::new(),
            &settings(VotesShow::WouldTry, VotesOrder::Newest),
            "north",
        );

        assert_eq!(shown(&list), ids(&[5]));
    }

    #[test]
    fn no_chosen_filter_lets_every_game_through() {
        assert_eq!(
            list_of(&games(), VotesShow::All, VotesOrder::Newest, "")
                .counts
                .all,
            5
        );
    }

    fn with_owned() -> Vec<VotedGame> {
        let mut games = games();
        for id in [1, 4, 5] {
            game_mut(&mut games, id).owned = true;
        }
        games
    }

    #[test]
    fn the_owned_games_leave_the_games_to_buy_and_stay_in_all() {
        let games = with_owned();
        let counts = list_of(&games, VotesShow::WouldTry, VotesOrder::Newest, "").counts;

        assert_eq!(newest(&games, VotesShow::WouldTry), ids(&[2]));
        assert_eq!(counts.would_try, 1);
        assert_eq!(counts.not_for_me, 1);
        assert_eq!(counts.all, 5);
        assert_eq!(newest(&games, VotesShow::NotForMe), ids(&[5]));
    }

    #[test]
    fn a_saved_game_bought_leaves_saved() {
        let mut games = with_saved();
        game_mut(&mut games, 6).owned = true;
        let list = list_of(&games, VotesShow::Saved, VotesOrder::Newest, "");

        assert_eq!(shown(&list), ids(&[8, 7, 2]));
        assert_eq!(list.counts.saved, 3);
        assert!(newest(&games, VotesShow::All).contains(&AppId(6)));
    }

    #[test]
    fn an_owned_game_to_buy_opens_in_all() {
        let mut vote = Vote::new(VoteKind::WouldTry, "2026-10-05");
        vote.saved = true;
        assert_eq!(segment_of(&vote, false), VotesShow::Saved);
        assert_eq!(segment_of(&vote, true), VotesShow::All);
        let down = Vote::new(VoteKind::NotForMe, "2026-10-05");
        assert_eq!(segment_of(&down, true), VotesShow::NotForMe);
    }
}
