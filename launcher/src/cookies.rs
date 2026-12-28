//! ATL's WebView cookie jar (`app_webview/cookies`), which the Android app restores its sign-in
//! from. The format is Java DataOutputStream, version 1: per cookie the strings uri, name, value,
//! domain and path, then secure, httpOnly, version and expiry (ms).

use std::fs;
use std::io;
use std::path::Path;

const VERSION: i32 = 1;
const SESSION_COOKIE: &[u8] = b".ROBLOSECURITY";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub strings: [Vec<u8>; 5],
    pub flags: [u8; 14],
}

pub fn parse(data: &[u8]) -> Option<Vec<Record>> {
    if data.get(..4)? != VERSION.to_be_bytes() {
        return None;
    }
    let mut records = Vec::new();
    let mut pos = 4;
    while pos < data.len() {
        let mut strings: [Vec<u8>; 5] = Default::default();
        for s in &mut strings {
            let n = u16::from_be_bytes(data.get(pos..pos + 2)?.try_into().ok()?) as usize;
            *s = data.get(pos + 2..pos + 2 + n)?.to_vec();
            pos += 2 + n;
        }
        let flags: [u8; 14] = data.get(pos..pos + 14)?.try_into().ok()?;
        pos += 14;
        records.push(Record { strings, flags });
    }
    Some(records)
}

pub fn serialize(records: &[Record]) -> Vec<u8> {
    let mut out = VERSION.to_be_bytes().to_vec();
    for record in records {
        for s in &record.strings {
            out.extend_from_slice(&(s.len() as u16).to_be_bytes());
            out.extend_from_slice(s);
        }
        out.extend_from_slice(&record.flags);
    }
    out
}

fn session_record(value: &str, expires_ms: i64) -> Record {
    let mut flags = [0u8; 14];
    flags[0] = 1; // secure
    flags[1] = 1; // httpOnly
    flags[6..14].copy_from_slice(&expires_ms.to_be_bytes()); // version 0 stays in [2..6]
    Record {
        strings: [b"https://roblox.com".to_vec(), SESSION_COOKIE.to_vec(), value.as_bytes().to_vec(), b".roblox.com".to_vec(), b"/".to_vec()],
        flags,
    }
}

/// Make the app start signed in with this .ROBLOSECURITY (Roblox must not be running): any old
/// session cookie is replaced, every other cookie is kept.
pub fn set_roblox_session(jar: &Path, cookie_value: &str, now_ms: i64) -> io::Result<()> {
    if cookie_value.is_empty() || cookie_value.len() > u16::MAX as usize {
        return Err(io::Error::other("unusable session cookie"));
    }
    let mut records = fs::read(jar).ok().and_then(|data| parse(&data)).unwrap_or_default();
    records.retain(|r| r.strings[1] != SESSION_COOKIE);
    records.insert(0, session_record(cookie_value, now_ms + 365 * 24 * 3600 * 1000));
    if let Some(parent) = jar.parent() {
        fs::create_dir_all(parent)?;
    }
    crate::fsutil::write_atomic(jar, &serialize(&records), 0o600)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str, value: &str) -> Record {
        Record {
            strings: [b"https://roblox.com".to_vec(), name.as_bytes().to_vec(), value.as_bytes().to_vec(), b"roblox.com".to_vec(), b"/".to_vec()],
            flags: [0; 14],
        }
    }

    #[test]
    fn replaces_the_session_and_keeps_the_rest() {
        let dir = crate::fsutil::test_dir("cookies");
        let jar = dir.join("app_webview/cookies");
        fs::create_dir_all(jar.parent().unwrap()).unwrap();
        fs::write(&jar, serialize(&[record(".ROBLOSECURITY", "old"), record("RBXEventTrackerV2", "keep")])).unwrap();
        set_roblox_session(&jar, "new-token", 1_000).unwrap();
        let records = parse(&fs::read(&jar).unwrap()).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].strings[2], b"new-token");
        assert_eq!(records[0].strings[3], b".roblox.com");
        assert_eq!(records[0].flags[..2], [1, 1]);
        assert_eq!(i64::from_be_bytes(records[0].flags[6..].try_into().unwrap()), 1_000 + 365 * 24 * 3600 * 1000);
        assert_eq!(records[1].strings[2], b"keep");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&jar).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_damaged_jar_is_replaced() {
        let dir = crate::fsutil::test_dir("cookies-damaged");
        let jar = dir.join("cookies");
        fs::write(&jar, b"\x00\x00\x00\x01\x00\xffbroken").unwrap();
        set_roblox_session(&jar, "t", 0).unwrap();
        assert_eq!(parse(&fs::read(&jar).unwrap()).unwrap().len(), 1);
    }

    #[test]
    fn rejects_unknown_versions() {
        assert!(parse(b"\x00\x00\x00\x02").is_none());
    }
}
