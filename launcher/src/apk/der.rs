//! The few pieces of an X.509 certificate Drunk reads: its public key and its subject's name.

/// One DER element: its tag, the whole encoding and the contents.
pub struct Tlv<'a> {
    pub tag: u8,
    pub raw: &'a [u8],
    pub value: &'a [u8],
}

pub fn read_tlv(data: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let tag = *data.first()?;
    let first = *data.get(1)?;
    let (len, header) = if first < 0x80 {
        (first as usize, 2)
    } else {
        let count = (first & 0x7f) as usize;
        if count == 0 || count > 4 {
            return None;
        }
        let mut len = 0usize;
        for &b in data.get(2..2 + count)? {
            len = (len << 8) | b as usize;
        }
        (len, 2 + count)
    };
    let end = header.checked_add(len)?;
    let raw = data.get(..end)?;
    Some((Tlv { tag, raw, value: &raw[header..] }, &data[end..]))
}

fn children(data: &[u8]) -> Vec<Tlv<'_>> {
    let mut out = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        match read_tlv(rest) {
            Some((tlv, next)) => {
                out.push(tlv);
                rest = next;
            }
            None => break,
        }
    }
    out
}

fn tbs_fields(cert: &[u8]) -> Option<Vec<Tlv<'_>>> {
    let (certificate, _) = read_tlv(cert)?;
    let (tbs, _) = read_tlv(certificate.value)?;
    let mut fields = children(tbs.value);
    if fields.first().is_some_and(|f| f.tag == 0xa0) {
        fields.remove(0); // explicit version
    }
    Some(fields)
}

/// The DER SubjectPublicKeyInfo of a certificate.
pub fn subject_public_key_info(cert: &[u8]) -> Option<&[u8]> {
    // serialNumber, signature, issuer, validity, subject, subjectPublicKeyInfo
    tbs_fields(cert)?.get(5).filter(|f| f.tag == 0x30).map(|f| f.raw)
}

/// The subject as "CN=..., OU=..., O=..." for the attribute types people recognise.
pub fn subject_name(cert: &[u8]) -> Option<String> {
    let fields = tbs_fields(cert)?;
    let subject = fields.get(4)?;
    let mut parts = Vec::new();
    for set in children(subject.value) {
        for attribute in children(set.value) {
            let items = children(attribute.value);
            let (Some(oid), Some(value)) = (items.first(), items.get(1)) else { continue };
            let label = match oid.value {
                [0x55, 0x04, 0x03] => "CN",
                [0x55, 0x04, 0x0b] => "OU",
                [0x55, 0x04, 0x0a] => "O",
                [0x55, 0x04, 0x07] => "L",
                [0x55, 0x04, 0x08] => "ST",
                [0x55, 0x04, 0x06] => "C",
                _ => continue,
            };
            parts.push(format!("{label}={}", String::from_utf8_lossy(value.value)));
        }
    }
    Some(parts.join(", "))
}
