//! Structural class parser and symbolic member inventory, not a bytecode verifier.
use crate::{Error, Result, invalid};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemberKind {
    Field,
    Method,
    InterfaceMethod,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MemberRef {
    pub owner: String,
    pub name: String,
    pub descriptor: String,
    pub kind: MemberKind,
}

#[derive(Debug, Clone)]
pub struct Code {
    pub max_stack: u16,
    pub max_locals: u16,
    pub bytes: Vec<u8>,
    pub exception_handlers: u16,
}

#[derive(Debug, Clone)]
pub struct Method {
    pub access_flags: u16,
    pub name: String,
    pub descriptor: String,
    pub code: Option<Code>,
}

#[derive(Debug, Clone)]
pub struct ClassFile {
    pub major_version: u16,
    pub name: String,
    pub super_name: Option<String>,
    pub methods: Vec<Method>,
    pub referenced_classes: BTreeSet<String>,
    pub member_refs: BTreeSet<MemberRef>,
}

#[derive(Clone)]
enum Cp {
    Empty,
    Utf8(Vec<u16>),
    Class(u16),
    NameType(u16, u16),
    Member(u8, u16, u16),
    Other,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| invalid("length overflow"))?;
        let bytes = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| invalid(format!("truncated class at {}", self.pos)))?;
        self.pos = end;
        Ok(bytes)
    }
    fn u1(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u2(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
    fn u4(&mut self) -> Result<u32> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn done(&self) -> Result<()> {
        if self.pos == self.data.len() {
            Ok(())
        } else {
            Err(invalid("trailing class/attribute bytes"))
        }
    }
}

// CONSTANT_Utf8 uses modified UTF-8 and may contain unpaired UTF-16 surrogates.
// Preserve code units; only symbolic identifiers are converted to Rust strings.
fn mutf8(bytes: &[u8]) -> Result<Vec<u16>> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < bytes.len() {
        let a = bytes[p];
        p += 1;
        if (1..=127).contains(&a) {
            out.push(a as u16);
            continue;
        }
        let count = if a & 0xe0 == 0xc0 {
            1
        } else if a & 0xf0 == 0xe0 {
            2
        } else {
            return Err(invalid("invalid modified UTF-8"));
        };
        let mut value = (a & if count == 1 { 0x1f } else { 0x0f }) as u16;
        for _ in 0..count {
            let b = *bytes
                .get(p)
                .ok_or_else(|| invalid("truncated modified UTF-8"))?;
            p += 1;
            if b & 0xc0 != 0x80 {
                return Err(invalid("invalid modified UTF-8 continuation"));
            }
            value = (value << 6) | (b & 63) as u16;
        }
        if (count == 1 && value < 128 && value != 0) || (count == 2 && value < 2048) {
            return Err(invalid("overlong modified UTF-8"));
        }
        out.push(value);
    }
    Ok(out)
}

fn utf(cp: &[Cp], i: u16) -> Result<String> {
    match cp.get(i as usize) {
        Some(Cp::Utf8(s)) => {
            String::from_utf16(s).map_err(|_| invalid("unpaired surrogate in symbolic identifier"))
        }
        _ => Err(invalid(format!("invalid UTF8 index {i}"))),
    }
}
fn class(cp: &[Cp], i: u16) -> Result<String> {
    match cp.get(i as usize) {
        Some(Cp::Class(n)) => utf(cp, *n),
        _ => Err(invalid(format!("invalid class index {i}"))),
    }
}
fn attributes(r: &mut Reader<'_>, cp: &[Cp]) -> Result<()> {
    for _ in 0..r.u2()? {
        let name = r.u2()?;
        utf(cp, name)?;
        let n = r.u4()? as usize;
        r.take(n)?;
    }
    Ok(())
}
fn descriptor_classes(desc: &str, set: &mut BTreeSet<String>) {
    let mut rest = desc;
    while let Some(start) = rest.find('L') {
        rest = &rest[start + 1..];
        if let Some(end) = rest.find(';') {
            set.insert(rest[..end].to_owned());
            rest = &rest[end + 1..];
        } else {
            break;
        }
    }
}

impl ClassFile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader {
            data: bytes,
            pos: 0,
        };
        if r.u4()? != 0xcafebabe {
            return Err(invalid("class magic"));
        }
        let minor = r.u2()?;
        let major = r.u2()?;
        if !(45..=61).contains(&major) || (major >= 56 && minor != 0) {
            return Err(Error::Version { major, minor });
        }
        let count = r.u2()? as usize;
        if count == 0 {
            return Err(invalid("empty constant pool"));
        }
        let mut cp = vec![Cp::Empty; count];
        let mut i = 1;
        while i < count {
            let tag = r.u1()?;
            cp[i] = match tag {
                1 => {
                    let n = r.u2()? as usize;
                    Cp::Utf8(mutf8(r.take(n)?)?)
                }
                7 => Cp::Class(r.u2()?),
                9..=11 => Cp::Member(tag, r.u2()?, r.u2()?),
                12 => Cp::NameType(r.u2()?, r.u2()?),
                3 | 4 => {
                    r.take(4)?;
                    Cp::Other
                }
                5 | 6 => {
                    if i + 1 >= count {
                        return Err(invalid("wide constant at end of pool"));
                    }
                    r.take(8)?;
                    i += 1;
                    Cp::Other
                }
                8 | 16 | 19 | 20 => {
                    r.take(2)?;
                    Cp::Other
                }
                15 => {
                    r.take(3)?;
                    Cp::Other
                }
                17 | 18 => {
                    r.take(4)?;
                    Cp::Other
                }
                _ => return Err(invalid(format!("constant pool tag {tag}"))),
            };
            i += 1;
        }
        r.u2()?;
        let name = class(&cp, r.u2()?)?;
        let parent = r.u2()?;
        let super_name = if parent == 0 {
            None
        } else {
            Some(class(&cp, parent)?)
        };
        let mut referenced_classes = BTreeSet::new();
        let mut member_refs = BTreeSet::new();
        for entry in &cp {
            match entry {
                Cp::Class(n) => {
                    let s = utf(&cp, *n)?;
                    if s.starts_with('[') {
                        descriptor_classes(&s, &mut referenced_classes);
                    } else {
                        referenced_classes.insert(s);
                    }
                }
                Cp::NameType(_, d) => descriptor_classes(&utf(&cp, *d)?, &mut referenced_classes),
                Cp::Member(tag, c, n) => {
                    let (name, descriptor) = match cp.get(*n as usize) {
                        Some(Cp::NameType(a, b)) => (utf(&cp, *a)?, utf(&cp, *b)?),
                        _ => return Err(invalid("invalid name-and-type index")),
                    };
                    member_refs.insert(MemberRef {
                        owner: class(&cp, *c)?,
                        name,
                        descriptor,
                        kind: match tag {
                            9 => MemberKind::Field,
                            10 => MemberKind::Method,
                            _ => MemberKind::InterfaceMethod,
                        },
                    });
                }
                _ => {}
            }
        }
        for _ in 0..r.u2()? {
            class(&cp, r.u2()?)?;
        }
        for _ in 0..r.u2()? {
            r.u2()?;
            utf(&cp, r.u2()?)?;
            descriptor_classes(&utf(&cp, r.u2()?)?, &mut referenced_classes);
            attributes(&mut r, &cp)?;
        }
        let mut methods = Vec::new();
        for _ in 0..r.u2()? {
            let access_flags = r.u2()?;
            let name = utf(&cp, r.u2()?)?;
            let descriptor = utf(&cp, r.u2()?)?;
            descriptor_classes(&descriptor, &mut referenced_classes);
            let mut code = None;
            for _ in 0..r.u2()? {
                let attr = utf(&cp, r.u2()?)?;
                let n = r.u4()? as usize;
                let data = r.take(n)?;
                if attr == "Code" {
                    if code.is_some() {
                        return Err(invalid("duplicate Code attribute"));
                    }
                    let mut c = Reader { data, pos: 0 };
                    let max_stack = c.u2()?;
                    let max_locals = c.u2()?;
                    let len = c.u4()? as usize;
                    if len == 0 || len > 65535 {
                        return Err(invalid("invalid code length"));
                    }
                    let bytes = c.take(len)?.to_vec();
                    let exception_handlers = c.u2()?;
                    c.take(exception_handlers as usize * 8)?;
                    attributes(&mut c, &cp)?;
                    c.done()?;
                    code = Some(Code {
                        max_stack,
                        max_locals,
                        bytes,
                        exception_handlers,
                    });
                }
            }
            methods.push(Method {
                access_flags,
                name,
                descriptor,
                code,
            });
        }
        attributes(&mut r, &cp)?;
        r.done()?;
        Ok(Self {
            major_version: major,
            name,
            super_name,
            methods,
            referenced_classes,
            member_refs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::mutf8;

    #[test]
    fn modified_utf8_preserves_java_code_units() {
        assert_eq!(mutf8(&[0xc0, 0x80]).unwrap(), vec![0]);
        assert_eq!(
            mutf8(&[0xed, 0xa0, 0xbd, 0xed, 0xb8, 0x80]).unwrap(),
            vec![0xd83d, 0xde00]
        );
        assert_eq!(mutf8(&[0xed, 0xa0, 0x80]).unwrap(), vec![0xd800]);
        for bytes in [&[0][..], &[0xc1, 0x81], &[0xf0, 0x9f, 0x98, 0x80], &[0xc0]] {
            assert!(mutf8(bytes).is_err());
        }
    }
}
