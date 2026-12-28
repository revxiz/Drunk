//! What Roblox's log says about the game you are in: joining a place, the server it connected to,
//! and leaving. The server's address is Roblox's public relay for that game server, which is what
//! the location lookup uses (the same way Bloxstrap and Fishstrap find a server's location).

use std::time::Duration;

#[derive(Clone, Debug, PartialEq)]
pub enum GameEvent {
    Joining { place_id: u64 },
    Server { address: String },
    Left,
}

/// One line of the session log.
pub fn parse(line: &str) -> Option<GameEvent> {
    if let Some(rest) = line.split("! Joining game '").nth(1) {
        let place = rest.split(" place ").nth(1)?.split_whitespace().next()?;
        return Some(GameEvent::Joining { place_id: place.parse().ok()? });
    }
    if let Some(rest) = line.split("UDMUX Address = ").nth(1) {
        let address = rest.split(',').next()?.trim();
        return address.parse::<std::net::IpAddr>().ok().map(|_| GameEvent::Server { address: address.to_string() });
    }
    if line.contains("[FLog::SingleSurfaceApp] leaveUGCGameInternal") {
        return Some(GameEvent::Left);
    }
    None
}

/// "Frankfurt, Hesse, Germany" from ipinfo.io's answer, without repeating parts.
pub fn describe_location(json: &serde_json::Value) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for key in ["city", "region", "country"] {
        if let Some(value) = json.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty()) {
            if !parts.contains(&value) {
                parts.push(value);
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Looks the server's address up with ipinfo.io. Sends only the server's address.
pub fn server_location(address: &str) -> Result<String, String> {
    let agent = crate::http::agent(Some(Duration::from_secs(10)));
    let url = format!("https://ipinfo.io/{address}/json");
    let body = crate::http::get_bytes(&agent, &url, &[("Accept", "application/json")], 64 << 10).map_err(|e| e.to_string())?;
    let json: serde_json::Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    describe_location(&json).ok_or_else(|| "no location for that address".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_join_server_and_leave_lines() {
        let join = "I/Roblox  (1): 2026-12-10T16:03:10.382Z,1.38,3e,6 [FLog::Output] ! Joining game '71138ac6-0cbd-4775-8b84-1d708c529701' place 8657806289 at 10.34.1.2";
        assert_eq!(parse(join), Some(GameEvent::Joining { place_id: 8657806289 }));
        let server = "I/Roblox  (1): 2026-12-10T16:03:10.385Z,1.38,3e,7 [FLog::Network] UDMUX Address = 128.116.1.2, Port = 50703 | RCC Server Address = 10.34.1.2, Port = 50703";
        assert_eq!(parse(server), Some(GameEvent::Server { address: "128.116.1.2".into() }));
        assert_eq!(parse("I/Roblox  (1): 2026,410.59,7e,6 [FLog::SingleSurfaceApp] leaveUGCGameInternal"), Some(GameEvent::Left));
        assert_eq!(parse("I/Roblox  (1): [FLog::Network] UDMUX Address = not-an-ip, Port = 1"), None);
        assert_eq!(parse("anything else"), None);
    }

    #[test]
    fn describes_locations_without_repeats() {
        let json = serde_json::json!({"ip": "128.116.1.2", "city": "Frankfurt am Main", "region": "Hesse", "country": "DE"});
        assert_eq!(describe_location(&json).as_deref(), Some("Frankfurt am Main, Hesse, DE"));
        let json = serde_json::json!({"city": "Singapore", "region": "Singapore", "country": "SG"});
        assert_eq!(describe_location(&json).as_deref(), Some("Singapore, SG"));
        assert_eq!(describe_location(&serde_json::json!({"bogon": true})), None);
    }
}
