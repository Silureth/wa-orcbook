//! Text decoding. The game's strings are Windows-1252.

/// Decode Windows-1252 bytes. Undefined code points (0x81, 0x8D, 0x8F,
/// 0x90, 0x9D) map to the same-numbered C1 control, which is what Windows
/// does too.
pub fn decode_cp1252(bytes: &[u8]) -> String {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
        '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
    ];
    bytes
        .iter()
        .map(|&b| match b {
            0x80..=0x9F => HIGH[(b - 0x80) as usize],
            _ => b as char,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_ascii_and_cp1252_specials() {
        assert_eq!(decode_cp1252(b"Thrall"), "Thrall");
        assert_eq!(decode_cp1252(&[0x92, b's', 0x20, 0xE9]), "’s é");
    }
}
