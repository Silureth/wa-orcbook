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

/// Read a RIFF/WAVE file with integer PCM (8, 16 or 24 bits; any rate and
/// channel count), as written by audio editors, into 16-bit samples.
/// Chunks other than `fmt ` and `data` are skipped.
pub fn read_wav(bytes: &[u8]) -> Result<Pcm, WavError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotWav);
    }
    let u16_at = |b: &[u8], o: usize| u16::from_le_bytes([b[o], b[o + 1]]);
    let u32_at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
    let (mut fmt, mut data) = (None, None);
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let len = u32_at(bytes, at + 4) as usize;
        let body = &bytes[at + 8..(at + 8 + len).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " => fmt = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + len + (len & 1); // chunks are word-aligned
    }
    let (Some(fmt), Some(data)) = (fmt, data) else { return Err(WavError::Missing) };
    if fmt.len() < 16 {
        return Err(WavError::Missing);
    }
    let mut format = u16_at(fmt, 0);
    if format == 0xFFFE && fmt.len() >= 26 {
        format = u16_at(fmt, 24); // WAVE_FORMAT_EXTENSIBLE: the sub-format
    }
    let (channels, sample_rate, bits) = (u16_at(fmt, 2), u32_at(fmt, 4), u16_at(fmt, 14));
    if format != 1 || !matches!(bits, 8 | 16 | 24) || channels == 0 || sample_rate == 0 {
        return Err(WavError::Unsupported { format, bits });
    }
    let samples = match bits {
        8 => data.iter().map(|&b| ((b as i16) - 128) << 8).collect(),
        16 => data.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect(),
        _ => data.as_chunks::<3>().0.iter().map(|c| i16::from_le_bytes([c[1], c[2]])).collect(),
    };
    Ok(Pcm { sample_rate, channels, samples })
}

#[derive(Debug, thiserror::Error)]
pub enum WavError {
    #[error("not a RIFF/WAVE file")]
    NotWav,
    #[error("no fmt or data chunk")]
    Missing,
    #[error("unsupported WAV: format {format}, {bits} bits (use integer PCM, 8/16/24-bit)")]
    Unsupported { format: u16, bits: u16 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_it_writes_and_other_depths() {
        let pcm = Pcm { sample_rate: 44100, channels: 2, samples: vec![1000, -1000, 32767, -32768] };
        let mut out = Vec::new();
        write_wav(&mut out, &pcm).unwrap();
        let back = read_wav(&out).unwrap();
        assert_eq!((back.sample_rate, back.channels, &back.samples), (44100, 2, &pcm.samples));

        // 8-bit mono with an extra chunk before the data.
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend(16u32.to_le_bytes());
        w.extend([1, 0, 1, 0]);
        w.extend(8000u32.to_le_bytes());
        w.extend(8000u32.to_le_bytes());
        w.extend([1, 0, 8, 0]);
        w.extend(b"LIST\x03\0\0\0abc\0");
        w.extend(b"data\x03\0\0\0");
        w.extend([128, 255, 0]);
        let p = read_wav(&w).unwrap();
        assert_eq!((p.sample_rate, p.channels, p.samples), (8000, 1, vec![0, 127 << 8, -128 << 8]));
        assert!(matches!(read_wav(b"nope"), Err(WavError::NotWav)));
    }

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
