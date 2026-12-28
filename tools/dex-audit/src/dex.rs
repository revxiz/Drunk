//! Just enough of the dex format to list classes, their members, and what their code references.

use std::fmt;

pub const NO_INDEX: u32 = 0xffff_ffff;

#[derive(Debug)]
pub struct DexError(pub String);

impl fmt::Display for DexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DexError {}

type Result<T> = std::result::Result<T, DexError>;

pub struct Proto {
    pub ret: u32,
    pub params: Vec<u32>,
}

pub struct MemberId {
    pub class: u32,
    /// The proto index for a method, the type index for a field.
    pub sig: u32,
    pub name: u32,
}

pub struct ClassDef {
    pub class: u32,
    pub superclass: u32,
    pub interfaces: Vec<u32>,
    pub fields: Vec<u32>,
    pub methods: Vec<EncodedMethod>,
}

pub struct EncodedMethod {
    pub method: u32,
    pub code_off: u32,
}

/// One reference made by code: the instruction family decides which table `index` points into.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CodeRef {
    Method(u32),
    Field(u32),
    Type(u32),
}

pub struct Dex {
    data: Vec<u8>,
    pub strings: Vec<String>,
    pub types: Vec<u32>,
    pub protos: Vec<Proto>,
    pub fields: Vec<MemberId>,
    pub methods: Vec<MemberId>,
    pub classes: Vec<ClassDef>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn at(data: &'a [u8], pos: usize) -> Self {
        Reader { data, pos }
    }

    fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).filter(|&end| end <= self.data.len());
        let end = end.ok_or_else(|| DexError(format!("read past the end at {:#x}", self.pos)))?;
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn uleb128(&mut self) -> Result<u32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = self.bytes(1)?[0];
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DexError(format!("bad uleb128 at {:#x}", self.pos)))
    }
}

fn table(data: &[u8], header_pos: usize) -> Result<(usize, usize)> {
    let mut r = Reader::at(data, header_pos);
    Ok((r.u32()? as usize, r.u32()? as usize))
}

fn type_list(data: &[u8], off: u32) -> Result<Vec<u32>> {
    if off == 0 {
        return Ok(Vec::new());
    }
    let mut r = Reader::at(data, off as usize);
    let n = r.u32()?;
    (0..n).map(|_| r.u16().map(u32::from)).collect()
}

impl Dex {
    pub fn parse(data: Vec<u8>) -> Result<Dex> {
        if data.len() < 0x70 || &data[..4] != b"dex\n" {
            return Err(DexError("not a dex file".into()));
        }
        let d = &data[..];

        let (n, off) = table(d, 0x38)?;
        let mut strings = Vec::with_capacity(n);
        for i in 0..n {
            let string_off = Reader::at(d, off + i * 4).u32()? as usize;
            let mut r = Reader::at(d, string_off);
            r.uleb128()?; // length in UTF-16 units
            let start = r.pos;
            let len = d[start..].iter().position(|&b| b == 0).ok_or_else(|| DexError("unterminated string".into()))?;
            strings.push(String::from_utf8_lossy(&d[start..start + len]).into_owned());
        }

        let (n, off) = table(d, 0x40)?;
        let mut r = Reader::at(d, off);
        let types = (0..n).map(|_| r.u32()).collect::<Result<Vec<_>>>()?;

        let (n, off) = table(d, 0x48)?;
        let mut protos = Vec::with_capacity(n);
        for i in 0..n {
            let mut r = Reader::at(d, off + i * 12);
            let _shorty = r.u32()?;
            let ret = r.u32()?;
            let params = type_list(d, r.u32()?)?;
            protos.push(Proto { ret, params });
        }

        let member_ids = |header_pos| -> Result<Vec<MemberId>> {
            let (n, off) = table(d, header_pos)?;
            let mut r = Reader::at(d, off);
            (0..n)
                .map(|_| {
                    Ok(MemberId { class: u32::from(r.u16()?), sig: u32::from(r.u16()?), name: r.u32()? })
                })
                .collect()
        };
        let fields = member_ids(0x50)?;
        let methods = member_ids(0x58)?;

        let (n, off) = table(d, 0x60)?;
        let mut classes = Vec::with_capacity(n);
        for i in 0..n {
            let mut r = Reader::at(d, off + i * 32);
            let class = r.u32()?;
            let _access = r.u32()?;
            let superclass = r.u32()?;
            let interfaces = type_list(d, r.u32()?)?;
            let _source = r.u32()?;
            let _annotations = r.u32()?;
            let class_data = r.u32()?;
            let mut def = ClassDef { class, superclass, interfaces, fields: Vec::new(), methods: Vec::new() };
            if class_data != 0 {
                let mut r = Reader::at(d, class_data as usize);
                let counts = [r.uleb128()?, r.uleb128()?, r.uleb128()?, r.uleb128()?];
                for &count in &counts[..2] {
                    let mut index = 0;
                    for _ in 0..count {
                        index += r.uleb128()?;
                        r.uleb128()?; // access flags
                        def.fields.push(index);
                    }
                }
                for &count in &counts[2..] {
                    let mut index = 0;
                    for _ in 0..count {
                        index += r.uleb128()?;
                        r.uleb128()?; // access flags
                        let code_off = r.uleb128()?;
                        def.methods.push(EncodedMethod { method: index, code_off });
                    }
                }
            }
            classes.push(def);
        }

        Ok(Dex { data, strings, types, protos, fields, methods, classes })
    }

    pub fn type_name(&self, index: u32) -> &str {
        &self.strings[self.types[index as usize] as usize]
    }

    pub fn proto_descriptor(&self, index: u32) -> String {
        let proto = &self.protos[index as usize];
        let mut out = String::from("(");
        for &p in &proto.params {
            out.push_str(self.type_name(p));
        }
        out.push(')');
        out.push_str(self.type_name(proto.ret));
        out
    }

    /// (class, name, signature) of a method id; the signature is the proto descriptor.
    pub fn method(&self, index: u32) -> (&str, &str, String) {
        let m = &self.methods[index as usize];
        (self.type_name(m.class), &self.strings[m.name as usize], self.proto_descriptor(m.sig))
    }

    /// (class, name, type) of a field id.
    pub fn field(&self, index: u32) -> (&str, &str, &str) {
        let f = &self.fields[index as usize];
        (self.type_name(f.class), &self.strings[f.name as usize], self.type_name(f.sig))
    }

    /// Every method, field and type a method body refers to.
    pub fn code_refs(&self, code_off: u32, out: &mut Vec<CodeRef>) -> Result<()> {
        let mut r = Reader::at(&self.data, code_off as usize);
        r.bytes(8)?; // registers, ins, outs, tries
        r.u32()?; // debug info
        let units = r.u32()? as usize;
        let insns = r.bytes(units * 2)?;
        let unit = |i: usize| u16::from_le_bytes([insns[i * 2], insns[i * 2 + 1]]);
        let mut i = 0;
        while i < units {
            let word = unit(i);
            let op = (word & 0xff) as u8;
            let size = match (op, word) {
                (0x00, 0x0100) => 4 + usize::from(unit(i + 1)) * 2,
                (0x00, 0x0200) => 2 + usize::from(unit(i + 1)) * 4,
                (0x00, 0x0300) => {
                    let width = usize::from(unit(i + 1));
                    let count = usize::from(unit(i + 2)) | (usize::from(unit(i + 3)) << 16);
                    4 + (count * width).div_ceil(2)
                }
                _ => instruction_units(op),
            };
            if i + size > units {
                break;
            }
            match op {
                0x6e..=0x72 | 0x74..=0x78 | 0xfa | 0xfb => out.push(CodeRef::Method(u32::from(unit(i + 1)))),
                0x52..=0x6d => out.push(CodeRef::Field(u32::from(unit(i + 1)))),
                0x1c | 0x1f | 0x20 | 0x22 | 0x23 | 0x24 | 0x25 => out.push(CodeRef::Type(u32::from(unit(i + 1)))),
                _ => {}
            }
            i += size;
        }
        Ok(())
    }
}

/// Length in 16-bit code units of each instruction format (the payload pseudo-ops are handled by the caller).
fn instruction_units(op: u8) -> usize {
    match op {
        0x00 | 0x01 | 0x04 | 0x07 | 0x0a..=0x12 | 0x1d | 0x1e | 0x21 | 0x27 | 0x28 => 1,
        0x3e..=0x43 | 0x73 | 0x79 | 0x7a | 0x7b..=0x8f | 0xb0..=0xcf | 0xe3..=0xf9 => 1,
        0x02 | 0x05 | 0x08 | 0x13 | 0x15 | 0x16 | 0x19 | 0x1a | 0x1c | 0x1f | 0x20 | 0x22 | 0x23 => 2,
        0x29 | 0x2d..=0x3d | 0x44..=0x6d | 0x90..=0xaf | 0xd0..=0xe2 | 0xfe | 0xff => 2,
        0x03 | 0x06 | 0x09 | 0x14 | 0x17 | 0x1b | 0x24..=0x26 | 0x2a..=0x2c | 0x6e..=0x72 | 0x74..=0x78 => 3,
        0xfc | 0xfd => 3,
        0xfa | 0xfb => 4,
        0x18 => 5,
    }
}
