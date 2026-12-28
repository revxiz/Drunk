//! Turning the links roblox.com's Play buttons open into what the Android app understands.
//!
//! The desktop site launches `roblox-player:1+launchmode:play+gameinfo:<ticket>+placelauncherurl:<url>+...`.
//! The ticket is a one-time sign-in for the account that is logged in on the website; the place
//! launcher URL names the place and, when you join a friend or pick a server, the exact server.

use std::fmt;
use std::time::Duration;

use crate::http;

const REDEEM_URL: &str = "https://auth.roblox.com/v1/authentication-ticket/redeem";

#[derive(Debug)]
pub struct LinkError(pub String);

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LinkError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    /// roblox:// link for the Android app; None just opens the app.
    pub deep_link: Option<String>,
    /// One-time sign-in ticket for the website's account.
    pub ticket: Option<String>,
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

fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The query parameters of a URL, first value of each name.
fn query_params(url: &str) -> Vec<(String, String)> {
    let query = url.split_once('?').map_or("", |(_, q)| q);
    let query = query.split('#').next().unwrap_or("");
    let mut out: Vec<(String, String)> = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let (k, v) = (percent_decode(k), percent_decode(v));
        if !v.is_empty() && !out.iter().any(|(existing, _)| *existing == k) {
            out.push((k, v));
        }
    }
    out
}

fn param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The roblox:// deep link for a place launcher request (names from the app's own link parser).
fn deep_link(params: &[(String, String)]) -> Option<String> {
    let place = param(params, "placeId");
    let user = param(params, "userId");
    if param(params, "request") == Some("RequestFollowUser") {
        if let Some(user) = user {
            return Some(format!("roblox://experiences/start?userId={}", percent_encode(user)));
        }
    }
    let place = place.filter(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))?;
    let mut query = vec![("placeId", place)];
    if let Some(game) = param(params, "gameId") {
        query.push(("gameInstanceId", game));
    }
    if let Some(link) = param(params, "linkCode") {
        query.push(("linkCode", link));
    } else if let Some(access) = param(params, "accessCode") {
        query.push(("accessCode", access));
    }
    if let Some(data) = param(params, "launchData") {
        query.push(("launchData", data));
    }
    let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", percent_encode(v))).collect();
    Some(format!("roblox://experiences/start?{}", query.join("&")))
}

/// The launch a roblox-player:, roblox: or roblox.com/games/start link asks for.
pub fn parse(link: &str) -> Result<Launch, LinkError> {
    let link = link.trim();
    let scheme = link.split(':').next().unwrap_or("").to_ascii_lowercase();
    match scheme.as_str() {
        "roblox-player" => {
            let mut fields: Vec<(String, String)> = Vec::new();
            for part in link.split_once(':').map_or("", |(_, rest)| rest).split('+') {
                let (key, value) = part.split_once(':').unwrap_or((part, ""));
                fields.push((key.to_ascii_lowercase(), value.to_owned()));
            }
            let field = |name: &str| fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str());
            let launcher = percent_decode(field("placelauncherurl").unwrap_or(""));
            let ticket = field("gameinfo").filter(|t| !t.is_empty()).map(str::to_owned);
            if field("launchmode").unwrap_or("play") != "play" {
                return Ok(Launch { deep_link: None, ticket });
            }
            Ok(Launch { deep_link: deep_link(&query_params(&launcher)), ticket })
        }
        "roblox" => Ok(Launch { deep_link: Some(link.to_owned()), ticket: None }),
        "https" => {
            let host = link.split("://").nth(1).and_then(|r| r.split(['/', '?']).next()).unwrap_or("");
            if host == "roblox.com" || host.ends_with(".roblox.com") {
                Ok(Launch { deep_link: deep_link(&query_params(link)), ticket: None })
            } else {
                Err(LinkError(format!("not a Roblox link: {host}")))
            }
        }
        _ => Err(LinkError(format!("not a Roblox link: {scheme}:"))),
    }
}

/// The link without its sign-in ticket, for logs.
pub fn redact(link: &str) -> String {
    if link.to_ascii_lowercase().starts_with("roblox-player:") {
        link.split('+')
            .map(|p| if p.to_ascii_lowercase().starts_with("gameinfo:") { "gameinfo:<ticket>" } else { p })
            .collect::<Vec<_>>()
            .join("+")
    } else {
        link.to_owned()
    }
}

/// Exchange a sign-in ticket for the account's .ROBLOSECURITY cookie value.
///
/// A ticket works once, so the only repeat is the CSRF handshake Roblox's API asks for, which
/// rejects the first request before it reads the ticket.
pub fn redeem(ticket: &str) -> Result<String, LinkError> {
    let agent = http::agent(Some(Duration::from_secs(20)));
    let body = serde_json::json!({ "authenticationTicket": ticket }).to_string();
    let mut csrf: Option<String> = None;
    for attempt in 0..2 {
        let mut request = agent
            .post(REDEEM_URL)
            .header("Content-Type", "application/json")
            .header("RBXAuthenticationNegotiation", "1")
            .header("Referer", "https://www.roblox.com/")
            .header("Origin", "https://www.roblox.com")
            .header("User-Agent", "Roblox/Linux Drunk");
        if let Some(token) = &csrf {
            request = request.header("x-csrf-token", token.as_str());
        }
        let response = request.send(body.as_bytes()).map_err(|e| LinkError(format!("couldn't reach Roblox to sign in ({e})")))?;
        let response = http::into_response(response);
        if response.status == 403 && attempt == 0 {
            if let Some(token) = response.header("x-csrf-token") {
                csrf = Some(token.to_owned());
                continue;
            }
        }
        if !(200..300).contains(&response.status) {
            return Err(LinkError(format!("Roblox didn't accept the sign-in from the website ({})", response.status)));
        }
        for cookie in response.headers_named("set-cookie") {
            if let Some((name, rest)) = cookie.split_once('=') {
                if name.trim() == ".ROBLOSECURITY" {
                    let value = rest.split(';').next().unwrap_or("");
                    if !value.is_empty() {
                        return Ok(value.to_owned());
                    }
                }
            }
        }
        return Err(LinkError("Roblox accepted the sign-in but sent no session".into()));
    }
    Err(LinkError("Roblox kept asking for a new security token".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SITE_LINK: &str = "roblox-player:1+launchmode:play+gameinfo:SECRET+launchtime:1793313613157+placelauncherurl:https%3A%2F%2Fwww.roblox.com%2FGame%2FPlaceLauncher.ashx%3Frequest%3DRequestGameJob%26browserTrackerId%3D1%26placeId%3D95206881%26gameId%3D1ec0666a-e6ba-4aed-a5d3-31f4c52e1a6a%26isPlayTogetherGame%3Dfalse+browsertrackerid:1+robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp";

    #[test]
    fn joins_the_exact_server() {
        let launch = parse(SITE_LINK).unwrap();
        assert_eq!(launch.ticket.as_deref(), Some("SECRET"));
        assert_eq!(launch.deep_link.as_deref(), Some("roblox://experiences/start?placeId=95206881&gameInstanceId=1ec0666a-e6ba-4aed-a5d3-31f4c52e1a6a"));
    }

    #[test]
    fn follows_a_friend_and_keeps_private_servers() {
        let follow = "roblox-player:1+launchmode:play+gameinfo:T+placelauncherurl:https%3A%2F%2Fwww.roblox.com%2FGame%2FPlaceLauncher.ashx%3Frequest%3DRequestFollowUser%26userId%3D42";
        assert_eq!(parse(follow).unwrap().deep_link.as_deref(), Some("roblox://experiences/start?userId=42"));
        let private = "https://www.roblox.com/games/start?placeId=1&linkCode=abc&accessCode=zzz";
        assert_eq!(parse(private).unwrap().deep_link.as_deref(), Some("roblox://experiences/start?placeId=1&linkCode=abc"));
    }

    #[test]
    fn edit_mode_only_signs_in() {
        let edit = "roblox-player:1+launchmode:edit+gameinfo:T+placelauncherurl:x";
        assert_eq!(parse(edit).unwrap(), Launch { deep_link: None, ticket: Some("T".into()) });
    }

    #[test]
    fn rejects_other_links() {
        assert!(parse("https://evil.example/games/start?placeId=1").is_err());
        assert!(parse("https://roblox.com.evil.example/?placeId=1").is_err());
        assert!(parse("file:///etc/passwd").is_err());
        assert!(parse("roblox-player:1+placelauncherurl:https%3A%2F%2Fwww.roblox.com%2F%3FplaceId%3D1%2522").unwrap().deep_link.is_none());
    }

    #[test]
    fn redacts_the_ticket() {
        let redacted = redact(SITE_LINK);
        assert!(!redacted.contains("SECRET"));
        assert!(redacted.contains("gameinfo:<ticket>"));
        assert_eq!(redact("roblox://experiences/start?placeId=1"), "roblox://experiences/start?placeId=1");
    }
}
