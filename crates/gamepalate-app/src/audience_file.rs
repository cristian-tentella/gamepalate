use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use gamepalate_steam::transport::Fetch;
use gamepalate_store::{
    audience::{self, AUDIENCE_FILE, load_audience, parse_audience},
    playtime::{self, PLAYTIME_FILE, load_playtimes, parse_playtimes},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::time::timeout;

use crate::{
    download::{DownloadError, download_limited},
    install::hex,
    log::failed,
    new_version::{data_url, release_asset_url},
};

const INDEX_FILE: &str = "audience-v1.json";
const INDEX_MAX_BYTES: usize = 64 * 1024;
const INDEX_TIMEOUT: Duration = Duration::from_secs(10);
const TABLE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
enum TableFileError {
    #[error(transparent)]
    Download(#[from] DownloadError),

    #[error("{url} did not answer in {}s", .limit.as_secs())]
    TimedOut { url: String, limit: Duration },

    #[error("the index of the tables is not valid: {0}")]
    Index(&'static str),

    #[error("the table is {found} bytes, and the index says {expected}")]
    Length { expected: u64, found: usize },

    #[error("the table does not match the hash of the index")]
    Hash,

    #[error("the table is not valid: {0}")]
    Table(String),

    #[error("the table is dated {found}, and the index says {expected}")]
    Date { expected: u32, found: u32 },

    #[error("could not write {path}: {source}")]
    Disk { path: PathBuf, source: io::Error },
}

#[derive(Debug, PartialEq, Eq)]
enum Renewed {
    Current,
    Replaced { date: u32 },
    Removed,
}

enum Index {
    Off,
    Absent,
    Table(Table),
}

struct Table {
    file: String,
    date: u32,
    bytes: u64,
    sha256: String,
}

/// Which table a renewal is about: its field in the index, its file in the data folder, and how to
/// read what is there.
struct Kind {
    name: &'static str,
    file: &'static str,
    max_bytes: u64,
    failed: &'static str,
    current: fn(&Path) -> Option<u32>,
    check: fn(&[u8]) -> Result<u32, String>,
    // The first indexes have no playtime field, and that is not a problem.
    optional: bool,
}

const AUDIENCE: Kind = Kind {
    name: "audience",
    file: AUDIENCE_FILE,
    max_bytes: audience::MAX_BYTES,
    failed: "could not renew the audience table",
    current: |path| load_audience(path).ok().flatten().map(|table| table.date()),
    check: |bytes| {
        parse_audience(bytes)
            .map(|table| table.date())
            .map_err(|error| error.to_string())
    },
    optional: false,
};

const PLAYTIME: Kind = Kind {
    name: "playtime",
    file: PLAYTIME_FILE,
    max_bytes: playtime::MAX_BYTES,
    failed: "could not renew the playtime table",
    current: |path| {
        load_playtimes(path)
            .ok()
            .flatten()
            .map(|table| table.date())
    },
    check: |bytes| {
        parse_playtimes(bytes)
            .map(|table| table.date())
            .map_err(|error| error.to_string())
    },
    optional: true,
};

/// `renew_tables` with the real GitHub, for the callers outside the facade.
#[cfg_attr(feature = "studio", allow(unreachable_code, unused_variables))]
pub async fn download_data_tables(data_dir: &Path) {
    #[cfg(feature = "studio")]
    return;

    renew_tables(data_dir, &reqwest::Client::new(), &data_url()).await;
}

/// Brings `audience.bin` and `playtime.bin` up to date with the data release. The index is
/// downloaded once and each table goes its own way: a failure goes to the log and leaves the table
/// that is there, and never stops the other. Only an index with `null` for a table takes it away.
pub(crate) async fn renew_tables<F: Fetch>(data_dir: &Path, fetch: &F, data_url: &str) {
    let index = match fetch_index(fetch, data_url).await {
        Ok(index) => index,
        Err(error) => {
            failed(AUDIENCE.failed)(&error);
            failed(PLAYTIME.failed)(&error);
            return;
        }
    };
    for kind in [&AUDIENCE, &PLAYTIME] {
        match renewed(kind, data_dir, fetch, data_url, &index).await {
            Ok(Renewed::Current) => {}
            Ok(Renewed::Replaced { date }) => {
                tracing::info!("{} table of {date} downloaded", kind.name);
            }
            Ok(Renewed::Removed) => {
                tracing::info!("{} table removed: the data release has none", kind.name);
            }
            Err(error) => failed(kind.failed)(&error),
        }
    }
}

async fn fetch_index<F: Fetch>(fetch: &F, data_url: &str) -> Result<Vec<u8>, TableFileError> {
    let url = release_asset_url(data_url, INDEX_FILE);
    limited(fetch, &url, INDEX_MAX_BYTES, INDEX_TIMEOUT).await
}

async fn renewed<F: Fetch>(
    kind: &Kind,
    data_dir: &Path,
    fetch: &F,
    data_url: &str,
    index: &[u8],
) -> Result<Renewed, TableFileError> {
    let path = data_dir.join(kind.file);
    let table = match parse_index(kind, index)? {
        Index::Off => return remove(&path),
        Index::Absent => return Ok(Renewed::Current),
        Index::Table(table) => table,
    };

    if (kind.current)(&path) == Some(table.date) {
        return Ok(Renewed::Current);
    }

    let url = release_asset_url(data_url, &table.file);
    let bytes = limited(fetch, &url, kind.max_bytes as usize, TABLE_TIMEOUT).await?;
    if bytes.len() as u64 != table.bytes {
        return Err(TableFileError::Length {
            expected: table.bytes,
            found: bytes.len(),
        });
    }
    if hex(&Sha256::digest(&bytes)) != table.sha256 {
        return Err(TableFileError::Hash);
    }
    let found = (kind.check)(&bytes).map_err(TableFileError::Table)?;
    if found != table.date {
        return Err(TableFileError::Date {
            expected: table.date,
            found,
        });
    }

    write(&path, &bytes)?;
    Ok(Renewed::Replaced { date: table.date })
}

async fn limited<F: Fetch>(
    fetch: &F,
    url: &str,
    max_bytes: usize,
    limit: Duration,
) -> Result<Vec<u8>, TableFileError> {
    timeout(limit, download_limited(fetch, url, max_bytes))
        .await
        .map_err(|_| TableFileError::TimedOut {
            url: url.to_string(),
            limit,
        })?
        .map_err(Into::into)
}

fn parse_index(kind: &Kind, bytes: &[u8]) -> Result<Index, TableFileError> {
    let shape = TableFileError::Index;
    let index: Value = serde_json::from_slice(bytes).map_err(|_| shape("it is not JSON"))?;
    let entry = index.as_object().and_then(|index| index.get(kind.name));
    let entry = match entry {
        Some(entry) => entry,
        None if kind.optional && index.is_object() => return Ok(Index::Absent),
        None => return Err(shape("it has no field for the table")),
    };
    if entry.is_null() {
        return Ok(Index::Off);
    }

    let field = |name| entry.get(name).ok_or(shape("a field is missing"));
    let file = field("file")?
        .as_str()
        .filter(|file| is_plain_name(file))
        .ok_or(shape("the file name is not a plain name"))?;
    let date = field("date")?
        .as_u64()
        .and_then(|date| u32::try_from(date).ok())
        .ok_or(shape("the date is not a number"))?;
    let bytes = field("bytes")?
        .as_u64()
        .filter(|bytes| *bytes <= kind.max_bytes)
        .ok_or(shape("the size is not a number up to the limit"))?;
    let sha256 = field("sha256")?
        .as_str()
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or(shape("the hash is not 64 hex digits"))?
        .to_ascii_lowercase();

    Ok(Index::Table(Table {
        file: file.to_string(),
        date,
        bytes,
        sha256,
    }))
}

/// No separators, no `..`, no scheme: the name goes after the release address.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn remove(path: &Path) -> Result<Renewed, TableFileError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(Renewed::Removed),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Renewed::Current),
        Err(source) => Err(TableFileError::Disk {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), TableFileError> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let disk = |source| TableFileError::Disk {
        path: path.to_path_buf(),
        source,
    };

    let written = fs::File::create(&temporary)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| fs::rename(&temporary, path));
    written.map_err(|source| {
        let _ = fs::remove_file(&temporary);
        disk(source)
    })
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, future, sync::Mutex};

    use super::*;

    const DATA: &str = "https://example.test/data";
    const NAME: &str = "audience-20261213.bin";

    enum Answer {
        File(u16, Vec<u8>),
        Never,
    }

    struct FakeGithub {
        answers: HashMap<String, Answer>,
        asked: Mutex<Vec<String>>,
    }

    impl FakeGithub {
        fn new(answers: Vec<(&str, Answer)>) -> FakeGithub {
            FakeGithub {
                answers: answers
                    .into_iter()
                    .map(|(file, answer)| (format!("{DATA}/{file}"), answer))
                    .collect(),
                asked: Mutex::new(Vec::new()),
            }
        }

        fn asked(&self) -> Vec<String> {
            self.asked.lock().unwrap().clone()
        }
    }

    impl Fetch for FakeGithub {
        fn fetch(
            &self,
            request: reqwest::Request,
        ) -> impl Future<Output = reqwest::Result<reqwest::Response>> + Send {
            let url = request.url().to_string();
            let response = match self.answers.get(&url) {
                Some(Answer::File(status, body)) => Some(
                    http::Response::builder()
                        .status(*status)
                        .body(body.clone())
                        .unwrap(),
                ),
                Some(Answer::Never) => None,
                None => Some(
                    http::Response::builder()
                        .status(404)
                        .body(Vec::new())
                        .unwrap(),
                ),
            };
            self.asked.lock().unwrap().push(url);
            async move {
                match response {
                    Some(response) => Ok(response.into()),
                    None => future::pending().await,
                }
            }
        }
    }

    fn table(date: u32) -> Vec<u8> {
        let mut bytes = b"GPAUDIEN".to_vec();
        for word in [1, date, 2, 3] {
            bytes.extend_from_slice(&u32::to_le_bytes(word));
        }
        for id in [10u32, 20] {
            bytes.extend_from_slice(&id.to_le_bytes());
        }
        for value in [0.5f32, 1.0, 1.5, 2.0, 2.5, 3.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn index_for(file: &str, date: u32, table: &[u8]) -> Vec<u8> {
        serde_json::json!({ "audience": {
            "file": file,
            "date": date,
            "bytes": table.len(),
            "sha256": hex(&Sha256::digest(table)),
        } })
        .to_string()
        .into_bytes()
    }

    fn file(body: Vec<u8>) -> Answer {
        Answer::File(200, body)
    }

    fn github(date: u32) -> FakeGithub {
        let table = table(date);
        FakeGithub::new(vec![
            (INDEX_FILE, file(index_for(NAME, date, &table))),
            (NAME, file(table)),
        ])
    }

    fn data_dir_with(bytes: &[u8]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(AUDIENCE_FILE), bytes).unwrap();
        dir
    }

    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    async fn renew(dir: &Path, fetch: &FakeGithub) -> Result<Renewed, TableFileError> {
        renew_kind(&AUDIENCE, dir, fetch).await
    }

    async fn renew_kind(
        kind: &Kind,
        dir: &Path,
        fetch: &FakeGithub,
    ) -> Result<Renewed, TableFileError> {
        let index = fetch_index(fetch, DATA).await?;
        renewed(kind, dir, fetch, DATA, &index).await
    }

    /// The error cases: the table that was there stays as it was, with no
    /// temporary file next to it.
    async fn keeps_the_old_table(fetch: FakeGithub) -> TableFileError {
        let old = table(20261101);
        let dir = data_dir_with(&old);

        let error = renew(dir.path(), &fetch).await.unwrap_err();

        assert_eq!(fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(), old);
        assert_eq!(files(dir.path()), [AUDIENCE_FILE]);
        error
    }

    #[tokio::test]
    async fn a_new_table_replaces_the_old_one() {
        let dir = data_dir_with(&table(20261101));
        let fetch = github(20261213);

        assert_eq!(
            renew(dir.path(), &fetch).await.unwrap(),
            Renewed::Replaced { date: 20261213 }
        );

        assert_eq!(
            fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(),
            table(20261213)
        );
        assert_eq!(files(dir.path()), [AUDIENCE_FILE]);
    }

    #[tokio::test]
    async fn the_first_table_is_written_without_an_old_one() {
        let dir = tempfile::tempdir().unwrap();

        renew(dir.path(), &github(20261213)).await.unwrap();

        assert_eq!(
            fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(),
            table(20261213)
        );
    }

    #[tokio::test]
    async fn the_same_date_downloads_only_the_index() {
        let dir = data_dir_with(&table(20261213));
        let fetch = github(20261213);

        assert_eq!(renew(dir.path(), &fetch).await.unwrap(), Renewed::Current);

        assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")]);
    }

    #[tokio::test]
    async fn an_older_date_goes_back_to_that_table() {
        let dir = data_dir_with(&table(20261220));

        renew(dir.path(), &github(20261213)).await.unwrap();

        assert_eq!(
            fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(),
            table(20261213)
        );
    }

    #[tokio::test]
    async fn a_broken_table_with_the_same_date_is_replaced() {
        let dir = data_dir_with(&table(20261213)[..30]);

        renew(dir.path(), &github(20261213)).await.unwrap();

        assert_eq!(
            fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(),
            table(20261213)
        );
    }

    #[tokio::test]
    async fn null_removes_the_table() {
        let dir = data_dir_with(&table(20261101));
        let fetch = FakeGithub::new(vec![(
            INDEX_FILE,
            file(br#"{ "audience": null }"#.to_vec()),
        )]);

        assert_eq!(renew(dir.path(), &fetch).await.unwrap(), Renewed::Removed);

        assert!(files(dir.path()).is_empty());
    }

    #[tokio::test]
    async fn null_without_a_table_is_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(br#"{"audience":null}"#.to_vec()))]);

        assert_eq!(renew(dir.path(), &fetch).await.unwrap(), Renewed::Current);
    }

    #[tokio::test]
    async fn a_broken_index_keeps_the_table() {
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(b"{ \"audience\": ".to_vec()))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, TableFileError::Index(_)));
    }

    #[tokio::test]
    async fn a_missing_field_does_not_remove_the_table() {
        for body in [
            r#"{}"#,
            r#"{ "tables": null }"#,
            r#"[]"#,
            r#"{ "audience": {} }"#,
            r#"{ "audience": "none" }"#,
            r#"{ "audience": false }"#,
        ] {
            let fetch = FakeGithub::new(vec![(INDEX_FILE, file(body.as_bytes().to_vec()))]);

            let error = keeps_the_old_table(fetch).await;

            assert!(matches!(error, TableFileError::Index(_)), "{body}");
        }
    }

    #[tokio::test]
    async fn an_index_with_a_wrong_field_keeps_the_table() {
        let good = serde_json::json!({
            "file": NAME, "date": 20261213, "bytes": 100, "sha256": "a".repeat(64),
        });
        for (name, value) in [
            ("date", serde_json::json!("20261213")),
            ("date", serde_json::json!(-1)),
            ("bytes", serde_json::json!(audience::MAX_BYTES + 1)),
            ("sha256", serde_json::json!("abc")),
            ("sha256", serde_json::json!("z".repeat(64))),
            ("file", serde_json::json!(7)),
        ] {
            let mut audience = good.clone();
            audience[name] = value;
            let body = serde_json::json!({ "audience": audience }).to_string();
            let fetch = FakeGithub::new(vec![(INDEX_FILE, file(body.into_bytes()))]);

            let error = keeps_the_old_table(fetch).await;

            assert!(matches!(error, TableFileError::Index(_)), "{name}");
        }
    }

    #[tokio::test]
    async fn an_index_that_is_not_found_keeps_the_table() {
        let error = keeps_the_old_table(FakeGithub::new(vec![])).await;

        assert!(matches!(
            error,
            TableFileError::Download(DownloadError::Status { .. })
        ));
    }

    #[tokio::test]
    async fn a_table_that_is_not_found_keeps_the_table() {
        let new = table(20261213);
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index_for(NAME, 20261213, &new)))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            TableFileError::Download(DownloadError::Status { .. })
        ));
    }

    #[tokio::test]
    async fn a_short_table_keeps_the_table() {
        let new = table(20261213);
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index_for(NAME, 20261213, &new))),
            (NAME, file(new[..new.len() - 4].to_vec())),
        ]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, TableFileError::Length { .. }));
    }

    #[tokio::test]
    async fn a_wrong_hash_keeps_the_table() {
        let new = table(20261213);
        let mut changed = new.clone();
        *changed.last_mut().unwrap() ^= 1;
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index_for(NAME, 20261213, &new))),
            (NAME, file(changed)),
        ]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, TableFileError::Hash));
    }

    #[tokio::test]
    async fn a_table_that_does_not_parse_keeps_the_table() {
        let mut broken = table(20261213);
        broken[8] = 9;
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index_for(NAME, 20261213, &broken))),
            (NAME, file(broken)),
        ]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, TableFileError::Table(_)));
    }

    #[tokio::test]
    async fn a_date_different_from_the_index_keeps_the_table() {
        let new = table(20261214);
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index_for(NAME, 20261213, &new))),
            (NAME, file(new)),
        ]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            TableFileError::Date {
                expected: 20261213,
                found: 20261214
            }
        ));
    }

    #[tokio::test]
    async fn a_table_that_is_too_big_stops_the_download() {
        let big = vec![0u8; audience::MAX_BYTES as usize + 1];
        let index = serde_json::json!({ "audience": {
            "file": NAME, "date": 20261213, "bytes": audience::MAX_BYTES, "sha256": "a".repeat(64),
        } })
        .to_string()
        .into_bytes();
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index)), (NAME, file(big))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            TableFileError::Download(DownloadError::TooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn an_index_that_is_too_big_keeps_the_table() {
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(vec![b' '; INDEX_MAX_BYTES + 1]))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            TableFileError::Download(DownloadError::TooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn a_dangerous_file_name_is_never_asked_for() {
        for name in [
            "../audience.bin",
            "..\\audience.bin",
            "a/b.bin",
            "a\\b.bin",
            "https://evil.test/a.bin",
            "//evil.test/a.bin",
            "..",
            ".hidden",
            "a..bin",
            "",
            "C:audience.bin",
        ] {
            let new = table(20261213);
            let fetch = FakeGithub::new(vec![
                (INDEX_FILE, file(index_for(name, 20261213, &new))),
                (NAME, file(new)),
            ]);
            let old = table(20261101);
            let dir = data_dir_with(&old);

            let error = renew(dir.path(), &fetch).await.unwrap_err();

            assert!(matches!(error, TableFileError::Index(_)), "{name}");
            assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")], "{name}");
            assert_eq!(fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(), old);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_github_that_does_not_answer_gives_up_in_ten_seconds() {
        let fetch = FakeGithub::new(vec![(INDEX_FILE, Answer::Never)]);
        let start = tokio::time::Instant::now();

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, TableFileError::TimedOut { .. }));
        assert_eq!(start.elapsed(), INDEX_TIMEOUT);
    }

    #[tokio::test(start_paused = true)]
    async fn a_table_that_does_not_arrive_gives_up_in_a_minute() {
        let new = table(20261213);
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index_for(NAME, 20261213, &new))),
            (NAME, Answer::Never),
        ]);
        let start = tokio::time::Instant::now();

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, TableFileError::TimedOut { .. }));
        assert_eq!(start.elapsed(), TABLE_TIMEOUT);
    }

    #[tokio::test]
    async fn a_failed_write_keeps_the_table_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AUDIENCE_FILE);
        fs::create_dir(&path).unwrap();

        let error = write(&path, &table(20261213)).unwrap_err();

        assert!(matches!(error, TableFileError::Disk { .. }));
        assert_eq!(files(dir.path()), [AUDIENCE_FILE]);
    }

    #[tokio::test]
    async fn the_public_function_swallows_the_errors() {
        let old = table(20261101);
        let dir = data_dir_with(&old);

        renew_tables(dir.path(), &FakeGithub::new(vec![]), DATA).await;

        assert_eq!(fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(), old);
    }

    const PLAYTIME_NAME: &str = "playtime-20261218.bin";

    fn playtime_table(date: u32) -> Vec<u8> {
        let mut bytes = b"GPPLAYTM".to_vec();
        for word in [1u32, date, 2, 10, 20, 60, 120, 300, 5, 5, 5] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    fn playtime_entry(file: &str, date: u32, table: &[u8]) -> Value {
        serde_json::json!({
            "file": file,
            "date": date,
            "bytes": table.len(),
            "sha256": hex(&Sha256::digest(table)),
        })
    }

    fn both_index(audience: Value, playtime: Value) -> Vec<u8> {
        serde_json::json!({ "audience": audience, "playtime": playtime })
            .to_string()
            .into_bytes()
    }

    fn both_github(date: u32) -> FakeGithub {
        let (audience, playtime) = (table(date), playtime_table(date));
        FakeGithub::new(vec![
            (
                INDEX_FILE,
                file(both_index(
                    playtime_entry(NAME, date, &audience),
                    playtime_entry(PLAYTIME_NAME, date, &playtime),
                )),
            ),
            (NAME, file(audience)),
            (PLAYTIME_NAME, file(playtime)),
        ])
    }

    fn read(dir: &Path, name: &str) -> Option<Vec<u8>> {
        fs::read(dir.join(name)).ok()
    }

    #[tokio::test]
    async fn both_tables_are_downloaded_with_one_index() {
        let dir = tempfile::tempdir().unwrap();
        let fetch = both_github(20261218);

        renew_tables(dir.path(), &fetch, DATA).await;

        assert_eq!(read(dir.path(), AUDIENCE_FILE), Some(table(20261218)));
        assert_eq!(
            read(dir.path(), PLAYTIME_FILE),
            Some(playtime_table(20261218))
        );
        let index = format!("{DATA}/{INDEX_FILE}");
        assert_eq!(fetch.asked().iter().filter(|url| **url == index).count(), 1);
    }

    #[tokio::test]
    async fn a_new_playtime_table_replaces_the_old_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(PLAYTIME_FILE), playtime_table(20261101)).unwrap();

        let renewed = renew_kind(&PLAYTIME, dir.path(), &both_github(20261218))
            .await
            .unwrap();

        assert_eq!(renewed, Renewed::Replaced { date: 20261218 });
        assert_eq!(
            read(dir.path(), PLAYTIME_FILE),
            Some(playtime_table(20261218))
        );
        assert_eq!(files(dir.path()), [PLAYTIME_FILE]);
    }

    #[tokio::test]
    async fn the_same_playtime_date_downloads_nothing_more() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(PLAYTIME_FILE), playtime_table(20261218)).unwrap();
        let fetch = both_github(20261218);

        let renewed = renew_kind(&PLAYTIME, dir.path(), &fetch).await.unwrap();

        assert_eq!(renewed, Renewed::Current);
        assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")]);
    }

    #[tokio::test]
    async fn a_playtime_null_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(PLAYTIME_FILE), playtime_table(20261101)).unwrap();
        let audience = table(20261213);
        let index = both_index(
            playtime_entry(NAME, 20261213, &audience),
            serde_json::Value::Null,
        );
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index)), (NAME, file(audience))]);

        renew_tables(dir.path(), &fetch, DATA).await;

        assert_eq!(read(dir.path(), PLAYTIME_FILE), None);
        assert_eq!(read(dir.path(), AUDIENCE_FILE), Some(table(20261213)));
    }

    #[tokio::test]
    async fn an_index_without_playtime_is_nothing_and_asks_for_nothing() {
        let old = playtime_table(20261101);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(PLAYTIME_FILE), &old).unwrap();
        let fetch = github(20261213);

        let renewed = renew_kind(&PLAYTIME, dir.path(), &fetch).await.unwrap();

        assert_eq!(renewed, Renewed::Current);
        assert_eq!(read(dir.path(), PLAYTIME_FILE), Some(old));
        assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")]);
    }

    #[tokio::test]
    async fn a_broken_playtime_entry_keeps_the_file_and_the_audience_goes_on() {
        let old = playtime_table(20261101);
        let audience = table(20261213);
        for entry in [
            serde_json::json!("none"),
            serde_json::json!({}),
            serde_json::json!(false),
            serde_json::json!({ "file": PLAYTIME_NAME, "date": "x", "bytes": 1, "sha256": "a" }),
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(PLAYTIME_FILE), &old).unwrap();
            let index = both_index(playtime_entry(NAME, 20261213, &audience), entry);
            let fetch = FakeGithub::new(vec![
                (INDEX_FILE, file(index)),
                (NAME, file(audience.clone())),
            ]);

            let error = renew_kind(&PLAYTIME, dir.path(), &fetch).await.unwrap_err();
            renew_tables(dir.path(), &fetch, DATA).await;

            assert!(matches!(error, TableFileError::Index(_)));
            assert_eq!(read(dir.path(), PLAYTIME_FILE), Some(old.clone()));
            assert_eq!(read(dir.path(), AUDIENCE_FILE), Some(audience.clone()));
        }
    }

    #[tokio::test]
    async fn a_playtime_file_that_fails_the_checks_keeps_the_file_and_the_audience_goes_on() {
        let old = playtime_table(20261101);
        let audience = table(20261213);
        let good = playtime_table(20261213);
        let mut not_valid = good.clone();
        not_valid[8] = 9;
        let cases: Vec<(Vec<u8>, Vec<u8>)> = vec![
            (good.clone(), good[..good.len() - 4].to_vec()),
            (good.clone(), {
                let mut changed = good.clone();
                *changed.last_mut().unwrap() ^= 1;
                changed
            }),
            (not_valid.clone(), not_valid),
            (playtime_table(20261214), playtime_table(20261214)),
        ];
        for (indexed, served) in cases {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(PLAYTIME_FILE), &old).unwrap();
            let index = both_index(
                playtime_entry(NAME, 20261213, &audience),
                playtime_entry(PLAYTIME_NAME, 20261213, &indexed),
            );
            let fetch = FakeGithub::new(vec![
                (INDEX_FILE, file(index)),
                (NAME, file(audience.clone())),
                (PLAYTIME_NAME, file(served)),
            ]);

            let error = renew_kind(&PLAYTIME, dir.path(), &fetch).await.unwrap_err();
            renew_tables(dir.path(), &fetch, DATA).await;

            assert!(matches!(
                error,
                TableFileError::Length { .. }
                    | TableFileError::Hash
                    | TableFileError::Table(_)
                    | TableFileError::Date { .. }
            ));
            assert_eq!(read(dir.path(), PLAYTIME_FILE), Some(old.clone()));
            assert_eq!(read(dir.path(), AUDIENCE_FILE), Some(audience.clone()));
            assert_eq!(files(dir.path()), [AUDIENCE_FILE, PLAYTIME_FILE]);
        }
    }

    #[tokio::test]
    async fn a_playtime_that_is_not_found_does_not_stop_the_audience() {
        let audience = table(20261213);
        let playtime = playtime_table(20261213);
        let index = both_index(
            playtime_entry(NAME, 20261213, &audience),
            playtime_entry(PLAYTIME_NAME, 20261213, &playtime),
        );
        let dir = tempfile::tempdir().unwrap();
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index)),
            (NAME, file(audience.clone())),
        ]);

        renew_tables(dir.path(), &fetch, DATA).await;

        assert_eq!(read(dir.path(), AUDIENCE_FILE), Some(audience));
        assert_eq!(read(dir.path(), PLAYTIME_FILE), None);
    }

    #[tokio::test]
    async fn a_broken_or_missing_audience_does_not_stop_the_playtime() {
        let playtime = playtime_table(20261218);
        let entry = playtime_entry(PLAYTIME_NAME, 20261218, &playtime);
        for audience in [
            serde_json::json!("none"),
            serde_json::json!({ "file": "../x", "date": 1, "bytes": 1, "sha256": "a" }),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let index = both_index(audience, entry.clone());
            let fetch = FakeGithub::new(vec![
                (INDEX_FILE, file(index)),
                (PLAYTIME_NAME, file(playtime.clone())),
            ]);

            renew_tables(dir.path(), &fetch, DATA).await;

            assert_eq!(read(dir.path(), PLAYTIME_FILE), Some(playtime.clone()));
        }

        let dir = tempfile::tempdir().unwrap();
        let index = serde_json::json!({ "playtime": entry })
            .to_string()
            .into_bytes();
        let fetch = FakeGithub::new(vec![
            (INDEX_FILE, file(index)),
            (PLAYTIME_NAME, file(playtime.clone())),
        ]);
        let error = renew_kind(&AUDIENCE, dir.path(), &fetch).await.unwrap_err();
        renew_tables(dir.path(), &fetch, DATA).await;

        assert!(matches!(error, TableFileError::Index(_)));
        assert_eq!(read(dir.path(), PLAYTIME_FILE), Some(playtime));
    }

    #[tokio::test]
    async fn a_playtime_file_name_with_a_path_is_never_asked_for() {
        let table = playtime_table(20261213);
        let dir = tempfile::tempdir().unwrap();
        let index = both_index(
            serde_json::Value::Null,
            playtime_entry("../playtime.bin", 20261213, &table),
        );
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index))]);

        let error = renew_kind(&PLAYTIME, dir.path(), &fetch).await.unwrap_err();

        assert!(matches!(error, TableFileError::Index(_)));
        assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")]);
    }

    #[tokio::test]
    async fn a_playtime_file_over_the_limit_stops_the_download() {
        let index = both_index(
            serde_json::Value::Null,
            serde_json::json!({
                "file": PLAYTIME_NAME, "date": 1, "bytes": playtime::MAX_BYTES + 1,
                "sha256": "a".repeat(64),
            }),
        );
        let dir = tempfile::tempdir().unwrap();
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index))]);

        let error = renew_kind(&PLAYTIME, dir.path(), &fetch).await.unwrap_err();

        assert!(matches!(error, TableFileError::Index(_)));
        assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")]);
    }
}

#[cfg(all(test, feature = "studio"))]
mod studio_tests {
    use super::*;

    #[tokio::test]
    async fn the_tables_are_not_downloaded() {
        let dir = tempfile::tempdir().unwrap();

        download_data_tables(dir.path()).await;

        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
