//! Finding new Roblox versions on APK mirrors and downloading the ones that run here.
//!
//! A mirror package is only taken when it carries x86_64 code and names Roblox Corporation as its
//! signer. Both are read from the end of the remote file before anything is downloaded; installing
//! verifies the whole download again.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::apk::signing;
use crate::http::{self, HttpError};
use crate::zipread;

const APKPURE_VERSIONS: &str = "https://api.pureapk.com/m/v3/cms/app_version?hl=en-US&package_name=com.roblox.client";
/// APKPure answers with the packages its own Android app would offer a device with these ABIs.
const APKPURE_HEADERS: &[(&str, &str)] = &[("x-cv", "3172501"), ("x-sv", "29"), ("x-abis", "x86_64,arm64-v8a,armeabi-v7a,x86"), ("x-gp", "1")];
const APKPURE_DOWNLOAD: &[u8] = b"https://download.pureapk.com/b/";
const UPTODOWN_PAGE: &str = "https://roblox.en.uptodown.com/android/download";
const APKMIRROR_RELEASE: &str = "https://www.apkmirror.com/apk/roblox-corporation/roblox/roblox-{}-release/";
const TAIL_BYTES: u64 = 4 << 20;
const DOWNLOAD_ATTEMPTS: u32 = 5;

#[derive(Debug)]
pub struct UpdateError(pub String);

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UpdateError {}

impl From<HttpError> for UpdateError {
    fn from(e: HttpError) -> Self {
        UpdateError(e.0)
    }
}

type Result<T> = std::result::Result<T, UpdateError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    Apk,
    Xapk,
}

impl Kind {
    pub fn extension(&self) -> &'static str {
        match self {
            Kind::Apk => "apk",
            Kind::Xapk => "xapk",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Package {
    pub version: String,
    pub kind: Kind,
    pub url: String,
    pub size: u64,
    pub source: &'static str,
}

/// Comparable form of "2.746.1266".
pub fn version_key(version: &str) -> Vec<u64> {
    version.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect()
}

pub fn apkmirror_release_page(version: &str) -> String {
    APKMIRROR_RELEASE.replace("{}", &version.replace('.', "-"))
}

fn query_value<'a>(query: &'a str, key: &str) -> Option<&'a str> {
    query.split('&').find_map(|pair| pair.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

fn percent_decode(value: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16);
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => match (bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn base64_url_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// The download links in APKPure's version list. Each carries its version, code, size and kind in
/// a base64 "c" parameter.
pub fn parse_apkpure(data: &[u8]) -> Vec<Package> {
    let mut packages = Vec::new();
    let mut at = 0;
    while let Some(found) = data[at..].windows(APKPURE_DOWNLOAD.len()).position(|w| w == APKPURE_DOWNLOAD) {
        let start = at + found;
        let end = data[start..].iter().position(|&b| !(0x21..=0x7e).contains(&b)).map_or(data.len(), |n| start + n);
        at = end;
        let url = String::from_utf8_lossy(&data[start..end]).into_owned();
        let rest = &url[APKPURE_DOWNLOAD.len()..];
        let Some((path, query)) = rest.split_once('?') else { continue };
        let Some((kind, id)) = path.split_once('/') else { continue };
        let kind = match kind {
            "APK" => Kind::Apk,
            "XAPK" => Kind::Xapk,
            _ => continue,
        };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            continue;
        }
        let Some(c) = query_value(query, "c") else { continue };
        let encoded = percent_decode(c);
        let Some(meta) = encoded.rsplit('|').next().and_then(base64_url_decode) else { continue };
        let meta = String::from_utf8_lossy(&meta).into_owned();
        let Some(version) = query_value(&meta, "vn").map(percent_decode) else { continue };
        packages.push(Package {
            version,
            kind,
            url,
            size: query_value(&meta, "s").and_then(|s| s.parse().ok()).unwrap_or(0),
            source: "APKPure",
        });
    }
    packages.sort_by(|a, b| version_key(&b.version).cmp(&version_key(&a.version)));
    packages
}

pub fn apkpure_packages() -> Result<Vec<Package>> {
    let agent = http::agent(Some(Duration::from_secs(60)));
    let data = http::get_bytes(&agent, APKPURE_VERSIONS, APKPURE_HEADERS, 16 << 20)?;
    Ok(parse_apkpure(&data))
}

pub fn parse_uptodown(page: &str) -> Option<String> {
    let marker = "\"softwareVersion\":\"";
    let start = page.find(marker)? + marker.len();
    let version: String = page[start..].chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    (!version.is_empty()).then_some(version)
}

pub fn uptodown_version() -> Result<Option<String>> {
    let agent = http::agent(Some(Duration::from_secs(60)));
    let page = http::get_bytes(&agent, UPTODOWN_PAGE, &[], 8 << 20)?;
    Ok(parse_uptodown(&String::from_utf8_lossy(&page)))
}

fn remote_size(agent: &ureq::Agent, package: &Package) -> Result<u64> {
    if package.size > 0 {
        return Ok(package.size);
    }
    let response = http::get(agent, &package.url, &[("Range", "bytes=0-0"), ("Accept-Encoding", "identity")])?;
    http::size_from_headers(&response).ok_or_else(|| UpdateError("the mirror doesn't say how big the file is".into()))
}

/// Fail unless the remote package has x86_64 code and names `cert_sha256` as its signer.
pub fn check_remote(package: &Package, cert_sha256: &str) -> Result<()> {
    let agent = http::agent(Some(Duration::from_secs(120)));
    let size = remote_size(&agent, package)?;
    let tail_start = size.saturating_sub(TAIL_BYTES);
    let tail = http::get_range(&agent, &package.url, tail_start, size)?;
    let dir = zipread::read_directory(&tail, tail_start).map_err(|e| UpdateError(e.0))?;
    let signer = match package.kind {
        Kind::Apk => {
            if !dir.entries.iter().any(|e| e.name.starts_with("lib/x86_64/")) {
                return Err(UpdateError("no x86_64 code".into()));
            }
            signing::claimed_signer(&tail, tail_start, dir.cd_offset).map_err(|e| UpdateError(e.0))?
        }
        Kind::Xapk => {
            let split = dir.entries.iter().find(|e| e.name.ends_with(".apk") && e.name.contains("x86_64"));
            let Some(split) = split else { return Err(UpdateError("no x86_64 part".into())) };
            if split.method != 0 {
                return Ok(()); // a compressed inner APK can only be checked after downloading it
            }
            let header = http::get_range(&agent, &package.url, split.header_offset, split.header_offset + 30)?;
            let mut name_extra = [0u8; 4];
            name_extra.copy_from_slice(&header[26..30]);
            let data_start = split.header_offset + 30 + u64::from(u16::from_le_bytes([name_extra[0], name_extra[1]])) + u64::from(u16::from_le_bytes([name_extra[2], name_extra[3]]));
            let inner_start = split.size.saturating_sub(TAIL_BYTES);
            let inner_tail = http::get_range(&agent, &package.url, data_start + inner_start, data_start + split.size)?;
            let inner = zipread::read_directory(&inner_tail, inner_start).map_err(|e| UpdateError(e.0))?;
            signing::claimed_signer(&inner_tail, inner_start, inner.cd_offset).map_err(|e| UpdateError(e.0))?
        }
    };
    if signer != cert_sha256 {
        return Err(UpdateError("not signed by Roblox Corporation".into()));
    }
    Ok(())
}

pub struct UpdateCheck {
    /// The newest version any mirror lists.
    pub newest: String,
    pub package: Option<Package>,
    /// Why newer packages weren't taken.
    pub reasons: Vec<String>,
}

pub fn find_update(installed_version: &str, cert_sha256: &str) -> Result<UpdateCheck> {
    let mut reasons = Vec::new();
    let packages = apkpure_packages().unwrap_or_else(|e| {
        reasons.push(format!("APKPure: {e}"));
        Vec::new()
    });
    let newest = match packages.first() {
        Some(p) => p.version.clone(),
        None => match uptodown_version() {
            Ok(Some(v)) => v,
            Ok(None) => return Err(UpdateError(reasons.into_iter().chain(["Uptodown listed no version".into()]).collect::<Vec<_>>().join("; "))),
            Err(e) => return Err(UpdateError(reasons.into_iter().chain([format!("Uptodown: {e}")]).collect::<Vec<_>>().join("; "))),
        },
    };
    for package in packages {
        if version_key(&package.version) <= version_key(installed_version) {
            break;
        }
        match check_remote(&package, cert_sha256) {
            Ok(()) => return Ok(UpdateCheck { newest, package: Some(package), reasons: Vec::new() }),
            Err(e) => reasons.push(format!("{} {} {}: {e}", package.source, package.version, package.kind.extension())),
        }
    }
    Ok(UpdateCheck { newest, package: None, reasons })
}

/// Progress of a download, readable from another thread.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
}

impl Progress {
    pub fn fraction(&self) -> Option<f64> {
        let total = self.total.load(Ordering::Relaxed);
        (total > 0).then(|| self.done.load(Ordering::Relaxed) as f64 / total as f64)
    }
}

/// Download `package` to `destination`, resuming where an interrupted attempt stopped.
pub fn download(package: &Package, destination: &Path, progress: &Progress) -> Result<PathBuf> {
    let partial = destination.with_file_name(format!("{}.part", destination.file_name().map(|n| n.to_string_lossy()).unwrap_or_default()));
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).map_err(|e| UpdateError(format!("download failed ({e})")))?;
    }
    let _ = fs::remove_file(&partial);
    let agent = http::agent(None);
    let total = remote_size(&agent, package)?;
    progress.total.store(total, Ordering::Relaxed);
    for attempt in 1..=DOWNLOAD_ATTEMPTS {
        let done = fs::metadata(&partial).map_or(0, |m| m.len());
        progress.done.store(done, Ordering::Relaxed);
        if done == total {
            break;
        }
        match download_from(&agent, package, &partial, done, total, progress) {
            Ok(()) => break,
            Err(e) if attempt == DOWNLOAD_ATTEMPTS => {
                let _ = fs::remove_file(&partial);
                return Err(UpdateError(format!("download failed ({e})")));
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_secs(u64::from(attempt) * 2));
    }
    let size = fs::metadata(&partial).map_or(0, |m| m.len());
    if size != total {
        let _ = fs::remove_file(&partial);
        return Err(UpdateError("download was cut short".into()));
    }
    fs::rename(&partial, destination).map_err(|e| UpdateError(format!("download failed ({e})")))?;
    Ok(destination.to_path_buf())
}

fn download_from(agent: &ureq::Agent, package: &Package, partial: &Path, from: u64, total: u64, progress: &Progress) -> Result<()> {
    let range = format!("bytes={from}-");
    let mut headers = vec![("Accept-Encoding", "identity")];
    if from > 0 {
        headers.push(("Range", &range));
    }
    let mut response = http::get(agent, &package.url, &headers)?;
    let resumed = match response.status {
        200 => false,
        206 => true,
        s => return Err(UpdateError(format!("the mirror answered {s}"))),
    };
    let mut file = OpenOptions::new().create(true).write(true).append(resumed).truncate(!resumed).open(partial).map_err(|e| UpdateError(e.to_string()))?;
    let mut done = if resumed { from } else { 0 };
    let mut reader = response.body.as_reader();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = reader.read(&mut buf).map_err(|e| UpdateError(e.to_string()))?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > total {
            return Err(UpdateError("the mirror sent more than the file's size".into()));
        }
        file.write_all(&buf[..n]).map_err(|e| UpdateError(e.to_string()))?;
        progress.done.store(done, Ordering::Relaxed);
    }
    file.sync_all().map_err(|e| UpdateError(e.to_string()))?;
    if done < total {
        return Err(UpdateError("the connection closed early".into()));
    }
    Ok(())
}

/// A short machine-readable summary for the log and the command line.
pub fn describe(installed: &str, check: &UpdateCheck) -> String {
    serde_json::json!({
        "installed": installed,
        "newest": check.newest,
        "installable": check.package.as_ref().map(|p| p.version.clone()),
        "source": check.package.as_ref().map(|p| p.source),
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apkpure_url(kind: &str, meta: &str) -> String {
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let bytes = meta.as_bytes();
        let mut encoded = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().fold(0u32, |acc, &b| (acc << 8) | u32::from(b)) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                encoded.push(alphabet[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        format!("https://download.pureapk.com/b/{kind}/Y29tLnJvYmxveA?_fn=x&c=1%7C{encoded}")
    }

    #[test]
    fn orders_versions_numerically() {
        assert!(version_key("2.746.1266") > version_key("2.745.1142"));
        assert!(version_key("2.1000.1") > version_key("2.999.9"));
        assert_eq!(version_key("unknown"), Vec::<u64>::new());
    }

    #[test]
    fn reads_apkpure_listing() {
        let mut data = b"\x0a\x02junk".to_vec();
        data.extend(apkpure_url("XAPK", "dev=Roblox%20Corporation&t=xapk&s=146561401&vn=2.745.1142&vc=20136").bytes());
        data.extend(b"\x12\x00binary\x00");
        data.extend(apkpure_url("APK", "dev=Roblox%20Corporation&t=apk&s=236553822&vn=2.746.1266&vc=20836").bytes());
        data.push(0x1a);
        let packages = parse_apkpure(&data);
        assert_eq!(packages.len(), 2);
        assert_eq!(packages[0].version, "2.746.1266");
        assert_eq!(packages[0].kind, Kind::Apk);
        assert_eq!(packages[0].size, 236553822);
        assert_eq!(packages[1].kind, Kind::Xapk);
        assert!(packages[1].url.starts_with("https://download.pureapk.com/b/XAPK/"));
    }

    #[test]
    fn ignores_malformed_links() {
        let data = b"https://download.pureapk.com/b/EXE/abc?c=1%7CYWJj https://download.pureapk.com/b/APK/a%2Fb?c=x";
        assert!(parse_apkpure(data).is_empty());
    }

    #[test]
    fn reads_uptodown_version() {
        assert_eq!(parse_uptodown(r#"{"@type":"SoftwareApplication","softwareVersion":"2.746.1266","x":1}"#).as_deref(), Some("2.746.1266"));
        assert_eq!(parse_uptodown("<html>nothing</html>"), None);
    }

    #[test]
    fn release_page_slug() {
        assert_eq!(apkmirror_release_page("2.746.1266"), "https://www.apkmirror.com/apk/roblox-corporation/roblox/roblox-2-746-1266-release/");
    }

    /// Serves `body` over plain HTTP, honouring `Range: bytes=N-`, cutting each answer after `cut` bytes.
    fn serve(body: Vec<u8>, cut: usize, answers: usize) -> String {
        use std::io::{BufRead, BufReader};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/roblox.apk", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().take(answers) {
                let mut stream = stream.unwrap();
                let mut start = 0usize;
                for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(range) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        start = range.split('-').next().unwrap().parse().unwrap();
                    }
                }
                let part = &body[start..];
                let status = if start > 0 { "206 Partial Content" } else { "200 OK" };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n", part.len(), body.len() - 1, body.len());
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&part[..part.len().min(cut)]);
            }
        });
        url
    }

    #[test]
    fn download_writes_the_file_and_reports_progress() {
        let body: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        let package = Package { version: "1".into(), kind: Kind::Apk, url: serve(body.clone(), usize::MAX, 4), size: body.len() as u64, source: "test" };
        let dir = crate::fsutil::test_dir("download");
        let progress = Progress::default();
        let path = download(&package, &dir.join("r.apk"), &progress).unwrap();
        assert_eq!(fs::read(path).unwrap(), body);
        assert_eq!(progress.fraction(), Some(1.0));
    }

    #[test]
    fn an_interrupted_download_resumes() {
        let body: Vec<u8> = (0..2_000_000u32).map(|i| (i % 241) as u8).collect();
        let package = Package { version: "1".into(), kind: Kind::Apk, url: serve(body.clone(), 700_000, 8), size: body.len() as u64, source: "test" };
        let dir = crate::fsutil::test_dir("download-resume");
        let path = download(&package, &dir.join("r.apk"), &Progress::default()).unwrap();
        assert_eq!(fs::read(path).unwrap(), body);
    }

    #[test]
    fn a_download_that_keeps_failing_leaves_nothing_behind() {
        let package = Package { version: "1".into(), kind: Kind::Apk, url: serve(vec![1; 100_000], 10, 16), size: 100_000, source: "test" };
        let dir = crate::fsutil::test_dir("download-short");
        assert!(download(&package, &dir.join("r.apk"), &Progress::default()).is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    }

    #[test]
    fn percent_decoding() {
        assert_eq!(percent_decode("Roblox%20Corporation"), "Roblox Corporation");
        assert_eq!(percent_decode("50%"), "50%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
    }
}
