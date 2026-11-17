use std::io::{self, Write};

use crate::Pcm;

/// Write 16-bit PCM as a RIFF/WAVE file.
pub fn write_wav(mut w: impl Write, pcm: &Pcm) -> io::Result<()> {
    let data_len = (pcm.samples.len() * 2) as u32;
    let block_align = pcm.channels * 2;
    let byte_rate = pcm.sample_rate * block_align as u32;

    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_len).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?; // PCM
    w.write_all(&pcm.channels.to_le_bytes())?;
    w.write_all(&pcm.sample_rate.to_le_bytes())?;
    w.write_all(&byte_rate.to_le_bytes())?;
    w.write_all(&block_align.to_le_bytes())?;
    w.write_all(&16u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_len.to_le_bytes())?;
    let mut buf = Vec::with_capacity(data_len as usize);
    for s in &pcm.samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    w.write_all(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_canonical_header() {
        let pcm = Pcm { sample_rate: 22050, channels: 2, samples: vec![1, -1] };
        let mut out = Vec::new();
        write_wav(&mut out, &pcm).unwrap();
        assert_eq!(out.len(), 44 + 4);
        assert_eq!(&out[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(out[4..8].try_into().unwrap()), 40);
        assert_eq!(u32::from_le_bytes(out[28..32].try_into().unwrap()), 22050 * 4);
        assert_eq!(&out[44..], &[1, 0, 0xff, 0xff]);
    }
}
