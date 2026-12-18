use std::{io::Read, path::Path};

use gamepalate_core::ids::AppId;

pub const PLAYTIME_FILE: &str = "playtime.bin";

const SIGNATURE: &[u8; 8] = b"GPPLAYTM";
const VERSION: u32 = 1;
const HEADER_BYTES: usize = 8 + 3 * 4;
pub const MAX_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PlaytimeError {
    #[error("could not read {path}: {source}")]
    Read {
        path: std::path::PathBuf,
        source: std::io::Error,
    },

    #[error("the file is bigger than {MAX_BYTES} bytes")]
    TooLarge,

    #[error("the file is shorter than its header")]
    NoHeader,

    #[error("the file does not start with the playtime signature")]
    BadSignature,

    #[error("version {0} of the format is not known")]
    BadVersion(u32),

    #[error("the file has {found} bytes, and its header says {expected}")]
    BadLength { expected: u128, found: u128 },

    #[error("the file has no games")]
    Empty,

    #[error("the app ids are not in strictly ascending order")]
    Unsorted,

    #[error("the hours of a game are zero or out of order")]
    BadHours,
}

/// The typical minutes played of a game: the 25th percentile, the median and the 75th.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypicalMinutes {
    pub low: u32,
    pub median: u32,
    pub high: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Playtimes {
    date: u32,
    ids: Vec<AppId>,
    minutes: Vec<TypicalMinutes>,
}

impl Playtimes {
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

/// A missing file is `Ok(None)`: the table is optional.
pub fn load_playtimes(path: &Path) -> Result<Option<Playtimes>, PlaytimeError> {
    let read_error = |source| PlaytimeError::Read {
        path: path.to_path_buf(),
        source,
    };
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(read_error(error)),
    };
    let length = file.metadata().map_err(read_error)?.len();
    if length > MAX_BYTES {
        return Err(PlaytimeError::TooLarge);
    }

    let mut bytes = Vec::with_capacity(length as usize);
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    parse_playtimes(&bytes).map(Some)
}

pub fn parse_playtimes(bytes: &[u8]) -> Result<Playtimes, PlaytimeError> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(PlaytimeError::TooLarge);
    }
    if bytes.len() < HEADER_BYTES {
        return Err(PlaytimeError::NoHeader);
    }
    if &bytes[..8] != SIGNATURE {
        return Err(PlaytimeError::BadSignature);
    }
    let word = |i: usize| u32::from_le_bytes(bytes[8 + 4 * i..12 + 4 * i].try_into().unwrap());
    let (version, date, games) = (word(0), word(1), word(2));
    if version != VERSION {
        return Err(PlaytimeError::BadVersion(version));
    }
    if games == 0 {
        return Err(PlaytimeError::Empty);
    }

    let expected = HEADER_BYTES as u128 + 16 * u128::from(games);
    if expected != bytes.len() as u128 {
        return Err(PlaytimeError::BadLength {
            expected,
            found: bytes.len() as u128,
        });
    }

    let games = games as usize;
    let numbers = |from: usize, count: usize| {
        bytes[from..from + 4 * count]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(u32::from_le_bytes)
    };
    let ids: Vec<AppId> = numbers(HEADER_BYTES, games).map(AppId).collect();
    if ids.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(PlaytimeError::Unsorted);
    }
    let all: Vec<u32> = numbers(HEADER_BYTES + 4 * games, 3 * games).collect();
    let minutes: Vec<TypicalMinutes> = all
        .as_chunks::<3>()
        .0
        .iter()
        .map(|trio| TypicalMinutes {
            low: trio[0],
            median: trio[1],
            high: trio[2],
        })
        .collect();
    if minutes
        .iter()
        .any(|m| m.low == 0 || m.low > m.median || m.median > m.high)
    {
        return Err(PlaytimeError::BadHours);
    }

    Ok(Playtimes { date, ids, minutes })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(date: u32, ids: &[u32], minutes: &[[u32; 3]]) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        for word in [VERSION, date, ids.len() as u32] {
            bytes.extend(word.to_le_bytes());
        }
        for id in ids {
            bytes.extend(id.to_le_bytes());
        }
        for trio in minutes {
            for minute in trio {
                bytes.extend(minute.to_le_bytes());
            }
        }
        bytes
    }

    fn good() -> Vec<u8> {
        file(20261218, &[10, 30], &[[60, 120, 300], [5, 5, 5]])
    }

    #[test]
    fn the_file_is_read_as_it_is() {
        let playtimes = parse_playtimes(&good()).unwrap();

        assert_eq!(playtimes.date(), 20261218);
        assert_eq!(playtimes.len(), 2);
        assert_eq!(
            playtimes.get(AppId(10)),
            Some(TypicalMinutes {
                low: 60,
                median: 120,
                high: 300
            })
        );
        assert_eq!(playtimes.get(AppId(30)).unwrap().median, 5);
        assert_eq!(playtimes.get(AppId(20)), None);
        assert_eq!(playtimes.get(AppId(40)), None);
    }

    #[test]
    fn a_file_on_disk_is_read_and_a_missing_one_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PLAYTIME_FILE);
        assert_eq!(load_playtimes(&path).unwrap(), None);

        std::fs::write(&path, good()).unwrap();
        assert_eq!(load_playtimes(&path).unwrap().unwrap().len(), 2);
    }

    #[test]
    fn a_file_cut_short_or_too_long_is_refused() {
        let bytes = good();

        assert!(matches!(
            parse_playtimes(&bytes[..10]),
            Err(PlaytimeError::NoHeader)
        ));
        assert!(matches!(
            parse_playtimes(&bytes[..bytes.len() - 1]),
            Err(PlaytimeError::BadLength { .. })
        ));
        let mut longer = bytes;
        longer.push(0);
        assert!(matches!(
            parse_playtimes(&longer),
            Err(PlaytimeError::BadLength { .. })
        ));
    }

    #[test]
    fn a_wrong_signature_or_version_is_refused() {
        let mut bytes = good();
        bytes[0] = b'X';
        assert!(matches!(
            parse_playtimes(&bytes),
            Err(PlaytimeError::BadSignature)
        ));

        let mut bytes = good();
        bytes[8] = 2;
        assert!(matches!(
            parse_playtimes(&bytes),
            Err(PlaytimeError::BadVersion(2))
        ));
    }

    #[test]
    fn a_huge_count_is_refused_before_reserving_memory() {
        let mut bytes = SIGNATURE.to_vec();
        for word in [VERSION, 1, u32::MAX] {
            bytes.extend(word.to_le_bytes());
        }

        assert!(matches!(
            parse_playtimes(&bytes),
            Err(PlaytimeError::BadLength { .. })
        ));
    }

    #[test]
    fn no_games_is_refused() {
        assert!(matches!(
            parse_playtimes(&file(1, &[], &[])),
            Err(PlaytimeError::Empty)
        ));
    }

    #[test]
    fn a_doubled_or_unsorted_id_is_refused() {
        for ids in [[30, 10], [10, 10]] {
            let bytes = file(1, &ids, &[[1, 2, 3], [1, 2, 3]]);

            assert!(matches!(
                parse_playtimes(&bytes),
                Err(PlaytimeError::Unsorted)
            ));
        }
    }

    #[test]
    fn zero_or_unordered_minutes_are_refused() {
        for trio in [[0, 1, 2], [1, 0, 2], [3, 2, 1], [1, 3, 2], [2, 2, 1]] {
            let bytes = file(1, &[10], &[trio]);

            assert!(
                matches!(parse_playtimes(&bytes), Err(PlaytimeError::BadHours)),
                "{trio:?}"
            );
        }
        assert!(parse_playtimes(&file(1, &[10], &[[1, 1, 1]])).is_ok());
    }

    #[test]
    fn a_file_over_the_limit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PLAYTIME_FILE);
        std::fs::write(&path, vec![0u8; MAX_BYTES as usize + 1]).unwrap();

        assert!(matches!(
            load_playtimes(&path),
            Err(PlaytimeError::TooLarge)
        ));
        assert!(matches!(
            parse_playtimes(&vec![0u8; MAX_BYTES as usize + 1]),
            Err(PlaytimeError::TooLarge)
        ));
    }
}
