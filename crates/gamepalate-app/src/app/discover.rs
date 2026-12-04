use gamepalate_core::search::SearchOptions;

use super::Gamepalate;
use crate::discover::{
    DiscoverStart, discover_options, family_options, upcoming_family_options, upcoming_options,
};

impl Gamepalate {
    /// The options of a Discover opened now from the start.
    pub fn discover_options(&self) -> SearchOptions {
        discover_options(self.gui_settings().search)
    }

    /// What Discover opens with, on `family` when it was asked for one.
    pub fn discover_start(&self, family: Option<String>) -> DiscoverStart {
        let settings = self.gui_settings();
        let saved_options = discover_options(settings.search);
        let saved_upcoming = upcoming_options(settings.upcoming);
        let (options, upcoming) = match &family {
            Some(family) => (
                family_options(&saved_options, family),
                upcoming_family_options(&saved_upcoming, family),
            ),
            None => (saved_options.clone(), saved_upcoming.clone()),
        };

        DiscoverStart {
            options,
            upcoming,
            saved_options,
            saved_upcoming,
            families: self.family_names(),
            votes_last_day: self.votes_in_last_day(),
            bet_every: self.bet_every(),
            has_upcoming_games: self.has_upcoming_games(),
            revision: self.revision(),
        }
    }
}
