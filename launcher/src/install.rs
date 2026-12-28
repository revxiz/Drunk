//! Installing a Roblox bundle (.apkm/.apks/.xapk) or an APK that carries x86_64 libraries.
//!
//! Nothing is installed unless every part is signed by Roblox Corporation and belongs to the same
//! version. The new version is assembled in a staging directory and switched to with a rename.

use std::fmt;
use std::fs::{self, File};
use std::io::BufWriter;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::apk::{self, ROBLOX_CERT_SHA256, manifest, signing};
use crate::paths::{self, APK_NAME, PACKAGE, SPLIT_NAME};
use crate::zipread::{Archive, Entry};

#[derive(Debug)]
pub struct InstallError(pub String);

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InstallError {}

impl From<std::io::Error> for InstallError {
    fn from(e: std::io::Error) -> Self {
        InstallError(e.to_string())
    }
}

type Result<T> = std::result::Result<T, InstallError>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installed {
    pub version: String,
    pub version_code: String,
    pub installed_at: u64,
    pub source: String,
    pub signer_sha256: String,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The installed Roblox version, or None.
pub fn installed() -> Option<Installed> {
    let dir = paths::roblox_dir();
    let info: Installed = serde_json::from_slice(&fs::read(dir.join("installed.json")).ok()?).ok()?;
    dir.join("current").join(APK_NAME).is_file().then_some(info)
}

fn leaf(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The base APK and the x86_64 config split among a bundle's entries.
fn bundle_members<'a>(names: impl Iterator<Item = &'a str>) -> (Option<&'a str>, Option<&'a str>) {
    let (mut base, mut split) = (None, None);
    for name in names {
        let leaf = leaf(name);
        if !leaf.ends_with(".apk") {
            continue;
        }
        if leaf == "base.apk" || leaf == APK_NAME {
            base = Some(name);
        } else if leaf.contains("x86_64") {
            split = Some(name);
        }
    }
    (base, split)
}

/// An APK that carries its own x86_64 libraries instead of shipping them in a split.
fn is_universal_apk(archive: &Archive) -> bool {
    archive.dir.find("AndroidManifest.xml").is_some() && archive.names().any(|n| n.starts_with("lib/x86_64/"))
}

pub fn looks_like_roblox_package(path: &Path) -> bool {
    match Archive::open(path) {
        Ok(archive) => {
            let (base, split) = bundle_members(archive.names());
            (base.is_some() && split.is_some()) || is_universal_apk(&archive)
        }
        Err(_) => false,
    }
}

fn read_manifest(apk: &Path) -> Result<manifest::Manifest> {
    let unreadable = |e: &dyn fmt::Display| InstallError(format!("Couldn't read the app's manifest ({e}). Nothing was installed."));
    let archive = Archive::open(apk).map_err(|e| unreadable(&e))?;
    let entry = archive.dir.find("AndroidManifest.xml").ok_or_else(|| unreadable(&"no AndroidManifest.xml"))?;
    let data = archive.read(entry).map_err(|e| unreadable(&e))?;
    manifest::read(&data).map_err(|e| unreadable(&e))
}

fn extract_member(archive: &Archive, entry: &Entry, dest: &Path) -> Result<()> {
    let mut out = BufWriter::new(File::create(dest)?);
    archive.extract(entry, &mut out).map_err(|e| InstallError(format!("The bundle is damaged: {e}")))?;
    out.into_inner().map_err(|e| InstallError(e.to_string()))?.sync_all()?;
    Ok(())
}

fn unique_dir(parent: &Path, prefix: &str) -> Result<PathBuf> {
    for attempt in 0..100u32 {
        let dir = parent.join(format!("{prefix}{}-{}-{attempt}", std::process::id(), now()));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(InstallError("couldn't create a staging directory".into()))
}

/// Android maps the native libraries out of the APK; ATL looks for them in the app's lib dir.
fn stage_native_libs(apk_with_libs: &Path, app_data: &Path) -> Result<()> {
    fs::create_dir_all(app_data)?;
    let fresh = unique_dir(app_data, ".lib-")?;
    let result = (|| {
        let archive = Archive::open(apk_with_libs).map_err(|e| InstallError(e.to_string()))?;
        for entry in archive.dir.entries.iter().filter(|e| e.name.starts_with("lib/x86_64/") && e.name.ends_with(".so")) {
            extract_member(&archive, entry, &fresh.join(leaf(&entry.name)))?;
        }
        let lib = app_data.join("lib");
        let old = app_data.join(".lib-old");
        let _ = fs::remove_dir_all(&old);
        if lib.exists() {
            fs::rename(&lib, &old)?;
        }
        fs::rename(&fresh, &lib)?;
        let _ = fs::remove_dir_all(&old);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&fresh);
    }
    result
}

/// Verify and install a bundle or a universal APK. Returns what was installed.
pub fn install_package(path: &Path) -> Result<Installed> {
    install_package_in(path, &paths::roblox_dir(), &paths::app_data())
}

pub fn install_package_in(path: &Path, roblox_dir: &Path, app_data: &Path) -> Result<Installed> {
    let archive = Archive::open(path).map_err(|e| InstallError(format!("Not a readable APK bundle or APK: {e}")))?;
    fs::create_dir_all(roblox_dir)?;
    let staging = unique_dir(roblox_dir, ".staging-")?;
    let result = install_into(&archive, path, &staging, roblox_dir, app_data);
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn install_into(archive: &Archive, path: &Path, staging: &Path, roblox_dir: &Path, app_data: &Path) -> Result<Installed> {
    let base_apk = staging.join(APK_NAME);
    let split_apk = staging.join(SPLIT_NAME);
    let (base, split) = bundle_members(archive.names());
    let has_split = match (base, split) {
        (Some(base), Some(split)) => {
            extract_member(archive, archive.dir.find(base).unwrap(), &base_apk)?;
            extract_member(archive, archive.dir.find(split).unwrap(), &split_apk)?;
            true
        }
        (Some(_), None) => return Err(InstallError("The bundle has no x86_64 part. Download the variant that lists x86_64.".into())),
        _ if is_universal_apk(archive) => {
            fs::copy(path, &base_apk)?;
            false
        }
        _ => return Err(InstallError("The file has no base APK and no x86_64 libraries.".into())),
    };

    let mut parts = vec![("base APK", base_apk.as_path())];
    if has_split {
        parts.push(("x86_64 APK", split_apk.as_path()));
    }
    for (label, part) in &parts {
        signing::require_signer(part, ROBLOX_CERT_SHA256)
            .map_err(|e| InstallError(format!("The {label} failed the Roblox signature check ({e}). Nothing was installed.")))?;
    }
    let info = read_manifest(&base_apk)?;
    let split_info = if has_split { read_manifest(&split_apk)? } else { info.clone() };
    let package = info.package.clone().unwrap_or_default();
    if package != PACKAGE {
        return Err(InstallError(format!("This is {package}, not Roblox. Nothing was installed.")));
    }
    if split_info.version_code != info.version_code {
        return Err(InstallError("The x86_64 part belongs to a different Roblox version. Nothing was installed.".into()));
    }
    let version = info.version_name.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| "unknown".into());
    let version_code = info.version_code.clone().unwrap_or_default();
    let dir_name = if version_code.is_empty() { version.clone() } else { version_code.clone() };
    if dir_name.contains('/') || dir_name.starts_with('.') {
        return Err(InstallError("The app reports an invalid version. Nothing was installed.".into()));
    }

    let target = roblox_dir.join(&dir_name);
    if target.exists() {
        fs::remove_dir_all(&target)?;
    }
    fs::rename(staging, &target)?;
    stage_native_libs(&target.join(if has_split { SPLIT_NAME } else { APK_NAME }), app_data)?;

    let current = roblox_dir.join("current");
    let tmp_link = roblox_dir.join(".current.new");
    let _ = fs::remove_file(&tmp_link);
    symlink(&dir_name, &tmp_link)?;
    fs::rename(&tmp_link, &current)?;
    for old in fs::read_dir(roblox_dir)?.flatten() {
        let name = old.file_name();
        let is_dir = old.file_type().is_ok_and(|t| t.is_dir());
        if is_dir && name != dir_name.as_str() && !name.to_string_lossy().starts_with('.') {
            let _ = fs::remove_dir_all(old.path());
        }
    }

    let installed = Installed {
        version,
        version_code,
        installed_at: now(),
        source: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        signer_sha256: apk::ROBLOX_CERT_SHA256.into(),
    };
    let json = serde_json::to_vec_pretty(&installed).map_err(|e| InstallError(e.to_string()))?;
    crate::fsutil::write_atomic(&roblox_dir.join("installed.json"), &json, 0o644)?;
    Ok(installed)
}

/// The newest Roblox bundle or APK in Downloads (searched two levels deep), newer than `newer_than`.
pub fn find_bundle_in_downloads(newer_than: SystemTime) -> Option<PathBuf> {
    let downloads = paths::downloads();
    let mut candidates = Vec::new();
    let mut dirs = vec![downloads.clone()];
    if let Ok(entries) = fs::read_dir(&downloads) {
        dirs.extend(entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()));
    }
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            let is_package = [".apkm", ".apks", ".xapk", ".apk"].iter().any(|ext| name.ends_with(ext));
            if !is_package || !(name.contains("roblox") || name.contains(PACKAGE)) {
                continue;
            }
            if let Ok(modified) = entry.metadata().and_then(|m| m.modified()) {
                if modified > newer_than {
                    candidates.push((modified, path));
                }
            }
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().map(|(_, p)| p).find(|p| looks_like_roblox_package(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zipread::build_zip;

    #[test]
    fn finds_bundle_members() {
        let names = ["base.apk", "split_config.arm64_v8a.apk", "split_config.x86_64.apk", "icon.png"];
        assert_eq!(bundle_members(names.iter().copied()), (Some("base.apk"), Some("split_config.x86_64.apk")));
        let xapk = ["com.roblox.client.apk", "config.x86_64.apk", "manifest.json"];
        assert_eq!(bundle_members(xapk.iter().copied()), (Some("com.roblox.client.apk"), Some("config.x86_64.apk")));
        assert_eq!(bundle_members(["base.apk", "split_config.arm64_v8a.apk"].iter().copied()), (Some("base.apk"), None));
    }

    #[test]
    fn recognises_packages() {
        let dir = crate::fsutil::test_dir("install-recognise");
        let universal = dir.join("roblox.apk");
        fs::write(&universal, build_zip(&[("AndroidManifest.xml", b"x", false), ("lib/x86_64/libroblox.so", b"elf", true)])).unwrap();
        assert!(looks_like_roblox_package(&universal));
        let arm_only = dir.join("roblox-arm.apk");
        fs::write(&arm_only, build_zip(&[("AndroidManifest.xml", b"x", false), ("lib/arm64-v8a/libroblox.so", b"elf", true)])).unwrap();
        assert!(!looks_like_roblox_package(&arm_only));
        let bundle = dir.join("roblox.apkm");
        fs::write(&bundle, build_zip(&[("base.apk", b"a", false), ("split_config.x86_64.apk", b"b", false)])).unwrap();
        assert!(looks_like_roblox_package(&bundle));
        let text = dir.join("roblox.xapk");
        fs::write(&text, b"not a zip").unwrap();
        assert!(!looks_like_roblox_package(&text));
    }

    #[test]
    fn unsigned_package_is_rejected_and_leaves_nothing_behind() {
        let dir = crate::fsutil::test_dir("install-unsigned");
        let bundle = dir.join("roblox.apkm");
        fs::write(&bundle, build_zip(&[("base.apk", &build_zip(&[("AndroidManifest.xml", b"x", false)]), false), ("split_config.x86_64.apk", b"b", false)])).unwrap();
        let err = install_package_in(&bundle, &dir.join("roblox"), &dir.join("data")).unwrap_err();
        assert!(err.0.contains("signature check"), "{err}");
        let leftovers: Vec<_> = fs::read_dir(dir.join("roblox")).unwrap().flatten().collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }
}
