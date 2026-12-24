use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
    time::Instant,
};

use gamepalate_app::{AppId, GameDetails, thumbnail_screenshot};

const MAX_PAGES: usize = 50;

pub enum Page {
    /// Since when: the gallery shows the spinner after a moment.
    Loading(Instant),
    Ready(Arc<GameDetails>),
    Missing,
    Failed(String),
}

#[derive(Default)]
pub struct Pages {
    pages: HashMap<AppId, Page>,
}

impl Pages {
    pub fn get(&self, id: AppId) -> Option<&Page> {
        self.pages.get(&id)
    }

    pub(crate) fn details(&self, id: AppId) -> Option<&GameDetails> {
        match self.pages.get(&id) {
            Some(Page::Ready(details)) => Some(details),
            Some(Page::Loading(_) | Page::Missing | Page::Failed(_)) | None => None,
        }
    }

    pub fn is_screenshot(&self, url: &str) -> bool {
        self.pages.values().any(|page| {
            matches!(page, Page::Ready(details) if details.store.screenshot_urls.iter().any(|shot| shot == url
                    || thumbnail_screenshot(shot).as_deref() == Some(url))
                || details.store.trailers.iter().any(|trailer| trailer.poster_url.as_deref() == Some(url)
                    || trailer.thumbnail_url.as_deref() == Some(url)))
        })
    }

    pub fn want(&mut self, ids: &[AppId]) -> Vec<AppId> {
        let mut started = Vec::new();
        for &id in ids {
            if let Entry::Vacant(entry) = self.pages.entry(id) {
                entry.insert(Page::Loading(Instant::now()));
                started.push(id);
            }
        }
        started
    }

    pub fn loaded(&mut self, id: AppId, result: Result<Option<Arc<GameDetails>>, String>) {
        if let Some(page) = self.pages.get_mut(&id) {
            *page = match result {
                Ok(Some(details)) => Page::Ready(details),
                Ok(None) => Page::Missing,
                Err(reason) => Page::Failed(reason),
            };
        }
    }

    pub fn retry(&mut self, id: AppId) {
        if matches!(self.pages.get(&id), Some(Page::Failed(_))) {
            self.pages.remove(&id);
        }
    }

    pub fn keep_only(&mut self, nearby: &[AppId]) {
        if self.pages.len() <= MAX_PAGES {
            return;
        }
        self.pages
            .retain(|id, page| matches!(page, Page::Loading(_)) || nearby.contains(id));
    }
}

#[cfg(test)]
mod tests {
    use gamepalate_app::{ItemDetails, Trailer};

    use super::*;

    fn details() -> Result<Option<Arc<GameDetails>>, String> {
        Ok(Some(Arc::new(GameDetails {
            store: ItemDetails {
                short_description: None,
                developers: Vec::new(),
                release_date: None,
                header_url: None,
                screenshot_urls: vec!["https://example.com/ss_1.1920x1080.jpg".to_string()],
                trailers: vec![Trailer {
                    name: "Launch Trailer".to_string(),
                    poster_url: Some("https://example.com/poster.jpg".to_string()),
                    thumbnail_url: Some("https://example.com/poster.293x165.jpg".to_string()),
                    manifest_url: "https://example.com/dash_av1.mpd".to_string(),
                }],
                player_categories: Vec::new(),
                controller: None,
                italian: None,
                steam_deck: None,
                is_early_access: false,
            },
            modes: Vec::new(),
            deck: Vec::new(),
            protondb: None,
        })))
    }

    #[test]
    fn asks_once_for_each_game() {
        let mut pages = Pages::default();

        assert_eq!(
            pages.want(&[AppId(1), AppId(2), AppId(1)]),
            [AppId(1), AppId(2)]
        );
        assert!(pages.want(&[AppId(1), AppId(2)]).is_empty());
        assert!(matches!(pages.get(AppId(1)), Some(Page::Loading(_))));
    }

    #[test]
    fn keeps_what_arrives() {
        let mut pages = Pages::default();
        pages.want(&[AppId(1), AppId(2), AppId(3)]);

        pages.loaded(AppId(1), details());
        pages.loaded(AppId(2), Ok(None));
        pages.loaded(AppId(3), Err("down".to_string()));

        assert_eq!(
            pages.details(AppId(1)).unwrap().store.screenshot_urls.len(),
            1
        );
        assert!(matches!(pages.get(AppId(2)), Some(Page::Missing)));
        assert!(matches!(pages.get(AppId(3)), Some(Page::Failed(reason)) if reason == "down"));
        assert!(pages.want(&[AppId(2), AppId(3)]).is_empty());
    }

    #[test]
    fn knows_which_addresses_are_screenshots() {
        let mut pages = Pages::default();
        pages.want(&[AppId(1)]);
        pages.loaded(AppId(1), details());

        assert!(pages.is_screenshot("https://example.com/ss_1.1920x1080.jpg"));
        assert!(pages.is_screenshot("https://example.com/poster.jpg"));
        assert!(pages.is_screenshot("https://example.com/ss_1.116x65.jpg"));
        assert!(pages.is_screenshot("https://example.com/poster.293x165.jpg"));
        assert!(!pages.is_screenshot("https://example.com/header.jpg"));
    }

    #[test]
    fn asks_again_after_a_retry_only_if_it_failed() {
        let mut pages = Pages::default();
        pages.want(&[AppId(1), AppId(2)]);
        pages.loaded(AppId(1), Err("down".to_string()));
        pages.loaded(AppId(2), details());

        pages.retry(AppId(1));
        pages.retry(AppId(2));

        assert_eq!(pages.want(&[AppId(1), AppId(2)]), [AppId(1)]);
    }

    #[test]
    fn forgets_the_games_far_away_over_the_limit() {
        let mut pages = Pages::default();
        for id in 1..=MAX_PAGES as u32 + 1 {
            pages.want(&[AppId(id)]);
            pages.loaded(AppId(id), Ok(None));
        }
        pages.want(&[AppId(500)]);

        pages.keep_only(&[AppId(1)]);

        assert!(pages.get(AppId(1)).is_some());
        assert!(pages.get(AppId(500)).is_some());
        assert!(pages.get(AppId(2)).is_none());
    }

    #[test]
    fn ignores_details_for_a_forgotten_game() {
        let mut pages = Pages::default();

        pages.loaded(AppId(1), details());

        assert!(pages.get(AppId(1)).is_none());
    }
}
