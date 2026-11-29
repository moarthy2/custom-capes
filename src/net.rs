use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::io::Read;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

pub const INDEX_MAX: usize = 4 * 1024 * 1024;
pub const CAPE_MAX: usize = 64 * 1024;

#[derive(Debug)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
    pub etag: Option<String>,
}

#[derive(Debug)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub enum NetError {
    InvalidUrl,
    Status(u16),
    TooLarge,
    Io(String),
    Transport(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl => f.write_str("invalid HTTPS URL"),
            Self::Status(status) => write!(f, "HTTP {status}"),
            Self::TooLarge => f.write_str("response too large"),
            Self::Io(error) => write!(f, "read error: {error}"),
            Self::Transport(error) => write!(f, "transport error: {error}"),
        }
    }
}

pub fn join(base: &str, path: &str) -> Option<String> {
    let base = base.trim();
    if !base.starts_with("https://") || base.chars().any(char::is_whitespace) {
        return None;
    }
    let path = path.trim_start_matches('/');
    if path.is_empty() || path.split('/').any(|part| part == "..") {
        return None;
    }
    Some(format!("{}/{path}", base.trim_end_matches('/')))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn fetch(url: &str, limit: usize, etag: Option<&str>) -> Result<Response, NetError> {
    if !url.starts_with("https://") || url.chars().any(char::is_whitespace) {
        return Err(NetError::InvalidUrl);
    }

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(10))
        .timeout(Duration::from_secs(10))
        .redirects(0)
        .build();
    let mut request = agent
        .get(url)
        .set("User-Agent", "custom-capes/0.1")
        .set("Accept", "application/json, image/png");
    if let Some(etag) = etag {
        request = request.set("If-None-Match", etag);
    }

    match request.call() {
        Ok(response) => read_response(response, limit),
        Err(ureq::Error::Status(304, _)) => Ok(Response {
            status: 304,
            body: Vec::new(),
            etag: None,
        }),
        Err(ureq::Error::Status(status, _)) => Err(NetError::Status(status)),
        Err(ureq::Error::Transport(error)) => Err(NetError::Transport(error.to_string())),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn fetch(_url: &str, _limit: usize, _etag: Option<&str>) -> Result<Response, NetError> {
    Err(NetError::Transport(
        "network is not available on wasm".into(),
    ))
}

#[cfg(not(target_arch = "wasm32"))]
fn read_response(response: ureq::Response, limit: usize) -> Result<Response, NetError> {
    let status = response.status();
    if status == 304 {
        return Ok(Response {
            status,
            body: Vec::new(),
            etag: response.header("ETag").map(str::to_owned),
        });
    }
    if status != 200 {
        return Err(NetError::Status(status));
    }
    if let Some(length) = response
        .header("Content-Length")
        .and_then(|value| value.parse::<usize>().ok())
        && length > limit
    {
        return Err(NetError::TooLarge);
    }
    let etag = response.header("ETag").map(str::to_owned);
    let mut body = Vec::new();
    response
        .into_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|error| NetError::Io(error.to_string()))?;
    if body.len() > limit {
        return Err(NetError::TooLarge);
    }
    Ok(Response { status, body, etag })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::{NetError, join, read_response};

    #[test]
    fn not_modified_is_a_successful_empty_response() {
        let response = ureq::Response::new(304, "Not Modified", "").unwrap();
        let response = read_response(response, 1024).unwrap();
        assert_eq!(response.status, 304);
        assert!(response.body.is_empty());
    }

    #[test]
    fn other_non_200_statuses_are_errors() {
        let response = ureq::Response::new(404, "Not Found", "missing").unwrap();
        assert!(matches!(
            read_response(response, 1024),
            Err(NetError::Status(404))
        ));
    }

    #[test]
    fn joins_https_urls_only() {
        assert_eq!(
            join("https://example.com/base/", "capes/abc.png").as_deref(),
            Some("https://example.com/base/capes/abc.png")
        );
        assert_eq!(
            join("https://example.com/base", "/index.json").as_deref(),
            Some("https://example.com/base/index.json")
        );
        assert!(join("http://example.com/", "index.json").is_none());
        assert!(join("https://example.com/", "../secret").is_none());
        assert!(join("https://example.com/", "").is_none());
    }
}
