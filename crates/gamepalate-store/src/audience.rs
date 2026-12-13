use std::{io::Read, path::Path};

use gamepalate_core::{audience::Audience, ids::AppId};

pub const AUDIENCE_FILE: &str = "audience.bin";

const SIGNATURE: &[u8; 8] = b"GPAUDIEN";
const VERSION: u32 = 1;
const HEADER_BYTES: usize = 8 + 4 * 4;
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
// Every voted game gets all the columns, so a small file with many of them would fill the memory
const MAX_COLUMNS: u32 = 256;

#[derive(Debug, thiserror::Error)]
pub enum AudienceError {
    #[error("could not read {path}: {source}")]
    Read {
        path: std::path::PathBuf,
        source: std::io::Error,
    },

    #[error("the file is bigger than {MAX_BYTES} bytes")]
    TooLarge,

    #[error("the file is shorter than its header")]
    NoHeader,

    #[error("the file does not start with the audience signature")]
    BadSignature,

    #[error("version {0} of the format is not known")]
    BadVersion(u32),

    #[error("the file has {found} bytes, and its header says {expected}")]
    BadLength { expected: u128, found: u128 },

    #[error("the file has no games or no columns")]
    Empty,

    #[error("the file has {0} columns, more than {MAX_COLUMNS}")]
    TooManyColumns(u32),

    #[error("the app ids are not in ascending order")]
    Unsorted,

    #[error("a number is not finite")]
    NotFinite,
}

/// A missing file is `Ok(None)`: the audience is optional.
pub fn load_audience(path: &Path) -> Result<Option<Audience>, AudienceError> {
    let read_error = |source| AudienceError::Read {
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
        return Err(AudienceError::TooLarge);
    }

    let mut bytes = Vec::with_capacity(length as usize);
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(read_error)?;
    parse_audience(&bytes).map(Some)
}

pub fn parse_audience(bytes: &[u8]) -> Result<Audience, AudienceError> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(AudienceError::TooLarge);
    }
    if bytes.len() < HEADER_BYTES {
        return Err(AudienceError::NoHeader);
    }
    if &bytes[..8] != SIGNATURE {
        return Err(AudienceError::BadSignature);
    }
    let word = |i: usize| u32::from_le_bytes(bytes[8 + 4 * i..12 + 4 * i].try_into().unwrap());
    let (version, date, games, columns) = (word(0), word(1), word(2), word(3));
    if version != VERSION {
        return Err(AudienceError::BadVersion(version));
    }
    if games == 0 || columns == 0 {
        return Err(AudienceError::Empty);
    }
    if columns > MAX_COLUMNS {
        return Err(AudienceError::TooManyColumns(columns));
    }

    let (games, columns) = (u128::from(games), u128::from(columns));
    let expected = HEADER_BYTES as u128 + 4 * games + 4 * games * columns;
    if expected != bytes.len() as u128 {
        return Err(AudienceError::BadLength {
            expected,
            found: bytes.len() as u128,
        });
    }

    let (games, columns) = (games as usize, columns as usize);
    let numbers = |from: usize, count: usize| {
        bytes[from..from + 4 * count]
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
    };
    let ids: Vec<AppId> = numbers(HEADER_BYTES, games)
        .map(|chunk| AppId(u32::from_le_bytes(chunk)))
        .collect();
    let values: Vec<f32> = numbers(HEADER_BYTES + 4 * games, games * columns)
        .map(f32::from_le_bytes)
        .collect();
    if values.iter().any(|value| !value.is_finite()) {
        return Err(AudienceError::NotFinite);
    }

    Audience::new(date, columns, ids, values).ok_or(AudienceError::Unsorted)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(date: u32, columns: u32, ids: &[u32], values: &[f32]) -> Vec<u8> {
        let mut bytes = SIGNATURE.to_vec();
        for word in [VERSION, date, ids.len() as u32, columns] {
            bytes.extend(word.to_le_bytes());
        }
        for id in ids {
            bytes.extend(id.to_le_bytes());
        }
        for value in values {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    fn good() -> Vec<u8> {
        file(20261212, 2, &[10, 30], &[1.0, 2.0, -3.0, 4.5])
    }

    #[test]
    fn the_file_is_read_as_it_is() {
        let audience = parse_audience(&good()).unwrap();

        assert_eq!(audience.date(), 20261212);
        assert_eq!(audience.columns(), 2);
        assert_eq!(audience.ids(), [AppId(10), AppId(30)]);
        assert_eq!(audience.get(AppId(30)), Some(&[-3.0, 4.5][..]));
    }

    #[test]
    fn a_file_on_disk_is_read_and_a_missing_one_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AUDIENCE_FILE);
        assert_eq!(load_audience(&path).unwrap(), None);

        std::fs::write(&path, good()).unwrap();
        assert_eq!(load_audience(&path).unwrap().unwrap().len(), 2);
    }

    #[test]
    fn a_file_cut_short_is_refused() {
        let bytes = good();

        assert!(matches!(
            parse_audience(&bytes[..10]),
            Err(AudienceError::NoHeader)
        ));
        assert!(matches!(
            parse_audience(&bytes[..bytes.len() - 1]),
            Err(AudienceError::BadLength { .. })
        ));
        let mut longer = bytes;
        longer.push(0);
        assert!(matches!(
            parse_audience(&longer),
            Err(AudienceError::BadLength { .. })
        ));
    }

    #[test]
    fn a_wrong_signature_or_version_is_refused() {
        let mut bytes = good();
        bytes[0] = b'X';
        assert!(matches!(
            parse_audience(&bytes),
            Err(AudienceError::BadSignature)
        ));

        let mut bytes = good();
        bytes[8] = 2;
        assert!(matches!(
            parse_audience(&bytes),
            Err(AudienceError::BadVersion(2))
        ));
    }

    #[test]
    fn a_number_that_is_not_finite_is_refused() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let bytes = file(1, 2, &[10, 30], &[1.0, bad, 0.0, 0.0]);

            assert!(matches!(
                parse_audience(&bytes),
                Err(AudienceError::NotFinite)
            ));
        }
    }

    #[test]
    fn a_doubled_or_unsorted_id_is_refused() {
        for ids in [[30, 10], [10, 10]] {
            let bytes = file(1, 1, &ids, &[0.0, 0.0]);

            assert!(matches!(
                parse_audience(&bytes),
                Err(AudienceError::Unsorted)
            ));
        }
    }

    #[test]
    fn more_games_than_the_file_holds_is_refused_before_reserving_memory() {
        let mut bytes = SIGNATURE.to_vec();
        for word in [VERSION, 1, u32::MAX, MAX_COLUMNS] {
            bytes.extend(word.to_le_bytes());
        }

        assert!(matches!(
            parse_audience(&bytes),
            Err(AudienceError::BadLength { .. })
        ));
    }

    #[test]
    fn no_games_or_no_columns_is_refused() {
        assert!(matches!(
            parse_audience(&file(1, 2, &[], &[])),
            Err(AudienceError::Empty)
        ));
        assert!(matches!(
            parse_audience(&file(1, 0, &[10], &[])),
            Err(AudienceError::Empty)
        ));
    }

    #[test]
    fn too_many_columns_are_refused() {
        let columns = |count: u32| file(1, count, &[10], &vec![0.5; count as usize]);

        assert!(parse_audience(&columns(MAX_COLUMNS)).is_ok());
        assert!(matches!(
            parse_audience(&columns(MAX_COLUMNS + 1)),
            Err(AudienceError::TooManyColumns(_))
        ));
    }

    #[test]
    fn a_file_over_the_limit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AUDIENCE_FILE);
        std::fs::write(&path, vec![0u8; MAX_BYTES as usize + 1]).unwrap();

        assert!(matches!(load_audience(&path), Err(AudienceError::TooLarge)));
    }
}
