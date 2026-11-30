use std::collections::{HashMap, HashSet};

use crate::{
    game::{Game, UpcomingGame},
    ids::AppId,
    store_item::{CatalogEntry, StoreItem},
    timestamp::Timestamp,
};

pub fn changed_apps(
    current: impl IntoIterator<Item = (AppId, u64)>,
    previous: &HashMap<AppId, u64>,
) -> Vec<AppId> {
    current
        .into_iter()
        .filter(|(id, price_change_number)| previous.get(id) != Some(price_change_number))
        .map(|(id, _)| id)
        .collect()
}

pub struct KnownApps {
    listed: HashSet<AppId>,
    now: Timestamp,
    decided: HashMap<AppId, Option<CatalogEntry>>,
}

impl KnownApps {
    pub fn new(listed: impl IntoIterator<Item = AppId>, now: Timestamp) -> KnownApps {
        KnownApps {
            listed: listed.into_iter().collect(),
            now,
            decided: HashMap::new(),
        }
    }

    pub fn add(&mut self, asked: &[AppId], items: Vec<StoreItem>) -> usize {
        let mut found: HashMap<AppId, StoreItem> =
            items.into_iter().map(|item| (item.id, item)).collect();

        let mut decided = 0;
        for id in asked {
            if !self.listed.contains(id) || self.decided.contains_key(id) {
                continue;
            }
            let entry = found.remove(id).and_then(|item| item.into_entry(self.now));
            self.decided.insert(*id, entry);
            decided += 1;
        }
        decided
    }

    /// The games out now and the games still to come out.
    pub fn into_games(self) -> (Vec<Game>, Vec<UpcomingGame>) {
        let mut games = Vec::new();
        let mut upcoming = Vec::new();
        for entry in self.decided.into_values().flatten() {
            match entry {
                CatalogEntry::Released(game) => games.push(game),
                CatalogEntry::Upcoming(game) => upcoming.push(game),
            }
        }
        (games, upcoming)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        game::{ReleasePrecision, Reviews},
        ids::TagId,
        store_item::{ItemPrice, ItemTag},
    };

    const NOW: Timestamp = Timestamp(1_793_638_800_000);

    fn item(id: u32, name: &str) -> StoreItem {
        StoreItem {
            id: AppId(id),
            name: name.to_string(),
            app_type: 0,
            is_free: false,
            is_early_access: false,
            is_coming_soon: false,
            release_date: Some(Timestamp(NOW.0 - 1)),
            release_precision: ReleasePrecision::Day,
            price: Some(ItemPrice {
                final_cents: 999,
                original_cents: 999,
                discount_percent: 0,
                discount_end: None,
            }),
            formatted_price: Some("9,99€".to_string()),
            reviews: Reviews {
                total: 10,
                positive: 9,
            },
            tags: vec![ItemTag {
                id: TagId(19),
                weight: 1.0,
            }],
            developers: Vec::new(),
            franchises: Vec::new(),
        }
    }

    fn names(known: KnownApps) -> Vec<(u32, String)> {
        let mut games: Vec<(u32, String)> = known
            .into_games()
            .0
            .into_iter()
            .map(|game| (game.id.0, game.name))
            .collect();
        games.sort();
        games
    }

    #[test]
    fn new_apps_and_changed_price_change_numbers_are_asked() {
        let previous = HashMap::from([(AppId(1), 10), (AppId(2), 20)]);

        let changed = changed_apps([(AppId(1), 10), (AppId(2), 21), (AppId(3), 30)], &previous);

        assert_eq!(changed, [AppId(2), AppId(3)]);
    }

    #[test]
    fn the_first_answer_about_an_app_decides_it() {
        let mut known = KnownApps::new([AppId(1)], NOW);

        known.add(&[AppId(1)], vec![item(1, "New")]);
        known.add(&[AppId(1)], vec![item(1, "Old")]);

        assert_eq!(names(known), [(1, "New".to_string())]);
    }

    #[test]
    fn an_app_steam_no_longer_had_stays_out_even_if_older_answers_had_it() {
        let mut known = KnownApps::new([AppId(1)], NOW);

        known.add(&[AppId(1)], vec![]);
        known.add(&[AppId(1)], vec![item(1, "Old")]);

        assert!(names(known).is_empty());
    }

    #[test]
    fn apps_no_longer_listed_are_left_out() {
        let mut known = KnownApps::new([AppId(1)], NOW);

        known.add(
            &[AppId(1), AppId(2)],
            vec![item(1, "Kept"), item(2, "Delisted")],
        );

        assert_eq!(names(known), [(1, "Kept".to_string())]);
    }

    #[test]
    fn games_are_classified_with_the_new_now() {
        let mut upcoming = item(1, "Upcoming");
        upcoming.release_date = Some(Timestamp(NOW.0 + 1000));
        let mut ended = item(2, "Discount ended");
        ended.price = Some(ItemPrice {
            final_cents: 499,
            original_cents: 999,
            discount_percent: 50,
            discount_end: Some(Timestamp(NOW.0 + 1000)),
        });
        let later = Timestamp(NOW.0 + 2000);
        let mut known = KnownApps::new([AppId(1), AppId(2)], later);

        known.add(&[AppId(1), AppId(2)], vec![upcoming, ended]);

        let (games, upcoming) = known.into_games();
        assert_eq!(games.len(), 2);
        assert!(upcoming.is_empty());
        let ended = games.iter().find(|game| game.id == AppId(2)).unwrap();
        assert_eq!(ended.price.discount, None);
    }

    #[test]
    fn adding_tells_how_many_apps_it_decided() {
        let mut known = KnownApps::new([AppId(1), AppId(2)], NOW);

        assert_eq!(known.add(&[AppId(1), AppId(3)], vec![item(1, "New")]), 1);
        assert_eq!(known.add(&[AppId(1), AppId(2)], vec![]), 1);
        assert_eq!(known.add(&[AppId(2)], vec![item(2, "Old")]), 0);
    }

    #[test]
    fn upcoming_games_come_apart_from_the_games() {
        let mut upcoming = item(2, "Upcoming");
        upcoming.is_coming_soon = true;
        let mut known = KnownApps::new([AppId(1), AppId(2)], NOW);

        known.add(&[AppId(1), AppId(2)], vec![item(1, "Out"), upcoming]);

        let (games, upcoming) = known.into_games();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, AppId(1));
        assert_eq!(upcoming.len(), 1);
        assert_eq!(upcoming[0].id, AppId(2));
    }

    #[test]
    fn a_game_out_after_an_upcoming_answer_is_only_a_game() {
        let mut before = item(1, "Before");
        before.is_coming_soon = true;
        let mut known = KnownApps::new([AppId(1)], NOW);

        known.add(&[AppId(1)], vec![item(1, "Out")]);
        known.add(&[AppId(1)], vec![before]);

        let (games, upcoming) = known.into_games();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Out");
        assert!(upcoming.is_empty());
    }
}
