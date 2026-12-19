use crate::ids::AppId;

/// The typical minutes played of a game: the 25th percentile, the median and the 75th.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypicalMinutes {
    pub low: u32,
    pub median: u32,
    pub high: u32,
}

/// The typical playtime of each game, as it is in `playtime.bin`. Empty when there is no file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playtimes {
    date: u32,
    ids: Vec<AppId>,
    minutes: Vec<TypicalMinutes>,
}

impl Playtimes {
    /// `None` when the ids are not in strictly ascending order, the minutes are not one trio
    /// per id, or a trio is zero or out of order.
    pub fn new(date: u32, ids: Vec<AppId>, minutes: Vec<TypicalMinutes>) -> Option<Playtimes> {
        let sorted = ids.windows(2).all(|pair| pair[0] < pair[1]);
        let ordered = minutes
            .iter()
            .all(|m| m.low != 0 && m.low <= m.median && m.median <= m.high);
        if !sorted || ids.len() != minutes.len() || !ordered {
            return None;
        }
        Some(Playtimes { date, ids, minutes })
    }

    /// The day of the data, as `YYYYMMDD`.
    pub fn date(&self) -> u32 {
        self.date
    }

    pub fn len(&self) -> usize {
        self.ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    pub fn get(&self, appid: AppId) -> Option<TypicalMinutes> {
        let at = self.ids.binary_search(&appid).ok()?;
        Some(self.minutes[at])
    }
}

/// How long people typically play a game, from the median of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlaytimeBand {
    Under5,
    From5To10,
    From10To20,
    From20To50,
    Over50,
}

impl PlaytimeBand {
    pub const ALL: [PlaytimeBand; 5] = [
        PlaytimeBand::Under5,
        PlaytimeBand::From5To10,
        PlaytimeBand::From10To20,
        PlaytimeBand::From20To50,
        PlaytimeBand::Over50,
    ];

    /// The text of the band in `gui.toml`.
    pub fn key(self) -> &'static str {
        match self {
            PlaytimeBand::Under5 => "under-5",
            PlaytimeBand::From5To10 => "5-10",
            PlaytimeBand::From10To20 => "10-20",
            PlaytimeBand::From20To50 => "20-50",
            PlaytimeBand::Over50 => "over-50",
        }
    }

    pub fn from_key(key: &str) -> Option<PlaytimeBand> {
        PlaytimeBand::ALL.into_iter().find(|band| band.key() == key)
    }
}

/// The band of a median in minutes: 5, 10, 20 and 50 hours start a band, and the low end is in it.
pub fn playtime_band(median_minutes: u32) -> PlaytimeBand {
    match median_minutes {
        0..300 => PlaytimeBand::Under5,
        300..600 => PlaytimeBand::From5To10,
        600..1200 => PlaytimeBand::From10To20,
        1200..3000 => PlaytimeBand::From20To50,
        _ => PlaytimeBand::Over50,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trio(low: u32, median: u32, high: u32) -> TypicalMinutes {
        TypicalMinutes { low, median, high }
    }

    #[test]
    fn the_low_end_of_a_band_is_in_it() {
        for (minutes, band) in [
            (1, PlaytimeBand::Under5),
            (299, PlaytimeBand::Under5),
            (300, PlaytimeBand::From5To10),
            (599, PlaytimeBand::From5To10),
            (600, PlaytimeBand::From10To20),
            (1199, PlaytimeBand::From10To20),
            (1200, PlaytimeBand::From20To50),
            (2999, PlaytimeBand::From20To50),
            (3000, PlaytimeBand::Over50),
            (u32::MAX, PlaytimeBand::Over50),
        ] {
            assert_eq!(playtime_band(minutes), band, "{minutes}");
        }
    }

    #[test]
    fn the_keys_of_the_bands_read_back() {
        for band in PlaytimeBand::ALL {
            assert_eq!(PlaytimeBand::from_key(band.key()), Some(band));
        }
        assert_eq!(PlaytimeBand::from_key("5-10 h"), None);
    }

    #[test]
    fn the_table_refuses_what_is_not_sorted_or_not_whole() {
        let ids = |list: &[u32]| list.iter().copied().map(AppId).collect::<Vec<_>>();

        let table = Playtimes::new(1, ids(&[10, 30]), vec![trio(1, 2, 3), trio(5, 5, 5)]).unwrap();
        assert_eq!(table.get(AppId(30)), Some(trio(5, 5, 5)));
        assert_eq!(table.get(AppId(20)), None);
        assert!(Playtimes::new(1, ids(&[30, 10]), vec![trio(1, 2, 3); 2]).is_none());
        assert!(Playtimes::new(1, ids(&[10, 10]), vec![trio(1, 2, 3); 2]).is_none());
        assert!(Playtimes::new(1, ids(&[10]), vec![]).is_none());
        for bad in [trio(0, 1, 2), trio(3, 2, 1), trio(1, 3, 2)] {
            assert!(
                Playtimes::new(1, ids(&[10]), vec![bad]).is_none(),
                "{bad:?}"
            );
        }
    }
}
