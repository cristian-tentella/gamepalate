use std::cmp::Reverse;

use gamepalate_core::game::Price;

/// The orders Votes and Refine share, which look at the price, the day a game was added and its
/// name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameOrder {
    /// The most recent day first, the games without a day last.
    Newest,
    /// The lowest final price first, the games without a price last.
    Price,
    /// The highest discount first, then the lowest price.
    Discount,
}

/// What a game says to the shared orders.
#[derive(Debug, Clone, Copy)]
pub struct OrderKey<'a> {
    pub price: Option<Price>,
    /// The day the vote was cast or the game went in the wishlist, as `YYYY-MM-DD`.
    pub added: Option<&'a str>,
    pub name: &'a str,
}

type SortKey = (Reverse<u8>, u32, Reverse<Option<String>>, String);

fn price_key(price: Option<Price>) -> u32 {
    price.map_or(u32::MAX, |price| price.final_cents())
}

fn discount_key(price: Option<Price>) -> u8 {
    price
        .and_then(|price| price.discount)
        .map_or(0, |discount| discount.percent)
}

/// Sorts `rows` in `order`; the lowercase name is the last criterion, and a game that ties on it
/// too stays where it was.
pub fn sort_games<T>(rows: &mut [T], order: GameOrder, key: impl Fn(&T) -> OrderKey<'_>) {
    rows.sort_by_cached_key(|row| {
        let key = key(row);
        let name = key.name.to_lowercase();
        let sort: SortKey = match order {
            GameOrder::Newest => (Reverse(0), 0, Reverse(key.added.map(str::to_string)), name),
            GameOrder::Price => (Reverse(0), price_key(key.price), Reverse(None), name),
            GameOrder::Discount => (
                Reverse(discount_key(key.price)),
                price_key(key.price),
                Reverse(None),
                name,
            ),
        };
        sort
    });
}

#[cfg(test)]
mod tests {
    use gamepalate_core::game::Discount;

    use super::*;

    struct Row {
        id: u32,
        name: &'static str,
        price: Option<Price>,
        added: Option<&'static str>,
    }

    fn row(id: u32, name: &'static str, cents: Option<(u32, Option<u8>)>) -> Row {
        Row {
            id,
            name,
            price: cents.map(|(cents, percent)| Price {
                original_cents: cents,
                discount: percent.map(|percent| Discount {
                    percent,
                    final_cents: cents * u32::from(100 - percent) / 100,
                    end: None,
                }),
            }),
            added: None,
        }
    }

    fn sorted(mut rows: Vec<Row>, order: GameOrder) -> Vec<u32> {
        sort_games(&mut rows, order, |row| OrderKey {
            price: row.price,
            added: row.added,
            name: row.name,
        });
        rows.into_iter().map(|row| row.id).collect()
    }

    fn priced() -> Vec<Row> {
        vec![
            row(1, "Dear", Some((3000, Some(50)))),
            row(2, "Cheap", Some((500, None))),
            row(3, "Off", Some((2000, Some(75)))),
            row(4, "Unpriced", None),
        ]
    }

    #[test]
    fn price_puts_the_games_without_one_last() {
        assert_eq!(sorted(priced(), GameOrder::Price), [2, 3, 1, 4]);
    }

    #[test]
    fn discount_goes_first_then_price() {
        assert_eq!(sorted(priced(), GameOrder::Discount), [3, 1, 2, 4]);
    }

    #[test]
    fn ties_on_the_price_go_by_the_lowercase_name() {
        let rows = vec![
            row(1, "beta", Some((500, None))),
            row(2, "Alpha", Some((500, None))),
        ];

        assert_eq!(sorted(rows, GameOrder::Price), [2, 1]);
    }

    #[test]
    fn newest_puts_the_games_without_a_day_last() {
        let mut rows = vec![
            row(1, "Old", None),
            row(2, "Undated", None),
            row(3, "New", None),
        ];
        rows[0].added = Some("2026-01-02");
        rows[2].added = Some("2026-03-04");

        assert_eq!(sorted(rows, GameOrder::Newest), [3, 1, 2]);
    }
}
