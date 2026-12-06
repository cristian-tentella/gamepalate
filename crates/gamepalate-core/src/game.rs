use crate::{
    ids::{AppId, TagId},
    timestamp::Timestamp,
};

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Game {
    pub id: AppId,
    pub name: String,
    pub price: Price,
    pub reviews: Reviews,
    pub is_early_access: bool,
    pub tags: Vec<GameTag>,
    pub developers: Vec<String>,
    pub franchises: Vec<String>,
    pub release_date: Option<Timestamp>,
}

/// A game Steam sells before it comes out: no reviews yet, and maybe no
/// price.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct UpcomingGame {
    pub id: AppId,
    pub name: String,
    pub price: Option<Price>,
    pub is_early_access: bool,
    pub tags: Vec<GameTag>,
    pub developers: Vec<String>,
    pub franchises: Vec<String>,
    pub release_date: Option<Timestamp>,
    pub release_precision: ReleasePrecision,
}

/// How much of the release date Steam shows: the whole date, the month,
/// the quarter, the year, or none of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ReleasePrecision {
    Day,
    Month,
    Quarter,
    Year,
    #[default]
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Price {
    pub original_cents: u32,
    pub discount: Option<Discount>,
}

impl Price {
    pub fn final_cents(&self) -> u32 {
        match self.discount {
            Some(discount) => discount.final_cents,
            None => self.original_cents,
        }
    }

    pub fn as_of(self, now: Timestamp) -> Price {
        match self.discount {
            Some(Discount { end: Some(end), .. }) if end <= now => Price {
                discount: None,
                ..self
            },
            _ => self,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Discount {
    pub percent: u8,
    pub final_cents: u32,
    pub end: Option<Timestamp>,
}

#[derive(Debug, Clone, PartialEq, Eq, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Reviews {
    pub total: u32,
    pub positive: u32,
}

impl Reviews {
    pub fn positive_share(&self) -> Option<f64> {
        (self.total > 0).then(|| f64::from(self.positive) / f64::from(self.total))
    }

    pub fn positive_percent(&self) -> Option<u8> {
        if self.total == 0 {
            return None;
        }
        let percent = (f64::from(self.positive) * 100.0 / f64::from(self.total)).round();
        Some(percent.min(100.0) as u8)
    }
}

#[derive(Debug, Clone, PartialEq, Copy)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct GameTag {
    pub id: TagId,
    pub weight: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reviews(total: u32, positive: u32) -> Reviews {
        Reviews { total, positive }
    }

    #[test]
    fn positive_share_is_none_without_reviews() {
        assert_eq!(reviews(0, 0).positive_share(), None);
        assert_eq!(reviews(0, 0).positive_percent(), None);
    }

    #[test]
    fn positive_share_is_the_plain_ratio() {
        assert_eq!(reviews(1, 1).positive_share(), Some(1.0));
        assert_eq!(reviews(4, 3).positive_share(), Some(0.75));
    }

    #[test]
    fn positive_percent_rounds_to_a_whole_number() {
        assert_eq!(reviews(1, 1).positive_percent(), Some(100));
        assert_eq!(reviews(4, 3).positive_percent(), Some(75));
        assert_eq!(reviews(200, 153).positive_percent(), Some(77));
        assert_eq!(reviews(10, 0).positive_percent(), Some(0));
    }

    #[test]
    fn positive_percent_stops_at_100_on_dirty_data() {
        assert_eq!(reviews(10, 50).positive_percent(), Some(100));
        assert_eq!(reviews(1, u32::MAX).positive_percent(), Some(100));
    }

    fn price_with_discount(end: Option<Timestamp>) -> Price {
        Price {
            original_cents: 2000,
            discount: Some(Discount {
                percent: 50,
                final_cents: 1000,
                end,
            }),
        }
    }

    #[test]
    fn as_of_without_discount_returns_same_price() {
        let price_without_discount = Price {
            original_cents: 2000,
            discount: None,
        };
        assert_eq!(
            price_without_discount.as_of(Timestamp(100)),
            price_without_discount
        );
    }

    #[test]
    fn as_of_removes_expired_discount() {
        let price_with_discount = price_with_discount(Some(Timestamp(50)));
        let result = price_with_discount.as_of(Timestamp(100));
        assert_eq!(result.discount, None);
        assert_eq!(result.final_cents(), 2000);
    }

    #[test]
    fn as_of_keeps_active_discount() {
        let price = price_with_discount(Some(Timestamp(200)));
        assert_eq!(price.as_of(Timestamp(100)), price);
    }
}
