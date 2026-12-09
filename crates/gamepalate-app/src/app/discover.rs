use std::sync::Arc;

use gamepalate_core::search::SearchOptions;

use super::Gamepalate;
use crate::discover::{
    Answer, DiscoverStart, ListAnswer, ListOptions, Request, discover_options, family_options,
    saved_new_options, upcoming_family_options, upcoming_options, without_window,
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
        let saved_new = saved_new_options(settings.new, &saved_options);
        let saved_upcoming = upcoming_options(settings.upcoming);
        let (options, new, upcoming) = match &family {
            Some(family) => (
                family_options(&saved_options, family),
                family_options(&saved_new, family),
                upcoming_family_options(&saved_upcoming, family),
            ),
            None => (
                saved_options.clone(),
                saved_new.clone(),
                saved_upcoming.clone(),
            ),
        };

        DiscoverStart {
            options,
            new,
            upcoming,
            saved_options,
            saved_new,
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
            Request::SaveOptions(ListOptions::New(new)) => Answer::OptionsSaved(
                self.change_gui_settings(|settings| settings.new = Some(without_window(new)))
                    .map_err(Arc::new),
            ),
            Request::SaveOptions(ListOptions::Upcoming(upcoming)) => Answer::OptionsSaved(
                self.change_gui_settings(|settings| settings.upcoming = upcoming)
                    .map_err(Arc::new),
            ),
            Request::Vote {
                id,
                kind,
                bet,
                note,
            } => {
                let result = self.vote(id, kind, bet, false, note).map_err(Arc::new);
                Answer::Voted {
                    kind,
                    result,
                    votes_last_day: self.votes_in_last_day(),
                }
            }
            Request::Played { id, name } => Answer::Played {
                name,
                result: self.set_played_elsewhere(id, true).map_err(Arc::new),
            },
            Request::UndoPlayed { id } => Answer::PlayedUndone(
                self.set_played_elsewhere(id, false)
                    .map(|_| ())
                    .map_err(Arc::new),
            ),
            Request::Save(save) => {
                let result = self
                    .save(save.id, save.change, save.bet, false, save.note.clone())
                    .map(|()| self.saved_lists(save.id))
                    .map_err(Arc::new);
                Answer::Saved {
                    save,
                    result,
                    votes_last_day: self.votes_in_last_day(),
                }
            }
            Request::SetNote { id, note } => {
                Answer::NoteSet(self.set_note(id, note).map_err(Arc::new))
            }
            Request::CreateList { id, name } => Answer::ListCreated {
                id,
                result: self.create_list(&name).map_err(Arc::new),
            },
        }
    }
}
