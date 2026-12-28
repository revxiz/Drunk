//! HTTPS requests with timeouts, the system's certificate store and bounded, jittered retries.

use std::collections::hash_map::RandomState;
use std::fmt;
use std::hash::{BuildHasher, Hasher};
use std::io::Read;
use std::thread;
use std::time::Duration;

use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig};

pub const USER_AGENT: &str = "Drunk (Roblox launcher for Linux)";
const ATTEMPTS: u32 = 3;
const MAX_BACKOFF_S: f64 = 8.0;

#[derive(Debug)]
pub struct HttpError(pub String);

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for HttpError {}

pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: ureq::Body,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn headers_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn bytes(mut self, limit: u64) -> Result<Vec<u8>, HttpError> {
        let mut out = Vec::new();
        self.body.as_reader().take(limit).read_to_end(&mut out).map_err(|e| HttpError(format!("reading the answer failed ({e})")))?;
        Ok(out)
    }
}

/// `total` bounds a whole exchange; downloads pass None and rely on the stall timeout instead.
pub fn agent(total: Option<Duration>) -> Agent {
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
    Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .timeout_global(total)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .max_redirects(8)
        .build()
        .into()
}

fn host(url: &str) -> &str {
    url.split("://").nth(1).and_then(|rest| rest.split('/').next()).unwrap_or(url)
}

/// A random factor in [0, 1) for backoff jitter; RandomState is seeded from the OS per instance.
fn jitter() -> f64 {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u64(0);
    (hasher.finish() >> 11) as f64 / (1u64 << 53) as f64
}

fn transient(status: u16) -> bool {
    matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
}

/// GET `url`. Connection failures and transient statuses are retried up to three times with full
/// jitter capped at 8 s, or after the server's Retry-After. Other statuses are returned.
pub fn get(agent: &Agent, url: &str, headers: &[(&str, &str)]) -> Result<Response, HttpError> {
    for attempt in 1..=ATTEMPTS {
        let mut request = agent.get(url);
        for (k, v) in headers {
            request = request.header(*k, *v);
        }
        let delay = match request.call() {
            Ok(response) => {
                let status = response.status().as_u16();
                let retry_after = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
                if !transient(status) || attempt == ATTEMPTS {
                    return Ok(into_response(response));
                }
                retry_after.map(|s| s.min(60) as f64).unwrap_or_else(|| jitter() * MAX_BACKOFF_S.min(2f64.powi(attempt as i32)))
            }
            Err(e) => {
                if attempt == ATTEMPTS {
                    return Err(HttpError(format!("{} is unreachable ({e})", host(url))));
                }
                jitter() * MAX_BACKOFF_S.min(2f64.powi(attempt as i32))
            }
        };
        thread::sleep(Duration::from_secs_f64(delay));
    }
    unreachable!("the last attempt always returns")
}

pub fn into_response(response: ureq::http::Response<ureq::Body>) -> Response {
    let (parts, body) = response.into_parts();
    let headers = parts
        .headers
        .iter()
        .filter_map(|(k, v)| Some((k.as_str().to_owned(), v.to_str().ok()?.to_owned())))
        .collect();
    Response { status: parts.status.as_u16(), headers, body }
}

/// GET that must answer 2xx, read into memory up to `limit` bytes.
pub fn get_bytes(agent: &Agent, url: &str, headers: &[(&str, &str)], limit: u64) -> Result<Vec<u8>, HttpError> {
    let response = get(agent, url, headers)?;
    if !(200..300).contains(&response.status) {
        return Err(HttpError(format!("{} answered {}", host(url), response.status)));
    }
    response.bytes(limit)
}

/// Bytes [start, end) of a remote file.
pub fn get_range(agent: &Agent, url: &str, start: u64, end: u64) -> Result<Vec<u8>, HttpError> {
    let range = format!("bytes={start}-{}", end - 1);
    // byte offsets only mean something in the file as stored, not in a compressed transfer
    let response = get(agent, url, &[("Range", &range), ("Accept-Encoding", "identity")])?;
    if response.status != 206 {
        return Err(HttpError(format!("{} doesn't serve partial downloads ({})", host(url), response.status)));
    }
    let data = response.bytes(end - start)?;
    if data.len() as u64 != end - start {
        return Err(HttpError(format!("{} sent a short range", host(url))));
    }
    Ok(data)
}

/// Total size from a Content-Range ("bytes 0-0/1234") or Content-Length header.
pub fn size_from_headers(response: &Response) -> Option<u64> {
    if let Some(range) = response.header("content-range") {
        if let Some(total) = range.rsplit('/').next().and_then(|t| t.trim().parse().ok()) {
            return Some(total);
        }
    }
    response.header("content-length").and_then(|v| v.trim().parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_is_a_fraction() {
        for _ in 0..100 {
            let j = jitter();
            assert!((0.0..1.0).contains(&j));
        }
    }

    #[test]
    fn finds_the_host() {
        assert_eq!(host("https://api.pureapk.com/m/v3/cms?x=1"), "api.pureapk.com");
        assert_eq!(host("garbage"), "garbage");
    }
}
