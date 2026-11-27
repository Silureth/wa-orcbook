//! Sound decoding for Warcraft Adventures.
//!
//! Every sound in the game is an `ADP1` stream: a small header followed by
//! IMA ADPCM data. The decoder here follows the original one in
//! `SoundExt.dll` (header parser at `0x10001030`, decoder at `0x100010A0`)
//! instruction for instruction, so output should be bit-identical.
//!
//! ```text
//! "ADP1"  u32 size            size = whole stream length − 8
//! "hdr "  u32 hdr_size        10 (mono) or 14 (stereo)
//!         u32 sample_rate     always 22050 in the game data
//!         u16 channels        1 or 2
//!         channels × { i16 predictor, i16 step_index }
//! IMA ADPCM data until the end of the stream (no chunk tag)
//! ```
//!
//! Mono data is read low nibble first. Stereo data packs one frame per
//! byte: low nibble = left, high nibble = right.
//!
//! Sounds inside animations are stored split into several chunks with the
//! same id. Only the first chunk has the header; the following chunks
//! continue the same decoder state. Use [`decode_chunked`] for those.

mod wav;

pub use wav::{WavError, read_wav, write_wav};

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not an ADP1 stream")]
    NotAdp1,
    #[error("ADP1 header truncated")]
    Truncated,
    #[error("unsupported channel count {0} (the game's decoder handles 1 or 2)")]
    Channels(u16),
    #[error("first chunk of a split sound has no ADP1 header")]
    HeaderlessFirstChunk,
}

/// Standard IMA ADPCM step sizes (`SoundExt.dll` 0x1000C070).
const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97,
    107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871,
    5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385,
    24623, 27086, 29794, 32767,
];

/// Step index adjustment per nibble (`SoundExt.dll` 0x1000C030).
const INDEX_ADJUST: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// Decoder state of one channel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChannelState {
    pub predictor: i16,
    pub step_index: i16,
}

impl ChannelState {
    /// Decode one 4-bit code into a sample.
    #[inline]
    pub fn decode(&mut self, nibble: u8) -> i16 {
        let n = (nibble & 0xF) as usize;
        // The step index read from a header is not range checked by the
        // original either; clamp only for memory safety.
        let step = STEPS[(self.step_index as usize).min(88)];
        self.step_index = (self.step_index as i32 + INDEX_ADJUST[n]).clamp(0, 88) as i16;

        let mut diff = step >> 3;
        if n & 4 != 0 {
            diff += step;
        }
        if n & 2 != 0 {
            diff += step >> 1;
        }
        if n & 1 != 0 {
            diff += step >> 2;
        }
        if n & 8 != 0 {
            diff = -diff;
        }
        self.predictor = (self.predictor as i32 + diff).clamp(-32768, 32767) as i16;
        self.predictor
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub sample_rate: u32,
    pub channels: u16,
    pub initial: Vec<ChannelState>,
    /// Declared total stream length in bytes (size field + 8). An upper
    /// bound: 902 of the game's 4680 sounds are stored shorter than this
    /// (cut-off animation sounds, and some standalone ones by a byte),
    /// none longer. The original decoder trusts it and can read past the
    /// end; we decode only the bytes that exist.
    pub stream_len: usize,
    /// Offset of the ADPCM data from the start of the stream.
    pub data_offset: usize,
}

impl Header {
    pub fn parse(bytes: &[u8]) -> Result<Header> {
        let u16_at = |at: usize| bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or(Error::Truncated);
        let u32_at = |at: usize| {
            bytes.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(Error::Truncated)
        };
        if bytes.get(0..4) != Some(b"ADP1") || bytes.get(8..12) != Some(b"hdr ") {
            return Err(Error::NotAdp1);
        }
        let stream_len = u32_at(4)? as usize + 8;
        let hdr_size = u32_at(12)? as usize;
        let sample_rate = u32_at(16)?;
        let channels = u16_at(20)?;
        if !(1..=2).contains(&channels) {
            return Err(Error::Channels(channels));
        }
        let initial = (0..channels as usize)
            .map(|ch| {
                Ok(ChannelState {
                    predictor: u16_at(22 + 4 * ch)? as i16,
                    step_index: u16_at(24 + 4 * ch)? as i16,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Header { sample_rate, channels, initial, stream_len, data_offset: 16 + hdr_size })
    }
}

/// A streaming decoder; feed it consecutive pieces of ADPCM data.
#[derive(Debug, Clone)]
pub struct Decoder {
    channels: u16,
    state: Vec<ChannelState>,
}

impl Decoder {
    pub fn new(header: &Header) -> Decoder {
        Decoder { channels: header.channels, state: header.initial.clone() }
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Decode `data`, appending interleaved 16-bit samples to `out`.
    pub fn decode(&mut self, data: &[u8], out: &mut Vec<i16>) {
        out.reserve(data.len() * 2);
        match self.state.as_mut_slice() {
            [mono] => {
                for &b in data {
                    out.push(mono.decode(b & 0xF));
                    out.push(mono.decode(b >> 4));
                }
            }
            [left, right] => {
                for &b in data {
                    out.push(left.decode(b & 0xF));
                    out.push(right.decode(b >> 4));
                }
            }
            _ => unreachable!("Header::parse only accepts 1 or 2 channels"),
        }
    }
}

/// Decoded 16-bit PCM.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved samples.
    pub samples: Vec<i16>,
}

impl Pcm {
    pub fn duration_secs(&self) -> f64 {
        self.samples.len() as f64 / self.channels as f64 / self.sample_rate as f64
    }
}

/// Decode a complete, single-piece `ADP1` stream.
pub fn decode(bytes: &[u8]) -> Result<Pcm> {
    Header::parse(bytes)?;
    decode_chunked([bytes]).map(|mut v| v.remove(0))
}

/// Decode a sound stored as consecutive chunks (as inside animations).
/// A chunk starting with an `ADP1` header begins a new sound, so this
/// returns one [`Pcm`] per header encountered.
pub fn decode_chunked<'a>(chunks: impl IntoIterator<Item = &'a [u8]>) -> Result<Vec<Pcm>> {
    let mut sounds: Vec<(Decoder, Pcm)> = Vec::new();
    for chunk in chunks {
        let data = if chunk.starts_with(b"ADP1") {
            let header = Header::parse(chunk)?;
            let pcm = Pcm { sample_rate: header.sample_rate, channels: header.channels, samples: Vec::new() };
            sounds.push((Decoder::new(&header), pcm));
            chunk.get(header.data_offset..).ok_or(Error::Truncated)?
        } else {
            chunk
        };
        let (decoder, pcm) = sounds.last_mut().ok_or(Error::HeaderlessFirstChunk)?;
        decoder.decode(data, &mut pcm.samples);
    }
    Ok(sounds.into_iter().map(|(_, pcm)| pcm).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(channels: u16, predictor: i16, index: i16, data_len: usize) -> Vec<u8> {
        let hdr_size = 6 + 4 * channels as u32;
        let mut v = b"ADP1".to_vec();
        v.extend((8 + hdr_size + data_len as u32).to_le_bytes());
        v.extend(b"hdr ");
        v.extend(hdr_size.to_le_bytes());
        v.extend(22050u32.to_le_bytes());
        v.extend(channels.to_le_bytes());
        for _ in 0..channels {
            v.extend(predictor.to_le_bytes());
            v.extend(index.to_le_bytes());
        }
        v
    }

    #[test]
    fn single_nibbles_match_ima_reference() {
        // Step 7 at index 0: code 4 adds 7 + (7>>3) = 7, index -> 2.
        let mut s = ChannelState::default();
        assert_eq!(s.decode(4), 7);
        assert_eq!(s.step_index, 2);
        // Index 2 → step 9; code 0xF = -(9>>3 + 9 + 4 + 2) = -16.
        assert_eq!(s.decode(0xF), 7 - 16);
        assert_eq!(s.step_index, 10);
    }

    #[test]
    fn clamps_predictor_and_index() {
        let mut s = ChannelState { predictor: 32760, step_index: 88 };
        assert_eq!(s.decode(7), 32767);
        assert_eq!(s.step_index, 88);
        let mut s = ChannelState { predictor: 0, step_index: 0 };
        s.decode(0);
        assert_eq!(s.step_index, 0);
    }

    #[test]
    fn mono_is_low_nibble_first() {
        let mut bytes = header(1, 0, 0, 1);
        bytes.push(0x04); // low nibble 4, high nibble 0
        let pcm = decode(&bytes).unwrap();
        assert_eq!(pcm.channels, 1);
        assert_eq!(pcm.samples, [7, 8]); // 4 → +7 (idx 2), 0 → +(9>>3)=+1
    }

    #[test]
    fn stereo_packs_left_low_right_high() {
        let mut bytes = header(2, 0, 0, 1);
        bytes.push(0xC4); // left 4 → +7, right 0xC → −7
        let pcm = decode(&bytes).unwrap();
        assert_eq!(pcm.samples, [7, -7]);
    }

    #[test]
    fn header_sets_initial_state() {
        let mut bytes = header(1, -1, 0, 1);
        bytes.push(0x44); // −1 + 7 = 6 (idx 2), then 6 + (1 + 9) = 16
        assert_eq!(decode(&bytes).unwrap().samples, [6, 16]);
    }

    #[test]
    fn chunks_continue_decoder_state() {
        let mut first = header(1, 0, 0, 2);
        first.push(0x44);
        let second = [0x44u8];
        let split = decode_chunked([first.as_slice(), &second]).unwrap();

        let mut whole = header(1, 0, 0, 2);
        whole.extend([0x44, 0x44]);
        assert_eq!(split, vec![decode(&whole).unwrap()]);
    }

    #[test]
    fn rejects_headerless_and_bad_channels() {
        assert!(matches!(decode_chunked([&[1u8, 2][..]]), Err(Error::HeaderlessFirstChunk)));
        let bytes = header(3, 0, 0, 0);
        assert!(matches!(decode(&bytes), Err(Error::Channels(3))));
    }
}
