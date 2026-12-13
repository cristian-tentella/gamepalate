use gamepalate_steam::transport::Fetch;
use reqwest::{Method, Request, Url};

#[derive(Debug, thiserror::Error)]
pub(crate) enum DownloadError {
    #[error("{url} is not a valid address")]
    Url { url: String },

    #[error("could not reach {url}")]
    Network {
        url: String,
        #[source]
        source: reqwest::Error,
    },

    #[error("{url} answered HTTP {status}")]
    Status {
        url: String,
        status: reqwest::StatusCode,
    },

    #[error("{url} is bigger than {limit} bytes")]
    TooLarge {
        url: String,
        limit: usize,
        bytes: usize,
    },
}

/// Downloads by chunks and stops as soon as the body passes `limit`.
pub(crate) async fn download_limited<F: Fetch>(
    fetch: &F,
    url: &str,
    limit: usize,
) -> Result<Vec<u8>, DownloadError> {
    let parsed = Url::parse(url).map_err(|_| DownloadError::Url {
        url: url.to_string(),
    })?;
    let network = |source| DownloadError::Network {
        url: url.to_string(),
        source,
    };

    let mut response = fetch
        .fetch(Request::new(Method::GET, parsed))
        .await
        .map_err(network)?;
    let status = response.status();
    if !status.is_success() {
        return Err(DownloadError::Status {
            url: url.to_string(),
            status,
        });
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > limit {
            return Err(DownloadError::TooLarge {
                url: url.to_string(),
                limit,
                bytes: bytes.len(),
            });
        }
    }
    Ok(bytes)
}
