use gamepalate_steam::deck::{CheckResult, DeckCheck, ProtonDb, ProtonTier};
use gamepalate_steam::details::SteamDeck;

/// With fewer reports than this, ProtonDB says too little to change the rating.
pub const MIN_PROTONDB_REPORTS: u32 = 5;

/// How well a game runs on Steam Deck, from Valve's verdict and ProtonDB's tier together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckRating {
    Great,
    Good,
    Rough,
    Broken,
}

impl DeckRating {
    /// Good or better: the game runs well enough on Steam Deck.
    pub fn runs(self) -> bool {
        matches!(self, DeckRating::Great | DeckRating::Good)
    }
}

/// Valve sets the band and ProtonDB picks within it: ProtonDB moves Valve's verdict by one step at
/// most, and only with enough reports. Without Valve, ProtonDB alone decides. `None` when neither
/// says anything useful.
pub fn deck_rating(deck: Option<SteamDeck>, protondb: Option<ProtonDb>) -> Option<DeckRating> {
    use ProtonTier::{Borked, Bronze, Gold, Native, Pending, Platinum, Silver};

    let tier = protondb
        .filter(|protondb| protondb.reports >= MIN_PROTONDB_REPORTS && protondb.tier != Pending)
        .map(|protondb| protondb.tier);
    let rating = match (deck, tier) {
        (Some(SteamDeck::Verified), _) => DeckRating::Great,
        (Some(SteamDeck::Playable), Some(Silver | Bronze | Borked)) => DeckRating::Rough,
        (Some(SteamDeck::Playable), _) => DeckRating::Good,
        (Some(SteamDeck::Unsupported), Some(Platinum | Native | Gold)) => DeckRating::Rough,
        (Some(SteamDeck::Unsupported), _) => DeckRating::Broken,
        (None, Some(Platinum | Native)) => DeckRating::Great,
        (None, Some(Gold)) => DeckRating::Good,
        (None, Some(Silver | Bronze)) => DeckRating::Rough,
        (None, Some(Borked)) => DeckRating::Broken,
        (None, Some(Pending) | None) => return None,
    };

    Some(rating)
}

/// The checks of the report in the order of the tooltip: what fails, what to watch, the notes,
/// then what works. Inside each group the order is Valve's.
pub fn deck_order(checks: &[DeckCheck]) -> Vec<&DeckCheck> {
    let mut ordered: Vec<&DeckCheck> = checks.iter().collect();
    ordered.sort_by_key(|check| match check.result {
        CheckResult::Failed => 0,
        CheckResult::Warning => 1,
        CheckResult::Note => 2,
        CheckResult::Passed => 3,
    });

    ordered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proton(tier: ProtonTier, reports: u32) -> Option<ProtonDb> {
        Some(ProtonDb { tier, reports })
    }

    #[test]
    fn valve_sets_the_band_and_protondb_picks_within_it() {
        let rating = |deck, tier| deck_rating(Some(deck), proton(tier, 100));

        assert_eq!(
            rating(SteamDeck::Verified, ProtonTier::Borked),
            Some(DeckRating::Great)
        );
        assert_eq!(
            rating(SteamDeck::Playable, ProtonTier::Platinum),
            Some(DeckRating::Good)
        );
        assert_eq!(
            rating(SteamDeck::Playable, ProtonTier::Silver),
            Some(DeckRating::Rough)
        );
        assert_eq!(
            rating(SteamDeck::Unsupported, ProtonTier::Platinum),
            Some(DeckRating::Rough)
        );
        assert_eq!(
            rating(SteamDeck::Unsupported, ProtonTier::Silver),
            Some(DeckRating::Broken)
        );
    }

    #[test]
    fn without_valve_protondb_decides() {
        let rating = |tier| deck_rating(None, proton(tier, 100));

        assert_eq!(rating(ProtonTier::Native), Some(DeckRating::Great));
        assert_eq!(rating(ProtonTier::Gold), Some(DeckRating::Good));
        assert_eq!(rating(ProtonTier::Bronze), Some(DeckRating::Rough));
        assert_eq!(rating(ProtonTier::Borked), Some(DeckRating::Broken));
        assert_eq!(rating(ProtonTier::Pending), None);
        assert_eq!(deck_rating(None, None), None);
    }

    #[test]
    fn good_and_better_run() {
        assert!(DeckRating::Great.runs());
        assert!(DeckRating::Good.runs());
        assert!(!DeckRating::Rough.runs());
        assert!(!DeckRating::Broken.runs());
    }

    #[test]
    fn a_few_protondb_reports_do_not_count() {
        assert_eq!(deck_rating(None, proton(ProtonTier::Platinum, 4)), None);
        assert_eq!(
            deck_rating(Some(SteamDeck::Playable), proton(ProtonTier::Borked, 4)),
            Some(DeckRating::Good)
        );
        assert_eq!(
            deck_rating(None, proton(ProtonTier::Platinum, 5)),
            Some(DeckRating::Great)
        );
    }

    #[test]
    fn the_tooltip_lists_failures_then_warnings_then_notes_then_what_works() {
        let check = |result, text| DeckCheck { result, text };
        let checks = [
            check(CheckResult::Passed, "a"),
            check(CheckResult::Note, "b"),
            check(CheckResult::Warning, "c"),
            check(CheckResult::Passed, "d"),
            check(CheckResult::Failed, "e"),
            check(CheckResult::Warning, "f"),
        ];

        let texts: Vec<&str> = deck_order(&checks).iter().map(|c| c.text).collect();

        assert_eq!(texts, ["e", "c", "f", "b", "a", "d"]);
        assert!(deck_order(&[]).is_empty());
    }
}
