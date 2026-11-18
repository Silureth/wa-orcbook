//! Scripts (`SCRP`) and event bindings (`EVNT`).
//!
//! Every script carries, besides its bytecode, a debug block and the
//! original source text it was compiled from (a small C-like language).
//! See `docs/script-format.md`.

mod debug;
pub mod disasm;
mod event;
pub mod vm;

pub use debug::{DebugInfo, LineRecord, Local};
pub use disasm::{Instruction, Kind, Namer, Operand};
pub use event::{EventBinding, Handler};
pub use vm::{Host, Vm, Warning};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("script data truncated")]
    Truncated,
    #[error("unsupported script version {0}")]
    Version(u32),
    #[error("missing {0} block")]
    MissingBlock(&'static str),
    #[error("event binding is malformed")]
    BadEvent,
    #[error("debug info is malformed")]
    BadDebugInfo,
    #[error("instruction at {0:#x} is truncated")]
    BadInstruction(usize),
}

/// A compiled script with its debug info and source.
///
/// ```text
/// u32 size            = 12 + code length (bytes after this field up to the end of the code)
/// u32 version         always 1 (not read by the VM)
/// u32 frame_size      bytes of arguments + locals
/// u32 args_size       bytes of arguments (4 per parameter)
/// code
/// "DBG2" u32 len, debug info (line table, local names)
/// "SRC1" u32 len, source text (Windows-1251)
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub frame_size: u32,
    pub args_size: u32,
    pub code: Vec<u8>,
    pub debug: Vec<u8>,
    pub source: String,
}

impl Script {
    pub fn parse(bytes: &[u8]) -> Result<Script> {
        let u32_at = |at: usize| {
            bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(Error::Truncated)
        };
        let size = u32_at(0)? as usize;
        let version = u32_at(4)?;
        if version != 1 {
            return Err(Error::Version(version));
        }
        let frame_size = u32_at(8)?;
        let args_size = u32_at(12)?;
        let code_end = 4usize.checked_add(size).ok_or(Error::Truncated)?;
        let code = bytes.get(16..code_end).ok_or(Error::Truncated)?.to_vec();

        let block = |at: usize, tag: &'static [u8; 4], name: &'static str| -> Result<(&[u8], usize)> {
            if bytes.get(at..at + 4) != Some(tag.as_slice()) {
                return Err(Error::MissingBlock(name));
            }
            let len = u32_at(at + 4)? as usize;
            let body = bytes.get(at + 8..at + 8 + len).ok_or(Error::Truncated)?;
            Ok((body, at + 8 + len))
        };
        let (debug, next) = block(code_end, b"DBG2", "DBG2")?;
        let (source, _) = block(next, b"SRC1", "SRC1")?;
        Ok(Script {
            frame_size,
            args_size,
            code,
            debug: debug.to_vec(),
            source: decode_cp1251(source),
        })
    }
}

/// Decode Windows-1251 (the scripts were written by a Russian team, and
/// some comments are in Russian).
pub fn decode_cp1251(bytes: &[u8]) -> String {
    const HIGH: [char; 128] = [
        'Ђ', 'Ѓ', '‚', 'ѓ', '„', '…', '†', '‡', '€', '‰', 'Љ', '‹', 'Њ', 'Ќ', 'Ћ', 'Џ', 'ђ', '‘', '’', '“', '”', '•',
        '–', '—', '\u{98}', '™', 'љ', '›', 'њ', 'ќ', 'ћ', 'џ', '\u{a0}', 'Ў', 'ў', 'Ј', '¤', 'Ґ', '¦', '§', 'Ё', '©',
        'Є', '«', '¬', '\u{ad}', '®', 'Ї', '°', '±', 'І', 'і', 'ґ', 'µ', '¶', '·', 'ё', '№', 'є', '»', 'ј', 'Ѕ', 'ѕ',
        'ї', 'А', 'Б', 'В', 'Г', 'Д', 'Е', 'Ж', 'З', 'И', 'Й', 'К', 'Л', 'М', 'Н', 'О', 'П', 'Р', 'С', 'Т', 'У', 'Ф',
        'Х', 'Ц', 'Ч', 'Ш', 'Щ', 'Ъ', 'Ы', 'Ь', 'Э', 'Ю', 'Я', 'а', 'б', 'в', 'г', 'д', 'е', 'ж', 'з', 'и', 'й', 'к',
        'л', 'м', 'н', 'о', 'п', 'р', 'с', 'т', 'у', 'ф', 'х', 'ц', 'ч', 'ш', 'щ', 'ъ', 'ы', 'ь', 'э', 'ю', 'я',
    ];
    bytes.iter().map(|&b| if b < 0x80 { b as char } else { HIGH[(b - 0x80) as usize] }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn build(code: &[u8], source: &str) -> Vec<u8> {
        let mut v = ((12 + code.len()) as u32).to_le_bytes().to_vec();
        for w in [1u32, 8, 4] {
            v.extend(w.to_le_bytes());
        }
        v.extend(code);
        v.extend(b"DBG2");
        v.extend(3u32.to_le_bytes());
        v.extend([1, 2, 3]);
        v.extend(b"SRC1");
        v.extend((source.len() as u32).to_le_bytes());
        v.extend(source.as_bytes());
        v
    }

    #[test]
    fn parses_blocks() {
        let s = Script::parse(&build(&[0x20, 0x00], "(int a)\r\nreturn;")).unwrap();
        assert_eq!((s.frame_size, s.args_size), (8, 4));
        assert_eq!(s.code, [0x20, 0x00]);
        assert_eq!(s.debug, [1, 2, 3]);
        assert_eq!(s.source, "(int a)\r\nreturn;");
    }

    #[test]
    fn rejects_bad_input() {
        let mut b = build(&[0x20, 0x00], "x");
        b[4] = 2;
        assert_eq!(Script::parse(&b), Err(Error::Version(2)));
        let b = build(&[0x20, 0x00], "x");
        assert_eq!(Script::parse(&b[..20]), Err(Error::MissingBlock("DBG2")));
    }

    #[test]
    fn cp1251() {
        assert_eq!(decode_cp1251(&[0xCF, 0xF0, 0xE8, 0xE2, 0xE5, 0xF2]), "Привет");
    }
}
