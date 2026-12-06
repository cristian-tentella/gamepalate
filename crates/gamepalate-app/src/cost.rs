use gamepalate_core::game::Price;
use jiff::{civil::Date, tz::TimeZone};

use crate::Timestamp;

/// What a game costs now: free, or an amount in cents of the shown price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cost {
    Free,
    Cents(u32),
}

/// The final price with a discount; without one, `Free` if the original price is zero, else the
/// original price.
pub fn cost(price: &Price) -> Cost {
    match price.discount {
        Some(discount) => Cost::Cents(discount.final_cents),
        None if price.original_cents == 0 => Cost::Free,
        None => Cost::Cents(price.original_cents),
    }
}

/// When a discount ends, counted in days from `today`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndsIn {
    Today,
    Tomorrow,
    /// From 2 to 7.
    Days(u8),
    On(Date),
}

/// `None` if the date is out of range. `zone` and `today` come from the caller, once for a whole
/// list.
pub fn ends_in(end: Timestamp, zone: &TimeZone, today: Date) -> Option<EndsIn> {
    let end = jiff::Timestamp::from_millisecond(end.0)
        .ok()?
        .to_zoned(zone.clone())
        .date();
    let days = today.until(end).ok()?.get_days();

    Some(match days {
        ..=0 => EndsIn::Today,
        1 => EndsIn::Tomorrow,
        2..=7 => EndsIn::Days(days as u8),
        _ => EndsIn::On(end),
    })
}

#[cfg(test)]
mod tests {
    use gamepalate_core::game::Discount;

    use super::*;

    const NOW: Timestamp = Timestamp(1_793_638_800_000);
    const DAY: i64 = 24 * 3_600_000;

    fn price(original_cents: u32, discount: Option<u32>) -> Price {
        Price {
            original_cents,
            discount: discount.map(|final_cents| Discount {
                percent: 85,
                final_cents,
                end: None,
            }),
        }
    }

    #[test]
    fn a_discount_shows_the_final_price() {
        assert_eq!(cost(&price(1999, Some(299))), Cost::Cents(299));
    }

    #[test]
    fn a_discount_to_zero_is_not_free() {
        assert_eq!(cost(&price(1999, Some(0))), Cost::Cents(0));
    }

    #[test]
    fn without_a_discount_zero_is_free() {
        assert_eq!(cost(&price(0, None)), Cost::Free);
        assert_eq!(cost(&price(1999, None)), Cost::Cents(1999));
    }

    #[test]
    fn counts_the_days_until_the_discount_ends() {
        let today = Date::constant(2026, 11, 2);
        let ends = |days: i64| ends_in(Timestamp(NOW.0 + days * DAY), &TimeZone::UTC, today);

        assert_eq!(ends(-1), Some(EndsIn::Today));
        assert_eq!(ends(0), Some(EndsIn::Today));
        assert_eq!(ends(1), Some(EndsIn::Tomorrow));
        assert_eq!(ends(2), Some(EndsIn::Days(2)));
        assert_eq!(ends(7), Some(EndsIn::Days(7)));
        assert_eq!(ends(8), Some(EndsIn::On(Date::constant(2026, 11, 10))));
    }

    #[test]
    fn the_zone_moves_the_day() {
        let today = Date::constant(2026, 11, 2);
        let late = Timestamp(NOW.0 + 6 * 3_600_000);
        let tokyo = TimeZone::fixed(jiff::tz::offset(9));

        assert_eq!(ends_in(late, &TimeZone::UTC, today), Some(EndsIn::Today));
        assert_eq!(ends_in(late, &tokyo, today), Some(EndsIn::Tomorrow));
    }

    #[test]
    fn a_date_out_of_range_says_nothing() {
        let today = Date::constant(2026, 11, 2);

        assert_eq!(ends_in(Timestamp(i64::MAX), &TimeZone::UTC, today), None);
    }
}
