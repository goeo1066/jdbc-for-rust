//! Deliberately restricted fixture interpreter. No driver execution is claimed.
use crate::{Error, Result, classfile::ClassFile, invalid};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceEvent {
    pub class: String,
    pub method: String,
    pub offset: usize,
    pub opcode: u8,
}

#[derive(Debug)]
pub struct Execution {
    pub value: i32,
    pub trace: Vec<TraceEvent>,
}

/// Executes only straight-line static `()I` fixtures with no class initializer.
/// The caller must not treat this as JVM class initialization or verification.
pub fn execute_static_int(class: &ClassFile, name: &str) -> Result<Execution> {
    let unsupported = |offset, feature: String| Error::Unsupported {
        class: class.name.clone(),
        method: format!("{name}()I"),
        offset,
        feature,
    };
    if class.methods.iter().any(|m| m.name == "<clinit>") {
        return Err(unsupported(0, "class initialization".into()));
    }
    let method = class
        .methods
        .iter()
        .find(|m| m.name == name && m.descriptor == "()I")
        .ok_or_else(|| invalid(format!("method {}.{name}()I not found", class.name)))?;
    if method.access_flags & 0x0008 == 0 {
        return Err(unsupported(0, "instance method".into()));
    }
    if method.access_flags & (0x0020 | 0x0100) != 0 {
        return Err(unsupported(0, "synchronized/native method".into()));
    }
    let code = method
        .code
        .as_ref()
        .ok_or_else(|| invalid("method has no Code"))?;
    if code.exception_handlers != 0 {
        return Err(unsupported(0, "exception handlers".into()));
    }
    let mut stack: Vec<i32> = Vec::new();
    let mut locals = vec![None; code.max_locals as usize];
    let mut trace = Vec::new();
    let mut pc = 0;
    while pc < code.bytes.len() {
        let offset = pc;
        let opcode = code.bytes[pc];
        pc += 1;
        trace.push(TraceEvent {
            class: class.name.clone(),
            method: format!("{name}()I"),
            offset,
            opcode,
        });
        let mut operand = || -> Result<u8> {
            let b = *code
                .bytes
                .get(pc)
                .ok_or_else(|| invalid(format!("truncated operand at {offset}")))?;
            pc += 1;
            Ok(b)
        };
        match opcode {
            0x00 => {}
            0x02..=0x08 => stack.push(opcode as i32 - 3),
            0x10 => stack.push(operand()? as i8 as i32),
            0x11 => {
                let a = operand()?;
                let b = operand()?;
                stack.push(i16::from_be_bytes([a, b]) as i32);
            }
            0x15 | 0x1a..=0x1d => {
                let index = if opcode == 0x15 {
                    operand()? as usize
                } else {
                    (opcode - 0x1a) as usize
                };
                stack.push(
                    locals
                        .get(index)
                        .copied()
                        .flatten()
                        .ok_or_else(|| invalid(format!("uninitialized/invalid local {index}")))?,
                );
            }
            0x36 | 0x3b..=0x3e => {
                let index = if opcode == 0x36 {
                    operand()? as usize
                } else {
                    (opcode - 0x3b) as usize
                };
                let slot = locals
                    .get_mut(index)
                    .ok_or_else(|| invalid(format!("invalid local {index}")))?;
                *slot = Some(
                    stack
                        .pop()
                        .ok_or_else(|| invalid("operand stack underflow"))?,
                );
            }
            0x60 | 0x64 | 0x68 => {
                let b = stack
                    .pop()
                    .ok_or_else(|| invalid("operand stack underflow"))?;
                let a = stack
                    .pop()
                    .ok_or_else(|| invalid("operand stack underflow"))?;
                stack.push(match opcode {
                    0x60 => a.wrapping_add(b),
                    0x64 => a.wrapping_sub(b),
                    _ => a.wrapping_mul(b),
                });
            }
            0x74 => {
                let a = stack
                    .pop()
                    .ok_or_else(|| invalid("operand stack underflow"))?;
                stack.push(a.wrapping_neg());
            }
            0xac => {
                let value = stack
                    .pop()
                    .ok_or_else(|| invalid("operand stack underflow"))?;
                return Ok(Execution { value, trace });
            }
            _ => return Err(unsupported(offset, format!("opcode 0x{opcode:02x}"))),
        }
        if stack.len() > code.max_stack as usize {
            return Err(invalid(format!("max_stack exceeded at {offset}")));
        }
    }
    Err(invalid("method ended without ireturn"))
}
