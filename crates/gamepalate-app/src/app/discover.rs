use std::sync::Arc;

use gamepalate_core::search::SearchOptions;

use super::Gamepalate;
use crate::discover::{
    Answer, DiscoverStart, ListAnswer, ListOptions, Request, discover_options, family_options,
    upcoming_family_options, upcoming_options,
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

    /// Runs a request of Discover. It blocks: the view runs it on another thread.
    pub fn discover_answer(&self, request: Request) -> Answer {
        match request {
            Request::Recommend { search, options } => Answer::Released(ListAnswer::First {
                search,
                result: self.recommend(&options),
            }),
            Request::RecommendAfter {
                search,
                options,
                continuation,
            } => Answer::Released(ListAnswer::Next {
                search,
                result: self.recommend_after(&options, &continuation),
            }),
            Request::Upcoming { search, options } => Answer::Upcoming(ListAnswer::First {
                search,
                result: self.upcoming(&options),
            }),
            Request::UpcomingAfter {
                search,
                options,
                shown,
            } => Answer::Upcoming(ListAnswer::Next {
                search,
                result: self.upcoming_after(&options, &shown),
            }),
            Request::SaveOptions(ListOptions::Released(search)) => Answer::OptionsSaved(
                self.change_gui_settings(|settings| settings.search = search)
                    .map_err(Arc::new),
            ),
            Request::SaveOptions(ListOptions::Upcoming(upcoming)) => Answer::OptionsSaved(
                self.change_gui_settings(|settings| settings.upcoming = upcoming)
                    .map_err(Arc::new),
            ),
        }
    }
}
