use crate::{Error, Result};

/// A `CTBL` palette: u16 colour count (always 256), then 8-bit RGB triplets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Palette {
    pub colors: Vec<[u8; 3]>,
}

impl Palette {
    pub fn parse(bytes: &[u8]) -> Result<Palette> {
        let count = u16::from_le_bytes([*bytes.first().ok_or(Error::BadPalette)?, *bytes.get(1).ok_or(Error::BadPalette)?]);
        let rgb = bytes.get(2..2 + count as usize * 3).ok_or(Error::BadPalette)?;
        Ok(Palette { colors: rgb.as_chunks::<3>().0.to_vec() })
    }

    /// A grey ramp, for previewing images whose palette is unknown.
    pub fn grayscale() -> Palette {
        Palette { colors: (0..=255u8).map(|v| [v, v, v]).collect() }
    }

    pub fn rgb(&self, index: u8) -> [u8; 3] {
        self.colors.get(index as usize).copied().unwrap_or([0, 0, 0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_count_and_triplets() {
        let mut bytes = 2u16.to_le_bytes().to_vec();
        bytes.extend([1, 2, 3, 4, 5, 6]);
        let p = Palette::parse(&bytes).unwrap();
        assert_eq!(p.colors, vec![[1, 2, 3], [4, 5, 6]]);
        assert_eq!(p.rgb(1), [4, 5, 6]);
        assert_eq!(p.rgb(9), [0, 0, 0]);
        assert_eq!(Palette::parse(&bytes[..5]), Err(Error::BadPalette));
    }
}
