//! ATL rewrites Roblox's GLSL so NVIDIA's compiler accepts it (no implicit int to uint in index
//! arithmetic, C7011). The pattern and replacement are read from ATL's egl.c and run through GLib's
//! regex engine, the one the C code uses, so this fails when the runtime's rewrite regresses.

use gtk::glib;

fn c_string_after<'a>(text: &'a str, marker: &str) -> Option<String> {
    let start = text.find(marker)? + marker.len();
    let rest = &text[start..];
    let open = rest.find('"')? + 1;
    let mut out = String::new();
    let mut chars = rest[open..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c => out.push(c),
        }
    }
    None
}

fn rewrite() -> Option<impl Fn(&str) -> String> {
    let atl = std::env::var("ATL").unwrap_or_else(|_| {
        let cache = std::env::var("XDG_CACHE_HOME")
            .unwrap_or_else(|_| format!("{}/.cache", std::env::var("HOME").unwrap_or_default()));
        format!("{cache}/drunk/runtime-build/src/android_translation_layer")
    });
    let Ok(source) = std::fs::read_to_string(format!("{atl}/src/libandroid/egl.c")) else {
        eprintln!("no ATL checkout at {atl}; skipping");
        return None;
    };
    let pattern = c_string_after(&source, "g_regex_new(").expect("pattern in egl.c");
    let replacement = c_string_after(&source, "g_regex_replace(").expect("replacement in egl.c");
    let regex = glib::Regex::new(&pattern, glib::RegexCompileFlags::empty(), glib::RegexMatchFlags::empty()).unwrap().unwrap();
    Some(move |line: &str| regex.replace(line, 0, &replacement, glib::RegexMatchFlags::empty()).unwrap().to_string())
}

#[test]
fn uint_index_literals_get_a_suffix() {
    let Some(rewrite) = rewrite() else { return };
    let line = "vec3 c = CB12[((uint(POSITION.w) >> 8u) & 255u) * 1 + 0].xyz;";
    assert_eq!(rewrite(line), "vec3 c = CB12[((uint(POSITION.w) >> 8u) & 255u) * 1u + 0u].xyz;");
}

#[test]
fn other_indexing_is_untouched() {
    let Some(rewrite) = rewrite() else { return };
    for line in ["x = CB0[i * 4 + 2];", "uint _251 = (VARYING1 >> uint(8)) & 255u;", "y = a[(b & 63u) * 2u + 1u];"] {
        assert_eq!(rewrite(line), line);
    }
}
