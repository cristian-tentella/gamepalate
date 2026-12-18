/// How long people typically play a game, from the median of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaytimeBand {
    Under5,
    From5To10,
    From10To20,
    From20To50,
    Over50,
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
}
