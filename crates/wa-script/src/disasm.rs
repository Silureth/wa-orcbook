//! Instruction decoding and a readable listing. Encoding and semantics:
//! `docs/script-vm.md` (Script.dll interpreter at 0x10001BA0).
//!
//! ```text
//! u8 opcode        bit 0x80 = debugger breakpoint
//! u8 type << 4 | n  n = operand count
//! n × { u8 kind, u32 value }
//! ```

use std::fmt::Write as _;

use crate::{DebugInfo, Error, Result, Script};

/// Operand addressing kind (see the VM docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Immediate,
    Variable,
    Indirect,
    AddressOf,
    StringElement,
    Other(u8),
}

impl From<u8> for Kind {
    fn from(v: u8) -> Self {
        match v {
            1 => Kind::Immediate,
            2 => Kind::Variable,
            3 => Kind::Indirect,
            4 => Kind::AddressOf,
            5 => Kind::StringElement,
            n => Kind::Other(n),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operand {
    pub kind: Kind,
    pub value: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    pub offset: usize,
    pub opcode: u8,
    pub breakpoint: bool,
    /// Operand data type: 1 u8, 2 i32, 3 f32, 5 i16, 8 string.
    pub ty: u8,
    pub operands: Vec<Operand>,
}

/// Opcodes handled by the interpreter's main switch, whatever the type.
pub fn is_untyped(opcode: u8) -> bool {
    matches!(opcode, 0x00 | 0x0C..=0x0F | 0x11..=0x13 | 0x20 | 0x42 | 0x43 | 0x50..=0x52 | 0x70..=0x7A)
}

impl Instruction {
    pub fn decode(code: &[u8], offset: usize) -> Result<Instruction> {
        let head = code.get(offset..offset + 2).ok_or(Error::BadInstruction(offset))?;
        let n = (head[1] & 0x0F) as usize;
        let body = code.get(offset + 2..offset + 2 + 5 * n).ok_or(Error::BadInstruction(offset))?;
        let operands = body
            .as_chunks::<5>()
            .0
            .iter()
            .map(|o| Operand { kind: o[0].into(), value: u32::from_le_bytes([o[1], o[2], o[3], o[4]]) })
            .collect();
        Ok(Instruction { offset, opcode: head[0] & 0x7F, breakpoint: head[0] & 0x80 != 0, ty: head[1] >> 4, operands })
    }

    pub fn len(&self) -> usize {
        2 + 5 * self.operands.len()
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    pub fn next(&self) -> usize {
        self.offset + self.len()
    }

    /// Target of a jump with an immediate offset.
    pub fn jump_target(&self) -> Option<usize> {
        match (self.opcode, self.operands.first()) {
            (0x50..=0x52, Some(Operand { kind: Kind::Immediate, value })) => {
                Some((self.next() as i64 + *value as i32 as i64) as usize)
            }
            _ => None,
        }
    }

    pub fn mnemonic(&self) -> &'static str {
        let typed = match (self.ty, self.opcode) {
            (8, 0x60) => Some("salloc"),
            (8, 0x61) => Some("sfree"),
            (_, 0x62) => Some("sdata"),
            (8, 0x63) => Some("sload"),
            _ => None,
        };
        if let Some(m) = typed {
            return m;
        }
        match self.opcode {
            0x00 => "nop",
            0x01 => "inc",
            0x02 => "dec",
            0x03 => "mov",
            0x04 => "add",
            0x05 => "sub",
            0x06 => "mul",
            0x07 => "div",
            0x08 => "mod",
            0x09 => "abs",
            0x0A => "sign",
            0x0B => "neg",
            0x0C => "land",
            0x0D => "lor",
            0x0E => "lxor",
            0x0F => "lnot",
            0x10 => "sqrt",
            0x11 => "rand",
            0x12 => "run",
            0x13 => "call",
            0x14 => "gt",
            0x15 => "ge",
            0x16 => "lt",
            0x17 => "le",
            0x18 => "eq",
            0x19 => "ne",
            0x20 => "ret",
            0x21 => "elem",
            0x22 => "not",
            0x23 => "and",
            0x24 => "or",
            0x25 => "xor",
            0x26 => "shl",
            0x27 => "shr",
            0x30 => "to_i32",
            0x31 => "to_f32",
            0x32 => "to_u8",
            0x33 => "to_u16",
            0x40 => "push",
            0x41 => "pop",
            0x42 => "popn",
            0x43 => "pushaddr",
            0x50 => "jmp",
            0x51 => "jz",
            0x52 => "jnz",
            0x70 => "strlen",
            0x71 => "substr",
            0x72 => "insert",
            0x73 => "delete",
            0x74 => "setlen",
            0x75 => "sin",
            0x76 => "cos",
            0x77 => "tan",
            0x78 => "asin",
            0x79 => "acos",
            0x7A => "atan",
            _ => "?",
        }
    }

    pub fn type_suffix(&self) -> &'static str {
        if is_untyped(self.opcode) {
            return "";
        }
        match self.ty {
            1 => ".u8",
            2 => ".i32",
            3 => ".f32",
            5 => ".i16",
            8 => ".str",
            _ => "",
        }
    }
}

/// Decode a whole code block.
pub fn decode_all(code: &[u8]) -> Result<Vec<Instruction>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < code.len() {
        let i = Instruction::decode(code, at)?;
        at = i.next();
        out.push(i);
    }
    Ok(out)
}

/// The text of a string literal: `sload` (0x63) followed by `sdata`
/// (0x62) instructions holding up to 60 bytes each. Returns the bytes and
/// how many `sdata` instructions follow.
pub fn string_literal(instrs: &[Instruction], at: usize) -> Option<(Vec<u8>, usize)> {
    let load = &instrs[at];
    if load.opcode != 0x63 || load.ty != 8 {
        return None;
    }
    let len = load.operands.get(1)?.value as usize;
    let mut bytes = Vec::with_capacity(len);
    let mut used = 0;
    for data in instrs[at + 1..].iter().take(len.div_ceil(60)) {
        if data.opcode != 0x62 {
            break;
        }
        for o in &data.operands {
            bytes.extend(o.value.to_le_bytes());
        }
        used += 1;
    }
    bytes.truncate(len);
    Some((bytes, used))
}

/// Supplies names for a listing.
pub trait Namer {
    fn global(&self, _address: u32) -> Option<String> {
        None
    }
    fn function(&self, _id: u32) -> Option<String> {
        None
    }
    fn script(&self, _id: u32) -> Option<String> {
        None
    }
}

impl Namer for () {}

fn variable(address: u32, debug: &DebugInfo, namer: &dyn Namer) -> String {
    let a = address as i32;
    if (0..=0x60).contains(&a) {
        format!("r{a}")
    } else if a < 0 {
        debug.local_at(a).map(|l| l.name.clone()).unwrap_or_else(|| format!("fp{a}"))
    } else {
        namer.global(address).unwrap_or_else(|| format!("g{address:#x}"))
    }
}

fn operand(o: &Operand, ty: u8, debug: &DebugInfo, namer: &dyn Namer) -> String {
    match o.kind {
        Kind::Immediate => match ty {
            3 => format!("#{}", f32::from_bits(o.value)),
            5 => format!("#{}", o.value as u16 as i16),
            _ => format!("#{}", o.value as i32),
        },
        Kind::Variable => variable(o.value, debug, namer),
        Kind::Indirect => format!("[{}]", variable(o.value, debug, namer)),
        Kind::AddressOf => format!("&{}", variable(o.value, debug, namer)),
        Kind::StringElement => format!("{}[]", variable(o.value, debug, namer)),
        Kind::Other(k) => format!("?{k}:{:#x}", o.value),
    }
}

/// A human-readable listing, with the source lines interleaved.
pub fn listing(script: &Script, namer: &dyn Namer) -> Result<String> {
    let debug = DebugInfo::parse(&script.debug)?;
    let instrs = decode_all(&script.code)?;
    let source = script.source.as_bytes();
    let mut out = String::new();
    writeln!(out, "; args {} bytes, frame {} bytes", script.args_size, script.frame_size).unwrap();
    for l in &debug.locals {
        writeln!(out, ";   {:<20} fp{:<5} type {}", l.name, l.offset, l.ty).unwrap();
    }

    let mut src_start = 0usize;
    let mut i = 0;
    while i < instrs.len() {
        let ins = &instrs[i];
        if let Some(rec) = debug.lines.iter().find(|r| r.code_offset as usize == ins.offset) {
            let end = (rec.source_end as usize).min(source.len());
            let text = crate::decode_cp1251(&source[src_start.min(end)..end]);
            src_start = end;
            let text = text.trim();
            if !text.is_empty() {
                writeln!(out).unwrap();
                for line in text.lines() {
                    writeln!(out, "    ; {:>4}| {}", rec.line, line.trim_end()).unwrap();
                }
            }
        }
        let mut text = format!("{}{}", ins.mnemonic(), ins.type_suffix());
        let args: Vec<String> = ins.operands.iter().map(|o| operand(o, ins.ty, &debug, namer)).collect();
        let mut comment = String::new();
        let mut skip = 0;
        match ins.opcode {
            0x50..=0x52 => {
                if let Some(t) = ins.jump_target() {
                    comment = format!("-> {t:04x}");
                }
            }
            0x12 => {
                if let Some(Operand { kind: Kind::Immediate, value }) = ins.operands.first() {
                    comment = namer.script(*value).unwrap_or_default();
                }
            }
            0x13 => {
                if let Some(Operand { kind: Kind::Immediate, value }) = ins.operands.first() {
                    comment = namer.function(*value).unwrap_or_else(|| format!("function {value:#x}"));
                }
            }
            0x63 => {
                if let Some((bytes, n)) = string_literal(&instrs, i) {
                    comment = format!("{:?}", crate::decode_cp1251(&bytes));
                    skip = n;
                }
            }
            _ => {}
        }
        if !args.is_empty() {
            text = format!("{text:<11} {}", args.join(", "));
        }
        if ins.breakpoint {
            text.push_str("  [breakpoint]");
        }
        if comment.is_empty() {
            writeln!(out, "{:04x}  {text}", ins.offset).unwrap();
        } else {
            writeln!(out, "{:04x}  {text:<40} ; {comment}", ins.offset).unwrap();
        }
        i += 1 + skip;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ins(op: u8, ty: u8, ops: &[(u8, i32)]) -> Vec<u8> {
        let mut v = vec![op, ty << 4 | ops.len() as u8];
        for &(k, val) in ops {
            v.push(k);
            v.extend(val.to_le_bytes());
        }
        v
    }

    #[test]
    fn decodes_and_lists_on_animation_start() {
        // The real bytecode of Warcr125 onxAnimationStart.
        let mut code = Vec::new();
        code.extend(ins(0x03, 2, &[(2, 0), (2, 0x88)]));
        code.extend(ins(0x19, 2, &[(2, 0), (2, -4)]));
        code.extend(ins(0x51, 2, &[(1, 2)]));
        code.extend(ins(0x20, 0, &[]));
        code.extend(ins(0x40, 2, &[(2, 0x88)]));
        code.extend(ins(0x13, 2, &[(1, 0xe3), (1, 1)]));
        code.extend(ins(0x41, 2, &[]));
        code.extend(ins(0x20, 0, &[]));
        let instrs = decode_all(&code).unwrap();
        assert_eq!(instrs.len(), 8);
        assert_eq!(instrs[2].jump_target(), Some(instrs[4].offset));
        assert_eq!(instrs.last().unwrap().next(), code.len());

        let mut dbg = 0u32.to_le_bytes().to_vec();
        dbg.extend(1u32.to_le_bytes());
        dbg.extend(4u16.to_le_bytes());
        dbg.extend(b"anim");
        dbg.extend((-4i32).to_le_bytes());
        dbg.extend([2, 0, 0, 0, 1, 0, 0, 0]);
        let script = Script { frame_size: 4, args_size: 4, code, debug: dbg, source: String::new() };
        let text = listing(&script, &()).unwrap();
        assert!(text.contains("ne.i32      r0, anim"), "{text}");
        assert!(text.contains("jz          #2"), "{text}");
        assert!(text.contains("call        #227, #1"), "{text}");
    }

    #[test]
    fn string_literals_span_sdata_instructions() {
        let mut code = ins(0x63, 8, &[(2, -8), (1, 5)]);
        code.extend(ins(0x62, 1, &[(1, i32::from_le_bytes(*b"Hell")), (1, i32::from_le_bytes(*b"o\0\0\0"))]));
        let instrs = decode_all(&code).unwrap();
        let (bytes, n) = string_literal(&instrs, 0).unwrap();
        assert_eq!((bytes.as_slice(), n), (b"Hello".as_slice(), 1));
    }

    #[test]
    fn truncated_instruction_is_an_error() {
        let code = ins(0x03, 2, &[(2, 0), (2, 4)]);
        assert_eq!(decode_all(&code[..7]), Err(Error::BadInstruction(0)));
    }
}
