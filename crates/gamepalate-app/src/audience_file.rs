use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use gamepalate_steam::transport::Fetch;
use gamepalate_store::audience::{
    AUDIENCE_FILE, AudienceError, MAX_BYTES, load_audience, parse_audience,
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
enum AudienceFileError {
    #[error(transparent)]
    Download(#[from] DownloadError),

    #[error("{url} did not answer in {}s", .limit.as_secs())]
    TimedOut { url: String, limit: Duration },

    #[error("the index of the audience table is not valid: {0}")]
    Index(&'static str),

    #[error("the table is {found} bytes, and the index says {expected}")]
    Length { expected: u64, found: usize },

    #[error("the table does not match the hash of the index")]
    Hash,

    #[error("the table is not valid: {0}")]
    Table(#[from] AudienceError),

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
    Table(Table),
}

struct Table {
    file: String,
    date: u32,
    bytes: u64,
    sha256: String,
}

/// `renew_audience` with the real GitHub, for the callers outside the facade.
pub async fn download_audience(data_dir: &Path) {
    renew_audience(data_dir, &reqwest::Client::new(), &data_url()).await;
}

/// Brings `audience.bin` up to date with the data release. A failure goes to
/// the log and leaves the table that is there; only an index with `"audience":
/// null` takes it away.
pub(crate) async fn renew_audience<F: Fetch>(data_dir: &Path, fetch: &F, data_url: &str) {
    match renewed(data_dir, fetch, data_url).await {
        Ok(Renewed::Current) => {}
        Ok(Renewed::Replaced { date }) => tracing::info!("audience table of {date} downloaded"),
        Ok(Renewed::Removed) => tracing::info!("audience table removed: the data release has none"),
        Err(error) => failed("could not renew the audience table")(&error),
    }
}

async fn renewed<F: Fetch>(
    data_dir: &Path,
    fetch: &F,
    data_url: &str,
) -> Result<Renewed, AudienceFileError> {
    let path = data_dir.join(AUDIENCE_FILE);
    let url = release_asset_url(data_url, INDEX_FILE);
    let bytes = limited(fetch, &url, INDEX_MAX_BYTES, INDEX_TIMEOUT).await?;
    let table = match parse_index(&bytes)? {
        Index::Off => return remove(&path),
        Index::Table(table) => table,
    };

    let current = load_audience(&path).ok().flatten();
    if current.is_some_and(|current| current.date() == table.date) {
        return Ok(Renewed::Current);
    }

    let url = release_asset_url(data_url, &table.file);
    let bytes = limited(fetch, &url, MAX_BYTES as usize, TABLE_TIMEOUT).await?;
    if bytes.len() as u64 != table.bytes {
        return Err(AudienceFileError::Length {
            expected: table.bytes,
            found: bytes.len(),
        });
    }
    if hex(&Sha256::digest(&bytes)) != table.sha256 {
        return Err(AudienceFileError::Hash);
    }
    let found = parse_audience(&bytes)?.date();
    if found != table.date {
        return Err(AudienceFileError::Date {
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
) -> Result<Vec<u8>, AudienceFileError> {
    timeout(limit, download_limited(fetch, url, max_bytes))
        .await
        .map_err(|_| AudienceFileError::TimedOut {
            url: url.to_string(),
            limit,
        })?
        .map_err(Into::into)
}

fn parse_index(bytes: &[u8]) -> Result<Index, AudienceFileError> {
    let shape = AudienceFileError::Index;
    let index: Value = serde_json::from_slice(bytes).map_err(|_| shape("it is not JSON"))?;
    let audience = index
        .as_object()
        .and_then(|index| index.get("audience"))
        .ok_or(shape("it has no audience field"))?;
    if audience.is_null() {
        return Ok(Index::Off);
    }

    let field = |name| audience.get(name).ok_or(shape("a field is missing"));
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
        .filter(|bytes| *bytes <= MAX_BYTES)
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

fn remove(path: &Path) -> Result<Renewed, AudienceFileError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(Renewed::Removed),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Renewed::Current),
        Err(source) => Err(AudienceFileError::Disk {
            path: path.to_path_buf(),
            source,
        }),
    }
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), AudienceFileError> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}.tmp", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let disk = |source| AudienceFileError::Disk {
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

    async fn renew(dir: &Path, fetch: &FakeGithub) -> Result<Renewed, AudienceFileError> {
        renewed(dir, fetch, DATA).await
    }

    /// The error cases: the table that was there stays as it was, with no
    /// temporary file next to it.
    async fn keeps_the_old_table(fetch: FakeGithub) -> AudienceFileError {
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

        assert!(matches!(error, AudienceFileError::Index(_)));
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

            assert!(matches!(error, AudienceFileError::Index(_)), "{body}");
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
            ("bytes", serde_json::json!(MAX_BYTES + 1)),
            ("sha256", serde_json::json!("abc")),
            ("sha256", serde_json::json!("z".repeat(64))),
            ("file", serde_json::json!(7)),
        ] {
            let mut audience = good.clone();
            audience[name] = value;
            let body = serde_json::json!({ "audience": audience }).to_string();
            let fetch = FakeGithub::new(vec![(INDEX_FILE, file(body.into_bytes()))]);

            let error = keeps_the_old_table(fetch).await;

            assert!(matches!(error, AudienceFileError::Index(_)), "{name}");
        }
    }

    #[tokio::test]
    async fn an_index_that_is_not_found_keeps_the_table() {
        let error = keeps_the_old_table(FakeGithub::new(vec![])).await;

        assert!(matches!(
            error,
            AudienceFileError::Download(DownloadError::Status { .. })
        ));
    }

    #[tokio::test]
    async fn a_table_that_is_not_found_keeps_the_table() {
        let new = table(20261213);
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index_for(NAME, 20261213, &new)))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            AudienceFileError::Download(DownloadError::Status { .. })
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

        assert!(matches!(error, AudienceFileError::Length { .. }));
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

        assert!(matches!(error, AudienceFileError::Hash));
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

        assert!(matches!(error, AudienceFileError::Table(_)));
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
            AudienceFileError::Date {
                expected: 20261213,
                found: 20261214
            }
        ));
    }

    #[tokio::test]
    async fn a_table_that_is_too_big_stops_the_download() {
        let big = vec![0u8; MAX_BYTES as usize + 1];
        let index = serde_json::json!({ "audience": {
            "file": NAME, "date": 20261213, "bytes": MAX_BYTES, "sha256": "a".repeat(64),
        } })
        .to_string()
        .into_bytes();
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(index)), (NAME, file(big))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            AudienceFileError::Download(DownloadError::TooLarge { .. })
        ));
    }

    #[tokio::test]
    async fn an_index_that_is_too_big_keeps_the_table() {
        let fetch = FakeGithub::new(vec![(INDEX_FILE, file(vec![b' '; INDEX_MAX_BYTES + 1]))]);

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(
            error,
            AudienceFileError::Download(DownloadError::TooLarge { .. })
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

            assert!(matches!(error, AudienceFileError::Index(_)), "{name}");
            assert_eq!(fetch.asked(), [format!("{DATA}/{INDEX_FILE}")], "{name}");
            assert_eq!(fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(), old);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_github_that_does_not_answer_gives_up_in_ten_seconds() {
        let fetch = FakeGithub::new(vec![(INDEX_FILE, Answer::Never)]);
        let start = tokio::time::Instant::now();

        let error = keeps_the_old_table(fetch).await;

        assert!(matches!(error, AudienceFileError::TimedOut { .. }));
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

        assert!(matches!(error, AudienceFileError::TimedOut { .. }));
        assert_eq!(start.elapsed(), TABLE_TIMEOUT);
    }

    #[tokio::test]
    async fn a_failed_write_keeps_the_table_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AUDIENCE_FILE);
        fs::create_dir(&path).unwrap();

        let error = write(&path, &table(20261213)).unwrap_err();

        assert!(matches!(error, AudienceFileError::Disk { .. }));
        assert_eq!(files(dir.path()), [AUDIENCE_FILE]);
    }

    #[tokio::test]
    async fn the_public_function_swallows_the_errors() {
        let old = table(20261101);
        let dir = data_dir_with(&old);

        renew_audience(dir.path(), &FakeGithub::new(vec![]), DATA).await;

        assert_eq!(fs::read(dir.path().join(AUDIENCE_FILE)).unwrap(), old);
    }
}
