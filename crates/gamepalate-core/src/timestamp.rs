#[derive(Debug, Clone, PartialEq, Eq, Copy, PartialOrd, Ord)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Timestamp(pub i64);

impl Timestamp {
    pub fn ms_since(self, earlier: Timestamp) -> i64 {
        self.0 - earlier.0
    }
}

const DAY_MS: i64 = 86_400_000;

/// The year of a timestamp in UTC, from the days since the epoch (civil-from-days).
pub fn utc_year(timestamp: Timestamp) -> i32 {
    let days = timestamp.0.div_euclid(DAY_MS) + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let year = year_of_era + era * 400 + i64::from(month_from_march >= 10);
    year as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_epoch_is_1970() {
        assert_eq!(utc_year(Timestamp(0)), 1970);
    }

    #[test]
    fn the_year_changes_at_midnight_utc() {
        // 2025-01-01T00:00:00Z
        let new_year = 1_735_689_600_000;
        assert_eq!(utc_year(Timestamp(new_year - 1)), 2024);
        assert_eq!(utc_year(Timestamp(new_year)), 2025);
    }

    #[test]
    fn a_leap_year_has_its_last_day() {
        // 2024-02-29T12:00:00Z, 2024-12-31T23:59:59.999Z
        assert_eq!(utc_year(Timestamp(1_709_208_000_000)), 2024);
        assert_eq!(utc_year(Timestamp(1_735_689_599_999)), 2024);
    }

    #[test]
    fn a_date_before_1970_counts_backwards() {
        assert_eq!(utc_year(Timestamp(-1)), 1969);
        // 1900-01-01T00:00:00Z
        assert_eq!(utc_year(Timestamp(-2_208_988_800_000)), 1900);
        assert_eq!(utc_year(Timestamp(-2_208_988_800_001)), 1899);
    }
}
