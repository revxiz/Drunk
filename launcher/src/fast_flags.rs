//! Roblox fast flags: the ones Drunk's settings set, and the ones you add yourself. The runtime
//! writes them into the running engine (ATL_ROBLOX_FFLAGS), which registers each flag under its
//! name without the type prefix that ClientAppSettings.json files use ("DFIntTaskSchedulerTargetFps"
//! is the engine's "TaskSchedulerTargetFps"). Numbers and true/false values can be set; text flags
//! can't yet.

use std::collections::BTreeMap;

/// Longest first, so "DFInt" isn't read as "FInt" after a "D".
const PREFIXES: &[(&str, Kind)] = &[
    ("DFString", Kind::Text),
    ("SFString", Kind::Text),
    ("FString", Kind::Text),
    ("DFFlag", Kind::Bool),
    ("SFFlag", Kind::Bool),
    ("DFInt", Kind::Int),
    ("SFInt", Kind::Int),
    ("DFLog", Kind::Int),
    ("SFLog", Kind::Int),
    ("FFlag", Kind::Bool),
    ("FInt", Kind::Int),
    ("FLog", Kind::Int),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    Int,
    Text,
    Unknown,
}

/// The engine's name for a flag and the kind its prefix says it is.
pub fn split_name(name: &str) -> (&str, Kind) {
    for (prefix, kind) in PREFIXES {
        if let Some(rest) = name.strip_prefix(prefix) {
            if rest.starts_with(|c: char| c.is_ascii_uppercase()) {
                return (rest, *kind);
            }
        }
    }
    (name, Kind::Unknown)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 128 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The value as the runtime takes it, or why it can't be used.
pub fn runtime_value(name: &str, value: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err(format!("\"{name}\" isn't a flag name: use letters, digits and underscores."));
    }
    let value = value.trim();
    let as_bool = match value.to_ascii_lowercase().as_str() {
        "true" => Some("true"),
        "false" => Some("false"),
        _ => None,
    };
    let as_int = value.parse::<i32>().ok().map(|n| n.to_string());
    match split_name(name).1 {
        Kind::Text => Err(format!("{name} is a text flag. Drunk can set number and true/false flags only.")),
        Kind::Bool => as_bool.map(str::to_owned).ok_or_else(|| format!("{name} takes true or false.")),
        Kind::Int => as_int.ok_or_else(|| format!("{name} takes a whole number.")),
        Kind::Unknown => as_bool.map(str::to_owned).or(as_int).ok_or_else(|| format!("{name} needs a whole number or true/false.")),
    }
}

/// Flags from a ClientAppSettings.json style object, as (name, value text) pairs.
pub fn parse_json(text: &str) -> Result<Vec<(String, String)>, String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("That isn't valid JSON: {e}."))?;
    let object = value.as_object().ok_or("Paste an object like {\"DFIntTaskSchedulerTargetFps\": 144}.")?;
    let mut flags = Vec::new();
    for (name, value) in object {
        let text = match value {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Bool(b) => b.to_string(),
            serde_json::Value::Number(n) => n.to_string(),
            _ => return Err(format!("{name} has a value that isn't text, a number or true/false.")),
        };
        flags.push((name.clone(), text));
    }
    Ok(flags)
}

/// The runtime's list, "Name=Value,Name=Value". The settings' flags come first (engine names, and
/// values such as "display" that only the runtime understands); your own flags override them, and
/// ones that can't be used are left out.
pub fn runtime_list(settings_flags: &[(&str, String)], own: &BTreeMap<String, String>) -> String {
    let mut merged: BTreeMap<String, String> = settings_flags.iter().map(|(n, v)| (n.to_string(), v.clone())).collect();
    for (name, value) in own {
        if let Ok(value) = runtime_value(name, value) {
            merged.insert(split_name(name).0.to_string(), value);
        }
    }
    merged.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_type_prefixes() {
        assert_eq!(split_name("DFIntTaskSchedulerTargetFps"), ("TaskSchedulerTargetFps", Kind::Int));
        assert_eq!(split_name("FFlagDebugGraphicsPreferVulkan"), ("DebugGraphicsPreferVulkan", Kind::Bool));
        assert_eq!(split_name("FIntDebugForceMSAASamples"), ("DebugForceMSAASamples", Kind::Int));
        assert_eq!(split_name("DFStringSomething"), ("Something", Kind::Text));
        assert_eq!(split_name("TaskSchedulerTargetFps"), ("TaskSchedulerTargetFps", Kind::Unknown));
        // a flag whose own name starts with "Flag" keeps it
        assert_eq!(split_name("FFlagFlagX"), ("FlagX", Kind::Bool));
        assert_eq!(split_name("FIntegerThing"), ("FIntegerThing", Kind::Unknown));
    }

    #[test]
    fn values_match_the_kind() {
        assert_eq!(runtime_value("FFlagA", "True"), Ok("true".into()));
        assert!(runtime_value("FFlagA", "1").is_err());
        assert_eq!(runtime_value("DFIntA", " 144 "), Ok("144".into()));
        assert!(runtime_value("DFIntA", "1.5").is_err());
        assert!(runtime_value("FStringA", "x").is_err());
        assert_eq!(runtime_value("Plain", "false"), Ok("false".into()));
        assert!(runtime_value("bad name", "1").is_err());
        assert!(runtime_value("Comma,Name", "1").is_err());
    }

    #[test]
    fn imports_json_objects() {
        let flags = parse_json(r#"{"DFIntTaskSchedulerTargetFps": 144, "FFlagX": true, "FIntY": "4"}"#).unwrap();
        assert_eq!(flags.len(), 3);
        assert!(flags.contains(&("FFlagX".into(), "true".into())));
        assert!(parse_json("[1, 2]").is_err());
        assert!(parse_json("{").is_err());
    }

    #[test]
    fn own_flags_override_settings_and_bad_ones_drop_out() {
        let mut own = BTreeMap::new();
        own.insert("DFIntTaskSchedulerTargetFps".to_string(), "90".to_string());
        own.insert("FStringNope".to_string(), "x".to_string());
        let list = runtime_list(&[("TaskSchedulerTargetFps", "display".into()), ("DebugForceMSAASamples", "4".into())], &own);
        assert_eq!(list, "DebugForceMSAASamples=4,TaskSchedulerTargetFps=90");
        assert_eq!(runtime_list(&[("TaskSchedulerTargetFps", "display".into())], &BTreeMap::new()), "TaskSchedulerTargetFps=display");
    }
}
