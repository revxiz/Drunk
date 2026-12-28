//! Package name and version from an APK's binary AndroidManifest.xml.

use std::fmt;

const RES_STRING_POOL: u16 = 0x0001;
const RES_XML_RESOURCE_MAP: u16 = 0x0180;
const RES_XML_START_ELEMENT: u16 = 0x0102;
const UTF8_FLAG: u32 = 1 << 8;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;
const NO_INDEX: u32 = 0xffff_ffff;
/// android:versionCode and android:versionName: attribute names can be stripped, resource ids can't.
const VERSION_CODE_ID: u32 = 0x0101_021b;
const VERSION_NAME_ID: u32 = 0x0101_021c;

#[derive(Debug)]
pub struct ManifestError(pub String);

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ManifestError {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub package: Option<String>,
    pub version_code: Option<String>,
    pub version_name: Option<String>,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn strings(chunk: &[u8]) -> Option<Vec<String>> {
    let count = u32_at(chunk, 8)? as usize;
    let flags = u32_at(chunk, 16)?;
    let strings_start = u32_at(chunk, 20)? as usize;
    let utf8 = flags & UTF8_FLAG != 0;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let mut pos = strings_start + u32_at(chunk, 28 + i * 4)? as usize;
        if utf8 {
            pos += if *chunk.get(pos)? & 0x80 != 0 { 2 } else { 1 }; // length in UTF-16 units
            let mut n = *chunk.get(pos)? as usize;
            if n & 0x80 != 0 {
                n = ((n & 0x7f) << 8) | *chunk.get(pos + 1)? as usize;
                pos += 1;
            }
            out.push(String::from_utf8_lossy(chunk.get(pos + 1..pos + 1 + n)?).into_owned());
        } else {
            let mut n = u16_at(chunk, pos)? as usize;
            if n & 0x8000 != 0 {
                n = ((n & 0x7fff) << 16) | u16_at(chunk, pos + 2)? as usize;
                pos += 2;
            }
            let units: Vec<u16> = chunk.get(pos + 2..pos + 2 + 2 * n)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            out.push(String::from_utf16_lossy(&units));
        }
    }
    Some(out)
}

fn parse(manifest: &[u8]) -> Option<Option<Manifest>> {
    let mut pool: Vec<String> = Vec::new();
    let mut resource_ids: Vec<u32> = Vec::new();
    let mut pos = 8;
    while pos + 8 <= manifest.len() {
        let chunk_type = u16_at(manifest, pos)?;
        let header_size = u16_at(manifest, pos + 2)? as usize;
        let size = u32_at(manifest, pos + 4)? as usize;
        if size == 0 {
            break;
        }
        // like aapt's reader, a last chunk that claims more than the file holds is read up to its end
        let chunk = manifest.get(pos..(pos + size).min(manifest.len()))?;
        match chunk_type {
            RES_STRING_POOL => pool = strings(chunk)?,
            RES_XML_RESOURCE_MAP => {
                resource_ids = chunk.get(header_size..)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
            }
            RES_XML_START_ELEMENT if pool.get(u32_at(chunk, 20)? as usize).map(String::as_str) == Some("manifest") => {
                let attr_start = u16_at(chunk, 24)? as usize;
                let attr_size = u16_at(chunk, 26)? as usize;
                let attr_count = u16_at(chunk, 28)? as usize;
                let mut info = Manifest::default();
                for i in 0..attr_count {
                    let a = 16 + attr_start + i * attr_size;
                    let name = u32_at(chunk, a + 4)? as usize;
                    let raw = u32_at(chunk, a + 8)?;
                    let data_type = *chunk.get(a + 15)?;
                    let data = u32_at(chunk, a + 16)?;
                    let value = if data_type == TYPE_STRING || raw != NO_INDEX {
                        pool.get(if raw != NO_INDEX { raw } else { data } as usize)?.clone()
                    } else if data_type == TYPE_INT_DEC || data_type == TYPE_INT_HEX {
                        data.to_string()
                    } else {
                        continue;
                    };
                    match (resource_ids.get(name).copied(), pool.get(name).map(String::as_str)) {
                        (Some(VERSION_CODE_ID), _) | (_, Some("versionCode")) => info.version_code = Some(value),
                        (Some(VERSION_NAME_ID), _) | (_, Some("versionName")) => info.version_name = Some(value),
                        (_, Some("package")) => info.package = Some(value),
                        _ => {}
                    }
                }
                return Some(Some(info));
            }
            _ => {}
        }
        pos += size;
    }
    Some(None)
}

pub fn read(manifest: &[u8]) -> Result<Manifest, ManifestError> {
    if manifest.len() < 8 || u16_at(manifest, 0) != Some(0x0003) {
        return Err(ManifestError("not a binary XML manifest".into()));
    }
    match parse(manifest) {
        Some(Some(info)) => Ok(info),
        Some(None) => Err(ManifestError("no manifest element".into())),
        None => Err(ManifestError("malformed manifest".into())),
    }
}

/// A binary AndroidManifest.xml with one <manifest> element, as aapt writes it.
#[cfg(test)]
pub fn build_manifest(attributes: &[(&str, Result<&str, u32>)], strip_names: bool) -> Vec<u8> {
    let names: Vec<&str> = attributes.iter().map(|(n, _)| *n).collect();
    let mut pool: Vec<String> = names.iter().map(|n| n.to_string()).collect();
    for extra in std::iter::once("manifest").chain(attributes.iter().filter_map(|(_, v)| v.ok())) {
        if !pool.iter().any(|p| p == extra) {
            pool.push(extra.to_string());
        }
    }
    let index = |s: &str| pool.iter().position(|p| p == s).unwrap() as u32;
    let mut encoded: Vec<Vec<u8>> = pool
        .iter()
        .map(|s| {
            let units: Vec<u16> = s.encode_utf16().collect();
            let mut e = (units.len() as u16).to_le_bytes().to_vec();
            units.iter().for_each(|u| e.extend_from_slice(&u.to_le_bytes()));
            e.extend_from_slice(&[0, 0]);
            e
        })
        .collect();
    if strip_names {
        for e in encoded.iter_mut().take(names.len()) {
            *e = vec![0, 0, 0, 0];
        }
    }
    let mut offsets = Vec::new();
    let mut body = Vec::new();
    for e in &encoded {
        offsets.push(body.len() as u32);
        body.extend_from_slice(e);
    }
    let header_size = 28u32;
    let strings_start = header_size + 4 * pool.len() as u32;
    let mut string_pool = Vec::new();
    for v in [0x0001u16, header_size as u16] {
        string_pool.extend_from_slice(&v.to_le_bytes());
    }
    for v in [strings_start + body.len() as u32, pool.len() as u32, 0, 0, strings_start, 0] {
        string_pool.extend_from_slice(&v.to_le_bytes());
    }
    offsets.iter().for_each(|o| string_pool.extend_from_slice(&o.to_le_bytes()));
    string_pool.extend_from_slice(&body);
    let ids: Vec<u32> = names.iter().map(|n| match *n {
        "versionCode" => VERSION_CODE_ID,
        "versionName" => VERSION_NAME_ID,
        _ => 0,
    }).collect();
    let mut res_map = Vec::new();
    res_map.extend_from_slice(&0x0180u16.to_le_bytes());
    res_map.extend_from_slice(&8u16.to_le_bytes());
    res_map.extend_from_slice(&(8 + 4 * ids.len() as u32).to_le_bytes());
    ids.iter().for_each(|i| res_map.extend_from_slice(&i.to_le_bytes()));
    let mut attrs = Vec::new();
    for (i, (_, value)) in attributes.iter().enumerate() {
        let (raw, data_type, data) = match value {
            Ok(s) => (index(s), TYPE_STRING, index(s)),
            Err(n) => (NO_INDEX, TYPE_INT_DEC, *n),
        };
        for v in [NO_INDEX, i as u32, raw] {
            attrs.extend_from_slice(&v.to_le_bytes());
        }
        attrs.extend_from_slice(&8u16.to_le_bytes());
        attrs.push(0);
        attrs.push(data_type);
        attrs.extend_from_slice(&data.to_le_bytes());
    }
    let mut element = Vec::new();
    for v in [0u32, NO_INDEX, NO_INDEX, index("manifest")] {
        element.extend_from_slice(&v.to_le_bytes());
    }
    for v in [20u16, 20, attributes.len() as u16, 0, 0, 0] {
        element.extend_from_slice(&v.to_le_bytes());
    }
    element.extend_from_slice(&attrs);
    let mut start = Vec::new();
    start.extend_from_slice(&0x0102u16.to_le_bytes());
    start.extend_from_slice(&16u16.to_le_bytes());
    start.extend_from_slice(&(8 + element.len() as u32).to_le_bytes());
    start.extend_from_slice(&element);
    let chunks = [string_pool, res_map, start].concat();
    let mut out = Vec::new();
    out.extend_from_slice(&0x0003u16.to_le_bytes());
    out.extend_from_slice(&8u16.to_le_bytes());
    out.extend_from_slice(&(8 + chunks.len() as u32).to_le_bytes());
    out.extend_from_slice(&chunks);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_package_and_version() {
        let m = build_manifest(&[("versionCode", Err(20836)), ("versionName", Ok("2.746.1266")), ("package", Ok("com.roblox.client"))], false);
        let info = read(&m).unwrap();
        assert_eq!(info.package.as_deref(), Some("com.roblox.client"));
        assert_eq!(info.version_code.as_deref(), Some("20836"));
        assert_eq!(info.version_name.as_deref(), Some("2.746.1266"));
    }

    #[test]
    fn stripped_attribute_names_still_resolve_by_resource_id() {
        let m = build_manifest(&[("versionCode", Err(19426)), ("versionName", Ok("2.744.1081")), ("package", Ok("com.roblox.client"))], true);
        let info = read(&m).unwrap();
        assert_eq!(info.version_code.as_deref(), Some("19426"));
        assert_eq!(info.version_name.as_deref(), Some("2.744.1081"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(read(b"PK\x03\x04 not xml").is_err());
        assert!(read(&[3, 0, 8, 0, 0xff, 0xff, 0xff, 0x7f]).is_err());
    }
}
