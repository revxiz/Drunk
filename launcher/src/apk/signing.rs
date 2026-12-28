//! APK Signature Scheme v2/v3/v3.1 verification.
//!
//! Only full verification counts: the signature over the signed data must check out with the
//! signer's key, the key must be the one in the signer's certificate, and the content digest must
//! match the file, so a modified APK is rejected even if it carries a copy of the right certificate.

use std::fmt;
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::path::Path;

use p256::ecdsa::signature::hazmat::PrehashVerifier;
use rsa::pkcs8::DecodePublicKey;
use rsa::signature::Verifier;
use sha2::{Digest, Sha256, Sha512};

use super::der;
use crate::zipread::{self, MAX_EOCD_SEARCH};

const V2_ID: u32 = 0x7109_871a;
const V3_ID: u32 = 0xf053_68c0;
const V31_ID: u32 = 0x1b93_ad61;
const MAGIC: &[u8; 16] = b"APK Sig Block 42";
const CHUNK: u64 = 1 << 20;

#[derive(Debug)]
pub struct VerificationError(pub String);

impl fmt::Display for VerificationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VerificationError {}

type Result<T> = std::result::Result<T, VerificationError>;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(VerificationError(message.into()))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hash {
    Sha256,
    Sha512,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Pss,
    Pkcs1,
    Ecdsa,
}

fn algorithm(id: u32) -> Option<(Hash, Kind)> {
    Some(match id {
        0x0101 => (Hash::Sha256, Kind::Pss),
        0x0102 => (Hash::Sha512, Kind::Pss),
        0x0103 => (Hash::Sha256, Kind::Pkcs1),
        0x0104 => (Hash::Sha512, Kind::Pkcs1),
        0x0201 => (Hash::Sha256, Kind::Ecdsa),
        0x0202 => (Hash::Sha512, Kind::Ecdsa),
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signer {
    pub scheme: &'static str,
    /// SHA-256 of the signing certificate, lowercase hex.
    pub cert_sha256: String,
    pub subject: String,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A u32 length-prefixed slice at the front of `buf`, and what follows it.
fn lp(buf: &[u8]) -> Result<(&[u8], &[u8])> {
    let Some(len) = buf.get(..4) else { return fail("truncated signature block") };
    let len = u32::from_le_bytes(len.try_into().unwrap()) as usize;
    match buf.get(4..4 + len) {
        Some(item) => Ok((item, &buf[4 + len..])),
        None => fail("length prefix overruns the signature block"),
    }
}

fn lp_seq(mut buf: &[u8]) -> Result<Vec<&[u8]>> {
    let mut out = Vec::new();
    while !buf.is_empty() {
        let (item, rest) = lp(buf)?;
        out.push(item);
        buf = rest;
    }
    Ok(out)
}

fn u32_le(buf: &[u8]) -> Result<u32> {
    match buf.get(..4) {
        Some(b) => Ok(u32::from_le_bytes(b.try_into().unwrap())),
        None => fail("truncated signature block"),
    }
}

/// The ID-value pairs of the APK signing block that ends where the central directory starts.
/// `data` holds the file's bytes from `data_start` up to `cd_offset`. Returns (block start, pairs).
fn signing_block(data: &[u8], data_start: u64, cd_offset: u64) -> Result<(u64, Vec<(u32, &[u8])>)> {
    let end = cd_offset.checked_sub(data_start).map(|e| e as usize).filter(|&e| e >= 24 && e <= data.len());
    let Some(end) = end else { return fail("no APK signing block") };
    if &data[end - 16..end] != MAGIC {
        return fail("no APK signing block");
    }
    let size = u64::from_le_bytes(data[end - 24..end - 16].try_into().unwrap());
    let start = cd_offset.checked_sub(size.saturating_add(8));
    let Some(start) = start.filter(|&s| s >= data_start) else { return fail("signing block extends past the data read") };
    let rel = (start - data_start) as usize;
    if u64::from_le_bytes(data[rel..rel + 8].try_into().unwrap()) != size {
        return fail("corrupt APK signing block");
    }
    let mut pairs = Vec::new();
    let mut pos = rel + 8;
    while pos + 12 <= end - 24 {
        let len = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap()) as usize;
        if len < 4 || pos + 8 + len > end - 24 {
            return fail("corrupt APK signing block");
        }
        let id = u32::from_le_bytes(data[pos + 8..pos + 12].try_into().unwrap());
        pairs.push((id, &data[pos + 12..pos + 8 + len]));
        pos += 8 + len;
    }
    Ok((start, pairs))
}

/// Android checks the newest scheme first.
fn preferred_scheme<'a>(pairs: &[(u32, &'a [u8])]) -> Option<(u32, &'a [u8])> {
    [V31_ID, V3_ID, V2_ID].into_iter().find_map(|id| pairs.iter().find(|(pid, _)| *pid == id).copied())
}

fn scheme_name(id: u32) -> &'static str {
    match id {
        V31_ID => "v3.1",
        V3_ID => "v3",
        _ => "v2",
    }
}

fn check_signature(public_key: &[u8], hash: Hash, kind: Kind, signature: &[u8], message: &[u8]) -> Result<()> {
    let bad = |e: &dyn fmt::Display| VerificationError(format!("bad signature: {e}"));
    match kind {
        Kind::Pkcs1 | Kind::Pss => {
            let key = rsa::RsaPublicKey::from_public_key_der(public_key).map_err(|e| bad(&e))?;
            let sig_pkcs1 = || rsa::pkcs1v15::Signature::try_from(signature).map_err(|e| bad(&e));
            let sig_pss = || rsa::pss::Signature::try_from(signature).map_err(|e| bad(&e));
            match (kind, hash) {
                (Kind::Pkcs1, Hash::Sha256) => rsa::pkcs1v15::VerifyingKey::<Sha256>::new(key).verify(message, &sig_pkcs1()?),
                (Kind::Pkcs1, Hash::Sha512) => rsa::pkcs1v15::VerifyingKey::<Sha512>::new(key).verify(message, &sig_pkcs1()?),
                (_, Hash::Sha256) => rsa::pss::VerifyingKey::<Sha256>::new(key).verify(message, &sig_pss()?),
                (_, Hash::Sha512) => rsa::pss::VerifyingKey::<Sha512>::new(key).verify(message, &sig_pss()?),
            }
            .map_err(|e| bad(&e))
        }
        Kind::Ecdsa => {
            let digest = match hash {
                Hash::Sha256 => Sha256::digest(message).to_vec(),
                Hash::Sha512 => Sha512::digest(message).to_vec(),
            };
            if let Ok(key) = p256::ecdsa::VerifyingKey::from_public_key_der(public_key) {
                let sig = p256::ecdsa::Signature::from_der(signature).map_err(|e| bad(&e))?;
                return key.verify_prehash(&digest, &sig).map_err(|e| bad(&e));
            }
            if let Ok(key) = p384::ecdsa::VerifyingKey::from_public_key_der(public_key) {
                let sig = p384::ecdsa::Signature::from_der(signature).map_err(|e| bad(&e))?;
                return key.verify_prehash(&digest, &sig).map_err(|e| bad(&e));
            }
            fail("unsupported elliptic curve")
        }
    }
}

fn chunk_digest(hash: Hash, chunk: &[u8]) -> Vec<u8> {
    let prefix = [&[0xa5u8][..], &(chunk.len() as u32).to_le_bytes()];
    match hash {
        Hash::Sha256 => Sha256::new().chain_update(prefix[0]).chain_update(prefix[1]).chain_update(chunk).finalize().to_vec(),
        Hash::Sha512 => Sha512::new().chain_update(prefix[0]).chain_update(prefix[1]).chain_update(chunk).finalize().to_vec(),
    }
}

/// The scheme's content digest: 1 MiB chunks of the entries, the central directory and the end
/// record (its central directory offset pointing at the signing block instead), hashed in
/// parallel since the chunks are independent.
fn content_digest(file: &File, block_start: u64, cd_offset: u64, eocd_offset: u64, file_len: u64, hash: Hash) -> Result<Vec<u8>> {
    let mut eocd = vec![0u8; (file_len - eocd_offset) as usize];
    file.read_exact_at(&mut eocd, eocd_offset).map_err(|e| VerificationError(e.to_string()))?;
    if eocd.len() < 20 {
        return fail("damaged end of central directory");
    }
    eocd[16..20].copy_from_slice(&(block_start as u32).to_le_bytes());

    enum Source {
        File(u64, u64),
        Eocd(usize, usize),
    }
    let mut chunks = Vec::new();
    for (start, end) in [(0, block_start), (cd_offset, eocd_offset)] {
        let mut at = start;
        while at < end {
            let len = CHUNK.min(end - at);
            chunks.push(Source::File(at, len));
            at += len;
        }
    }
    let mut at = 0;
    while at < eocd.len() {
        let len = (CHUNK as usize).min(eocd.len() - at);
        chunks.push(Source::Eocd(at, len));
        at += len;
    }

    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8);
    let per_thread = chunks.len().div_ceil(threads).max(1);
    let mut digests: Vec<Vec<u8>> = Vec::with_capacity(chunks.len());
    std::thread::scope(|scope| -> Result<()> {
        let workers: Vec<_> = chunks
            .chunks(per_thread)
            .map(|group| {
                let eocd = &eocd;
                scope.spawn(move || -> Result<Vec<Vec<u8>>> {
                    let mut buf = vec![0u8; CHUNK as usize];
                    group
                        .iter()
                        .map(|source| match *source {
                            Source::File(offset, len) => {
                                let buf = &mut buf[..len as usize];
                                file.read_exact_at(buf, offset).map_err(|e| VerificationError(e.to_string()))?;
                                Ok(chunk_digest(hash, buf))
                            }
                            Source::Eocd(offset, len) => Ok(chunk_digest(hash, &eocd[offset..offset + len])),
                        })
                        .collect()
                })
            })
            .collect();
        for worker in workers {
            digests.extend(worker.join().map_err(|_| VerificationError("digest thread failed".into()))??);
        }
        Ok(())
    })?;

    let count = (digests.len() as u32).to_le_bytes();
    Ok(match hash {
        Hash::Sha256 => {
            let mut h = Sha256::new().chain_update([0x5a]).chain_update(count);
            digests.iter().for_each(|d| h.update(d));
            h.finalize().to_vec()
        }
        Hash::Sha512 => {
            let mut h = Sha512::new().chain_update([0x5a]).chain_update(count);
            digests.iter().for_each(|d| h.update(d));
            h.finalize().to_vec()
        }
    })
}

/// Fully verify an APK file. Returns its signers.
pub fn verify(path: &Path) -> Result<Vec<Signer>> {
    let file = File::open(path).map_err(|e| VerificationError(format!("can't read {}: {e}", path.display())))?;
    let len = file.metadata().map_err(|e| VerificationError(e.to_string()))?.len();
    let tail_len = len.min(MAX_EOCD_SEARCH);
    let mut tail = vec![0u8; tail_len as usize];
    file.read_exact_at(&mut tail, len - tail_len).map_err(|e| VerificationError(e.to_string()))?;
    let (cd_offset, _, eocd_offset) = zipread::locate_directory(&tail, len - tail_len).map_err(|e| VerificationError(e.0))?;

    // the signing block sits right before the central directory; read its footer, then all of it
    if cd_offset < 32 || cd_offset > len {
        return fail("no APK signing block");
    }
    let mut footer = [0u8; 24];
    file.read_exact_at(&mut footer, cd_offset - 24).map_err(|e| VerificationError(e.to_string()))?;
    if &footer[8..] != MAGIC {
        return fail("no APK signing block");
    }
    let size = u64::from_le_bytes(footer[..8].try_into().unwrap());
    if size > 64 << 20 || size + 8 > cd_offset {
        return fail("corrupt APK signing block");
    }
    let block_start = cd_offset - size - 8;
    let mut block = vec![0u8; (size + 8) as usize];
    file.read_exact_at(&mut block, block_start).map_err(|e| VerificationError(e.to_string()))?;
    let (block_start, pairs) = signing_block(&block, block_start, cd_offset)?;
    let Some((scheme_id, scheme)) = preferred_scheme(&pairs) else { return fail("no v2/v3 signature") };
    let v3 = scheme_id != V2_ID;

    let mut computed: Vec<(Hash, Vec<u8>)> = Vec::new();
    let mut signers = Vec::new();
    let (signer_list, _) = lp(scheme)?;
    for signer in lp_seq(signer_list)? {
        let (signed_data, mut rest) = lp(signer)?;
        if v3 {
            rest = rest.get(8..).ok_or_else(|| VerificationError("truncated signer".into()))?; // min/max sdk
        }
        let (signatures, rest) = lp(rest)?;
        let (public_key, _) = lp(rest)?;
        let (digests_raw, rest) = lp(signed_data)?;
        let (certs_raw, _) = lp(rest)?;
        let mut digests = Vec::new();
        for d in lp_seq(digests_raw)? {
            digests.push((u32_le(d)?, lp(&d[4..])?.0));
        }
        let certs = lp_seq(certs_raw)?;
        let Some(cert) = certs.first() else { return fail("signer has no certificate") };
        if der::subject_public_key_info(cert) != Some(public_key) {
            return fail("signer key does not match its certificate");
        }

        let mut verified = false;
        for sig in lp_seq(signatures)? {
            let id = u32_le(sig)?;
            let Some((hash, kind)) = algorithm(id) else { continue };
            check_signature(public_key, hash, kind, lp(&sig[4..])?.0, signed_data)?;
            let expected = digests.iter().find(|(d, _)| *d == id).map(|(_, v)| *v);
            let actual = match computed.iter().find(|(h, _)| *h == hash) {
                Some((_, digest)) => digest.clone(),
                None => {
                    let digest = content_digest(&file, block_start, cd_offset, eocd_offset, len, hash)?;
                    computed.push((hash, digest.clone()));
                    digest
                }
            };
            if expected != Some(actual.as_slice()) {
                return fail("contents do not match the signature (the file was modified)");
            }
            verified = true;
            break;
        }
        if !verified {
            return fail("no supported signature algorithm");
        }
        signers.push(Signer {
            scheme: scheme_name(scheme_id),
            cert_sha256: hex(&Sha256::digest(cert)),
            subject: der::subject_name(cert).unwrap_or_default(),
        });
    }
    if signers.is_empty() {
        return fail("the APK has no signers");
    }
    Ok(signers)
}

/// Fail unless every signer of the APK is the certificate with SHA-256 `cert_sha256`.
pub fn require_signer(path: &Path, cert_sha256: &str) -> Result<Vec<Signer>> {
    let signers = verify(path)?;
    if signers.iter().any(|s| s.cert_sha256 != cert_sha256) {
        return fail("not signed by the expected developer");
    }
    Ok(signers)
}

/// SHA-256 of the certificate an APK names as its signer, from the signing block that ends at
/// `cd_offset`, with `data` holding the file from `data_start` (usually just the end of a remote
/// file). Proves nothing: it lets a download be skipped when the signer is wrong anyway.
pub fn claimed_signer(data: &[u8], data_start: u64, cd_offset: u64) -> Result<String> {
    let (_, pairs) = signing_block(data, data_start, cd_offset)?;
    let Some((_, scheme)) = preferred_scheme(&pairs) else { return fail("no v2/v3 signature") };
    let (signers, _) = lp(scheme)?;
    let (signer, _) = lp(signers)?;
    let (signed_data, _) = lp(signer)?;
    let (_, rest) = lp(signed_data)?;
    let (certs, _) = lp(rest)?;
    let (cert, _) = lp(certs)?;
    Ok(hex(&Sha256::digest(cert)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lp_bytes(data: &[u8]) -> Vec<u8> {
        let mut out = (data.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(data);
        out
    }

    /// A signing block whose schemes each name one certificate, followed by a fake central directory.
    fn signing_block_with(schemes: &[(u32, &[u8])]) -> (Vec<u8>, u64) {
        let mut pairs = Vec::new();
        for (id, cert) in schemes {
            let signed_data = [lp_bytes(&[]), lp_bytes(&lp_bytes(cert))].concat();
            let signer = [lp_bytes(&signed_data), vec![0; 8], lp_bytes(&[]), lp_bytes(&[])].concat();
            let value = lp_bytes(&lp_bytes(&signer));
            pairs.extend_from_slice(&((value.len() + 4) as u64).to_le_bytes());
            pairs.extend_from_slice(&id.to_le_bytes());
            pairs.extend_from_slice(&value);
        }
        let size = (pairs.len() + 8 + 16) as u64;
        let mut file = b"local entries...".to_vec();
        file.extend_from_slice(&size.to_le_bytes());
        file.extend_from_slice(&pairs);
        file.extend_from_slice(&size.to_le_bytes());
        file.extend_from_slice(MAGIC);
        let cd_offset = file.len() as u64;
        file.extend_from_slice(b"central directory");
        (file, cd_offset)
    }

    #[test]
    fn claimed_signer_reads_the_certificate_from_the_tail() {
        let (file, cd_offset) = signing_block_with(&[(V2_ID, b"cert-v2")]);
        let tail_start = 5;
        assert_eq!(claimed_signer(&file[tail_start..], tail_start as u64, cd_offset).unwrap(), hex(&Sha256::digest(b"cert-v2")));
    }

    #[test]
    fn newest_scheme_wins_like_android() {
        let (file, cd) = signing_block_with(&[(V2_ID, b"original"), (V3_ID, b"original-v3"), (V31_ID, b"rotated")]);
        assert_eq!(claimed_signer(&file, 0, cd).unwrap(), hex(&Sha256::digest(b"rotated")));
        let (file, cd) = signing_block_with(&[(V2_ID, b"original"), (V3_ID, b"original-v3")]);
        assert_eq!(claimed_signer(&file, 0, cd).unwrap(), hex(&Sha256::digest(b"original-v3")));
    }

    #[test]
    fn missing_or_damaged_signing_block() {
        let (mut file, cd) = signing_block_with(&[(V2_ID, b"x")]);
        assert!(claimed_signer(&file, 0, cd - 1).is_err());
        let magic_at = cd as usize - 16;
        file[magic_at] ^= 1;
        assert!(claimed_signer(&file, 0, cd).is_err());
        assert!(claimed_signer(b"short", 0, 5).is_err());
    }

    /// DRUNK_TEST_APKS="a.apk:b.apk" cargo test -- --ignored real_apks
    #[test]
    #[ignore]
    fn real_apks() {
        let paths = std::env::var("DRUNK_TEST_APKS").expect("DRUNK_TEST_APKS");
        for path in paths.split(':') {
            let started = std::time::Instant::now();
            let signers = require_signer(Path::new(path), crate::apk::ROBLOX_CERT_SHA256).unwrap();
            eprintln!("{path}: {signers:?} in {:?}", started.elapsed());
            let tampered = std::env::temp_dir().join(format!("drunk-tampered-{}.apk", std::process::id()));
            std::fs::copy(path, &tampered).unwrap();
            let file = std::fs::OpenOptions::new().read(true).write(true).open(&tampered).unwrap();
            let mut byte = [0u8; 1];
            file.read_exact_at(&mut byte, 4096).unwrap();
            byte[0] ^= 1;
            file.write_all_at(&byte, 4096).unwrap();
            let err = verify(&tampered).unwrap_err();
            eprintln!("tampered copy: {err}");
            assert!(err.0.contains("modified"));
            std::fs::remove_file(&tampered).unwrap();
        }
    }
}
