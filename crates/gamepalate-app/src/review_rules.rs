use gamepalate_core::game::Reviews;

/// The shown percentage must beat the counted one by this many points to warrant a warning.
pub const FEW_REVIEWS_GAP: f64 = 5.0;

/// A game whose few reviews count for less than they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FewReviews {
    pub total: u32,
    pub shown_percent: u8,
    pub counted_percent: u8,
}

/// `None` without reviews, or when the counted quality is within `FEW_REVIEWS_GAP` points of the
/// shown percentage.
pub fn few_reviews(reviews: &Reviews, quality: f64) -> Option<FewReviews> {
    let shown = reviews.positive_percent()?;
    let counted = (quality * 100.0).round();

    (f64::from(shown) - counted >= FEW_REVIEWS_GAP).then_some(FewReviews {
        total: reviews.total,
        shown_percent: shown,
        counted_percent: counted as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warns_only_when_few_reviews_count_less() {
        let few = Reviews {
            total: 20,
            positive: 19,
        };
        let many = Reviews {
            total: 43_506,
            positive: 40_461,
        };

        assert_eq!(
            few_reviews(&few, 0.764),
            Some(FewReviews {
                total: 20,
                shown_percent: 95,
                counted_percent: 76,
            })
        );
        assert_eq!(few_reviews(&many, 0.927), None);
        assert_eq!(
            few_reviews(
                &Reviews {
                    total: 0,
                    positive: 0
                },
                0.0
            ),
            None
        );
    }

    #[test]
    fn the_gap_is_five_points_or_more() {
        let reviews = Reviews {
            total: 100,
            positive: 90,
        };

        assert!(few_reviews(&reviews, 0.85).is_some());
        assert_eq!(few_reviews(&reviews, 0.86), None);
    }
}
