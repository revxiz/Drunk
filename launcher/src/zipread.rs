//! Reading ZIP archives (APKs and the bundles that carry them), from disk or from the tail of a
//! remote file. Only what Drunk needs: the central directory, stored and deflated entries, Zip64.

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

use flate2::Crc;
use flate2::read::DeflateDecoder;

const EOCD_SIG: u32 = 0x0605_4b50;
const EOCD64_SIG: u32 = 0x0606_4b50;
const EOCD64_LOCATOR_SIG: u32 = 0x0706_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
/// The end of central directory record is 22 bytes plus a comment of at most 65535.
pub const MAX_EOCD_SEARCH: u64 = 22 + 0xffff;

#[derive(Debug)]
pub struct ZipError(pub String);

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ZipError {}

impl From<io::Error> for ZipError {
    fn from(e: io::Error) -> Self {
        ZipError(e.to_string())
    }
}

type Result<T> = std::result::Result<T, ZipError>;

fn err<T>(message: &str) -> Result<T> {
    Err(ZipError(message.into()))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub size: u64,
    pub header_offset: u64,
}

#[derive(Debug)]
pub struct Directory {
    pub entries: Vec<Entry>,
    pub cd_offset: u64,
}

impl Directory {
    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }
}

/// Where the central directory is, found in `tail`, the last bytes of a file that starts at
/// absolute offset `tail_start`: (cd offset, cd size, eocd offset).
pub fn locate_directory(tail: &[u8], tail_start: u64) -> Result<(u64, u64, u64)> {
    if tail.len() < 22 {
        return err("not a zip file");
    }
    let search_from = tail.len().saturating_sub(MAX_EOCD_SEARCH as usize);
    let eocd = (search_from..=tail.len() - 22)
        .rev()
        .find(|&i| u32_at(tail, i) == Some(EOCD_SIG))
        .ok_or_else(|| ZipError("not a zip file".into()))?;
    let mut cd_size = u64::from(u32_at(tail, eocd + 12).unwrap_or(0));
    let mut cd_offset = u64::from(u32_at(tail, eocd + 16).unwrap_or(0));
    if (cd_offset == 0xffff_ffff || cd_size == 0xffff_ffff) && eocd >= 20 && u32_at(tail, eocd - 20) == Some(EOCD64_LOCATOR_SIG) {
        let eocd64 = u64_at(tail, eocd - 20 + 8).unwrap_or(0);
        let rel = eocd64.checked_sub(tail_start).ok_or_else(|| ZipError("zip64 record outside the data read".into()))? as usize;
        if u32_at(tail, rel) != Some(EOCD64_SIG) {
            return err("damaged zip64 record");
        }
        cd_size = u64_at(tail, rel + 40).unwrap_or(0);
        cd_offset = u64_at(tail, rel + 48).unwrap_or(0);
    }
    Ok((cd_offset, cd_size, tail_start + eocd as u64))
}

/// Parse a central directory found in `tail` (see `locate_directory`).
pub fn read_directory(tail: &[u8], tail_start: u64) -> Result<Directory> {
    let (cd_offset, cd_size, _) = locate_directory(tail, tail_start)?;
    let start = cd_offset.checked_sub(tail_start).ok_or_else(|| ZipError("central directory larger than the data read".into()))? as usize;
    let end = start.checked_add(cd_size as usize).filter(|&e| e <= tail.len()).ok_or_else(|| ZipError("damaged central directory".into()))?;
    let cd = &tail[start..end];
    let mut entries = Vec::new();
    let mut pos = 0;
    while pos + 46 <= cd.len() {
        if u32_at(cd, pos) != Some(CENTRAL_SIG) {
            return err("damaged central directory");
        }
        let field = |at| u16_at(cd, pos + at).unwrap_or(0) as usize;
        let (name_len, extra_len, comment_len) = (field(28), field(30), field(32));
        let name_bytes = cd.get(pos + 46..pos + 46 + name_len).ok_or_else(|| ZipError("damaged central directory".into()))?;
        let mut entry = Entry {
            name: String::from_utf8_lossy(name_bytes).into_owned(),
            method: u16_at(cd, pos + 10).unwrap_or(0),
            crc32: u32_at(cd, pos + 16).unwrap_or(0),
            compressed_size: u64::from(u32_at(cd, pos + 20).unwrap_or(0)),
            size: u64::from(u32_at(cd, pos + 24).unwrap_or(0)),
            header_offset: u64::from(u32_at(cd, pos + 42).unwrap_or(0)),
        };
        // Zip64: the extended values appear in this order, only for the fields that overflowed
        let extra = cd.get(pos + 46 + name_len..pos + 46 + name_len + extra_len).unwrap_or(&[]);
        let mut e = 0;
        while e + 4 <= extra.len() {
            let (id, len) = (u16_at(extra, e).unwrap_or(0), u16_at(extra, e + 2).unwrap_or(0) as usize);
            if id == 0x0001 {
                let mut at = e + 4;
                for value in [&mut entry.size, &mut entry.compressed_size, &mut entry.header_offset] {
                    if *value == 0xffff_ffff {
                        if let Some(v) = u64_at(extra, at) {
                            *value = v;
                            at += 8;
                        }
                    }
                }
            }
            e += 4 + len;
        }
        entries.push(entry);
        pos += 46 + name_len + extra_len + comment_len;
    }
    Ok(Directory { entries, cd_offset })
}

/// Bytes after an entry's local header: its (possibly compressed) data starts at the returned offset.
pub fn data_offset_from_local_header(header: &[u8], header_offset: u64) -> Result<u64> {
    if u32_at(header, 0) != Some(LOCAL_SIG) {
        return err("damaged local header");
    }
    let name_len = u64::from(u16_at(header, 26).unwrap_or(0));
    let extra_len = u64::from(u16_at(header, 28).unwrap_or(0));
    Ok(header_offset + 30 + name_len + extra_len)
}

pub struct Archive {
    file: File,
    len: u64,
    pub dir: Directory,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Archive> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let tail_len = len.min(MAX_EOCD_SEARCH);
        let mut tail = vec![0u8; tail_len as usize];
        file.read_exact_at(&mut tail, len - tail_len)?;
        let (cd_offset, cd_size, _) = locate_directory(&tail, len - tail_len)?;
        if cd_offset.checked_add(cd_size).is_none_or(|end| end > len) {
            return err("damaged central directory");
        }
        // read from the directory to the end so the zip64 records are included too
        let mut data = vec![0u8; (len - cd_offset) as usize];
        file.read_exact_at(&mut data, cd_offset)?;
        let dir = read_directory(&data, cd_offset)?;
        Ok(Archive { file, len, dir })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.dir.entries.iter().map(|e| e.name.as_str())
    }

    pub fn data_offset(&self, entry: &Entry) -> Result<u64> {
        let mut header = [0u8; 30];
        self.file.read_exact_at(&mut header, entry.header_offset)?;
        let offset = data_offset_from_local_header(&header, entry.header_offset)?;
        if offset.checked_add(entry.compressed_size).is_none_or(|end| end > self.len) {
            return err("entry runs past the end of the file");
        }
        Ok(offset)
    }

    /// Write an entry's uncompressed contents to `out`, checking its CRC.
    pub fn extract(&self, entry: &Entry, out: &mut impl Write) -> Result<()> {
        let offset = self.data_offset(entry)?;
        let raw = RangeReader { file: &self.file, pos: offset, end: offset + entry.compressed_size };
        let mut crc = Crc::new();
        let mut written = 0u64;
        let mut buf = vec![0u8; 1 << 20];
        let mut copy = |reader: &mut dyn Read| -> Result<()> {
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    return Ok(());
                }
                crc.update(&buf[..n]);
                written += n as u64;
                if written > entry.size {
                    return err("entry is larger than recorded");
                }
                out.write_all(&buf[..n])?;
            }
        };
        match entry.method {
            0 => copy(&mut { raw })?,
            8 => copy(&mut DeflateDecoder::new(raw))?,
            m => return err(&format!("unsupported compression method {m} for {}", entry.name)),
        }
        if written != entry.size || crc.sum() != entry.crc32 {
            return err(&format!("{} is damaged (size or checksum mismatch)", entry.name));
        }
        Ok(())
    }

    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(entry.size.min(1 << 30) as usize);
        self.extract(entry, &mut out)?;
        Ok(out)
    }
}

struct RangeReader<'a> {
    file: &'a File,
    pos: u64,
    end: u64,
}

impl Read for RangeReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min((self.end - self.pos) as usize);
        if n == 0 {
            return Ok(0);
        }
        let n = self.file.read_at(&mut buf[..n], self.pos)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.pos += n as u64;
        Ok(n)
    }
}

/// A minimal ZIP writer for tests: stored or deflated entries, no Zip64.
#[cfg(test)]
pub fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data, deflate) in entries {
        let mut crc = Crc::new();
        crc.update(data);
        let body = if *deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            enc.finish().unwrap()
        } else {
            data.to_vec()
        };
        let method: u16 = if *deflate { 8 } else { 0 };
        let offset = out.len() as u32;
        out.extend_from_slice(&LOCAL_SIG.to_le_bytes());
        out.extend_from_slice(&[20, 0, 0, 0]);
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&crc.sum().to_le_bytes());
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&body);
        central.extend_from_slice(&CENTRAL_SIG.to_le_bytes());
        central.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&[0, 0, 0, 0]);
        central.extend_from_slice(&crc.sum().to_le_bytes());
        central.extend_from_slice(&(body.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stored_and_deflated_entries() {
        let big = vec![7u8; 300_000];
        let zip = build_zip(&[("a.txt", b"hello", false), ("lib/x86_64/libx.so", &big, true)]);
        let dir = crate::fsutil::test_dir("zip-read");
        let path = dir.join("t.zip");
        std::fs::write(&path, &zip).unwrap();
        let archive = Archive::open(&path).unwrap();
        assert_eq!(archive.names().collect::<Vec<_>>(), ["a.txt", "lib/x86_64/libx.so"]);
        assert_eq!(archive.read(archive.dir.find("a.txt").unwrap()).unwrap(), b"hello");
        assert_eq!(archive.read(archive.dir.find("lib/x86_64/libx.so").unwrap()).unwrap(), big);
    }

    #[test]
    fn detects_damage() {
        let mut zip = build_zip(&[("a.txt", b"hello world", false)]);
        let pos = zip.windows(5).position(|w| w == b"hello").unwrap();
        zip[pos] = b'j';
        let dir = crate::fsutil::test_dir("zip-damage");
        let path = dir.join("t.zip");
        std::fs::write(&path, &zip).unwrap();
        let archive = Archive::open(&path).unwrap();
        assert!(archive.read(archive.dir.find("a.txt").unwrap()).is_err());
    }

    #[test]
    fn parses_a_remote_tail() {
        let zip = build_zip(&[("base.apk", &[1u8; 1000], false), ("split_config.x86_64.apk", &[2u8; 500], false)]);
        let tail_start = 600;
        let dir = read_directory(&zip[tail_start..], tail_start as u64).unwrap();
        let split = dir.find("split_config.x86_64.apk").unwrap();
        assert_eq!(split.size, 500);
        let offset = data_offset_from_local_header(&zip[split.header_offset as usize..], split.header_offset).unwrap();
        assert_eq!(&zip[offset as usize..offset as usize + 3], &[2, 2, 2]);
    }

    #[test]
    fn rejects_non_zip() {
        assert!(read_directory(b"definitely not a zip file at all, no", 0).is_err());
    }
}
