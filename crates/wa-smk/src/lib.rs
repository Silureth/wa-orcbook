//! A Smacker video decoder (RAD Game Tools' SMK2 and SMK4), for the
//! cutscenes in `W4/Cut_Scenes`. Written from the public format
//! description; see `docs/smacker.md`.
//!
//! Frames are 8-bit palettised and delta-coded: [`Decoder::next_frame`]
//! updates a persistent frame buffer and palette, and returns the frame's
//! raw audio chunks (one per track) for an audio decoder.

pub mod bink;
mod bits;
pub mod dpcm;
mod tree;

use std::sync::Arc;

use bits::BitReader;
use tree::BigTree;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("not a Smacker file")]
    NotSmacker,
    #[error("Smacker data truncated")]
    Truncated,
    #[error("corrupt Smacker data: {0}")]
    Corrupt(&'static str),
}

/// Header flags.
pub const FLAG_RING_FRAME: u32 = 1;
pub const FLAG_Y_INTERLACED: u32 = 2;
pub const FLAG_Y_DOUBLED: u32 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// 2 or 4.
    pub version: u8,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    /// Raw frame-rate field: > 0 ms per frame, < 0 units of 10 µs, 0 = 10 fps.
    pub frame_rate: i32,
    pub flags: u32,
    pub audio_size: [u32; 7],
    pub trees_size: u32,
    /// Per audio track: flags in the top byte, sample rate in the low 24 bits.
    pub audio_rate: [u32; 7],
}

impl Header {
    /// Frame duration in microseconds.
    pub fn frame_duration_us(&self) -> u64 {
        match self.frame_rate {
            r if r > 0 => r as u64 * 1000,
            r if r < 0 => (-(r as i64)) as u64 * 10,
            _ => 100_000,
        }
    }

    pub fn fps(&self) -> f64 {
        1e6 / self.frame_duration_us() as f64
    }
}

/// Audio track description from `audio_rate`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTrack {
    pub index: usize,
    pub rate: u32,
    pub compressed: bool,
    pub sixteen_bit: bool,
    pub stereo: bool,
    /// Bit 26: Bink audio, DCT variant (used by the remastered cutscenes).
    pub bink_dct: bool,
    /// Bit 27: Bink audio, RDFT variant.
    pub bink_rdft: bool,
}

/// Decodes one audio track's chunks (see [`Frame::audio`]) to interleaved
/// samples in −1..1: Bink audio (DCT) in the remastered cutscenes, Smacker
/// DPCM in the original ones, or uncompressed PCM.
pub enum AudioDecoder {
    Bink { decoder: Box<bink::BinkAudio>, rate: u32, channels: usize },
    Dpcm,
    Pcm { sixteen_bit: bool },
}

impl AudioDecoder {
    /// None for a codec we don't decode (Bink RDFT).
    pub fn for_track(t: &AudioTrack) -> Option<AudioDecoder> {
        if t.bink_dct {
            let channels = if t.stereo { 2 } else { 1 };
            Some(AudioDecoder::Bink { decoder: Box::new(bink::BinkAudio::new(t.rate, channels)), rate: t.rate, channels })
        } else if t.bink_rdft {
            None
        } else if t.compressed {
            Some(AudioDecoder::Dpcm)
        } else {
            Some(AudioDecoder::Pcm { sixteen_bit: t.sixteen_bit })
        }
    }

    pub fn decode_chunk(&mut self, chunk: &[u8]) -> Result<Vec<f32>> {
        let to_f32 = |s: i16| s as f32 / 32768.0;
        Ok(match self {
            AudioDecoder::Bink { decoder, .. } => decoder.decode_chunk(chunk)?,
            AudioDecoder::Dpcm => dpcm::decode_chunk(chunk)?.into_iter().map(to_f32).collect(),
            AudioDecoder::Pcm { sixteen_bit: true } => {
                chunk.as_chunks::<2>().0.iter().map(|b| to_f32(i16::from_le_bytes(*b))).collect()
            }
            AudioDecoder::Pcm { sixteen_bit: false } => chunk.iter().map(|&b| (b as f32 - 128.0) / 128.0).collect(),
        })
    }

    /// Start over (after a rewind): Bink carries state between chunks.
    pub fn reset(&mut self) {
        if let AudioDecoder::Bink { decoder, rate, channels } = self {
            **decoder = bink::BinkAudio::new(*rate, *channels);
        }
    }
}

pub struct Smacker {
    pub header: Header,
    data: Arc<[u8]>,
    frame_offsets: Vec<usize>,
    frame_sizes: Vec<usize>,
    pub frame_types: Vec<u8>,
    trees: [BigTree; 4],
}

const MMAP: usize = 0;
const MCLR: usize = 1;
const FULL: usize = 2;
const TYPE: usize = 3;

impl Smacker {
    pub fn parse(data: impl Into<Arc<[u8]>>) -> Result<Smacker> {
        let data: Arc<[u8]> = data.into();
        let u32_at = |at: usize| data.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(Error::Truncated);
        let version = match data.get(..4) {
            Some(b"SMK2") => 2,
            Some(b"SMK4") => 4,
            _ => return Err(Error::NotSmacker),
        };
        let mut audio_size = [0; 7];
        let mut audio_rate = [0; 7];
        for i in 0..7 {
            audio_size[i] = u32_at(24 + 4 * i)?;
            audio_rate[i] = u32_at(72 + 4 * i)?;
        }
        let header = Header {
            version,
            width: u32_at(4)?,
            height: u32_at(8)?,
            frames: u32_at(12)?,
            frame_rate: u32_at(16)? as i32,
            flags: u32_at(20)?,
            audio_size,
            trees_size: u32_at(52)?,
            audio_rate,
        };
        if header.width == 0 || header.height == 0 || header.width > 4096 || header.height > 4096 {
            return Err(Error::Corrupt("frame size"));
        }
        let count = header.frames as usize + (header.flags & FLAG_RING_FRAME != 0) as usize;
        let mut at = 104;
        let mut frame_sizes = Vec::with_capacity(count);
        for _ in 0..count {
            frame_sizes.push((u32_at(at)? & !3) as usize);
            at += 4;
        }
        let frame_types = data.get(at..at + count).ok_or(Error::Truncated)?.to_vec();
        at += count;
        let trees_bytes = data.get(at..at + header.trees_size as usize).ok_or(Error::Truncated)?;
        let mut br = BitReader::new(trees_bytes);
        let trees = [BigTree::read(&mut br)?, BigTree::read(&mut br)?, BigTree::read(&mut br)?, BigTree::read(&mut br)?];
        at += header.trees_size as usize;
        let mut frame_offsets = Vec::with_capacity(count);
        for &s in &frame_sizes {
            frame_offsets.push(at);
            at += s;
        }
        if at > data.len() {
            return Err(Error::Truncated);
        }
        Ok(Smacker { header, data: data.clone(), frame_offsets, frame_sizes, frame_types, trees })
    }

    pub fn audio_tracks(&self) -> Vec<AudioTrack> {
        (0..7)
            .filter(|&i| self.header.audio_rate[i] & 0x4000_0000 != 0)
            .map(|i| {
                let r = self.header.audio_rate[i];
                AudioTrack {
                    index: i,
                    rate: r & 0xFF_FFFF,
                    compressed: r & 0x8000_0000 != 0,
                    sixteen_bit: r & 0x2000_0000 != 0,
                    stereo: r & 0x1000_0000 != 0,
                    bink_dct: r & 0x0400_0000 != 0,
                    bink_rdft: r & 0x0800_0000 != 0,
                }
            })
            .collect()
    }

    /// The first audio track a decoder exists for, with that decoder.
    pub fn soundtrack(&self) -> Option<(AudioTrack, AudioDecoder)> {
        self.audio_tracks().into_iter().find_map(|t| Some((t, AudioDecoder::for_track(&t)?)))
    }

    /// A decoder positioned at the first frame.
    pub fn decoder(self: &Arc<Self>) -> Decoder {
        Decoder {
            smk: self.clone(),
            trees: self.trees.clone(),
            frame: 0,
            pixels: vec![0; (self.header.width * self.header.height) as usize],
            palette: [[0; 3]; 256],
        }
    }
}

/// One decoded frame's extras; the picture is in [`Decoder::pixels`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub index: usize,
    pub keyframe: bool,
    pub palette_changed: bool,
    /// (track, raw chunk) for each audio track present in this frame.
    pub audio: Vec<(usize, Vec<u8>)>,
    /// Video bits left unread at the end of the frame (a sanity check:
    /// a correct decode leaves less than a 32-bit word of padding).
    pub video_bits_left: isize,
}

pub struct Decoder {
    smk: Arc<Smacker>,
    trees: [BigTree; 4],
    frame: usize,
    /// Current picture, top-down, width × height palette indices.
    pub pixels: Vec<u8>,
    pub palette: [[u8; 3]; 256],
}

/// Run lengths for block type codes.
const RUNS: [usize; 64] = {
    let mut r = [0; 64];
    let mut i = 0;
    while i < 59 {
        r[i] = i + 1;
        i += 1;
    }
    r[59] = 128;
    r[60] = 256;
    r[61] = 512;
    r[62] = 1024;
    r[63] = 2048;
    r
};

/// 6-bit → 8-bit colour expansion.
fn expand6(v: u8) -> u8 {
    let v = v & 0x3F;
    (v << 2) | (v >> 4)
}

impl Decoder {
    pub fn frame_index(&self) -> usize {
        self.frame
    }

    /// Decode the next frame, or None at the end. A ring frame (if any)
    /// is returned too: it loops back to the first picture.
    pub fn smacker(&self) -> &Smacker {
        &self.smk
    }

    /// Restart from the first frame (for looping).
    pub fn rewind(&mut self) {
        self.frame = 0;
    }

    pub fn next_frame(&mut self) -> Result<Option<Frame>> {
        let smk = self.smk.clone();
        if self.frame >= smk.frame_offsets.len() {
            return Ok(None);
        }
        let index = self.frame;
        self.frame += 1;
        let start = smk.frame_offsets[index];
        let data = smk.data.get(start..start + smk.frame_sizes[index]).ok_or(Error::Truncated)?;
        let kind = smk.frame_types[index];
        let mut at = 0;

        let mut palette_changed = false;
        if kind & 1 != 0 {
            let len = *data.first().ok_or(Error::Truncated)? as usize * 4;
            let chunk = data.get(1..len).ok_or(Error::Truncated)?;
            self.decode_palette(chunk)?;
            palette_changed = true;
            at += len;
        }
        let mut audio = Vec::new();
        for track in 0..7 {
            if kind & (2 << track) != 0 {
                let len = data.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or(Error::Truncated)? as usize;
                if len < 4 {
                    return Err(Error::Corrupt("audio chunk size"));
                }
                audio.push((track, data.get(at + 4..at + len).ok_or(Error::Truncated)?.to_vec()));
                at += len;
            }
        }
        let video = data.get(at..).unwrap_or(&[]);
        let used = self.decode_video(video)?;
        let keyframe = smk.data.get(104 + 4 * index).is_some_and(|b| b & 1 != 0);
        let video_bits_left = video.len() as isize * 8 - used as isize;
        Ok(Some(Frame { index, keyframe, palette_changed, audio, video_bits_left }))
    }

    fn decode_palette(&mut self, chunk: &[u8]) -> Result<()> {
        let old = self.palette;
        let mut i = 0usize;
        let mut p = 0usize;
        while i < 256 {
            let Some(&t) = chunk.get(p) else { break };
            p += 1;
            if t & 0x80 != 0 {
                // Keep the next n entries.
                i += (t & 0x7F) as usize + 1;
            } else if t & 0x40 != 0 {
                // Copy n entries from the old palette.
                let from = *chunk.get(p).ok_or(Error::Truncated)? as usize;
                p += 1;
                let n = (t & 0x3F) as usize + 1;
                for k in 0..n {
                    if i + k < 256 && from + k < 256 {
                        self.palette[i + k] = old[from + k];
                    }
                }
                i += n;
            } else {
                let rgb = chunk.get(p..p + 2).ok_or(Error::Truncated)?;
                self.palette[i] = [expand6(t), expand6(rgb[0]), expand6(rgb[1])];
                p += 2;
                i += 1;
            }
        }
        Ok(())
    }

    /// Returns the number of bits read.
    fn decode_video(&mut self, data: &[u8]) -> Result<usize> {
        for t in &mut self.trees {
            t.reset_cache();
        }
        let (w, h) = (self.smk.header.width as usize, self.smk.header.height as usize);
        let (bw, bh) = (w / 4, h / 4);
        let blocks = bw * bh;
        let v4 = self.smk.header.version == 4;
        let mut br = BitReader::new(data);
        let mut block = 0;
        while block < blocks {
            let code = self.trees[TYPE].decode(&mut br)?;
            let mut run = RUNS[((code >> 2) & 0x3F) as usize];
            let kind = code & 3;
            match kind {
                0 => {
                    // Two colours and a 16-bit mask.
                    while run > 0 && block < blocks {
                        let colors = self.trees[MCLR].decode(&mut br)?;
                        let mut map = self.trees[MMAP].decode(&mut br)?;
                        let (hi, lo) = ((colors >> 8) as u8, colors as u8);
                        let base = (block / bw) * 4 * w + (block % bw) * 4;
                        for row in 0..4 {
                            for col in 0..4 {
                                self.pixels[base + row * w + col] = if map & 1 != 0 { hi } else { lo };
                                map >>= 1;
                            }
                        }
                        block += 1;
                        run -= 1;
                    }
                }
                1 => {
                    let mode = if v4 {
                        if br.bit()? {
                            1
                        } else if br.bit()? {
                            2
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    while run > 0 && block < blocks {
                        let base = (block / bw) * 4 * w + (block % bw) * 4;
                        let px = &mut self.pixels;
                        let full = &mut self.trees[FULL];
                        let mut put = |row: usize, col: usize, pair: u16| {
                            px[base + row * w + col] = pair as u8;
                            px[base + row * w + col + 1] = (pair >> 8) as u8;
                        };
                        match mode {
                            0 => {
                                for row in 0..4 {
                                    let right = full.decode(&mut br)?;
                                    let left = full.decode(&mut br)?;
                                    put(row, 2, right);
                                    put(row, 0, left);
                                }
                            }
                            1 => {
                                // Double: each value covers 2×2 pixels.
                                for half in 0..2 {
                                    let p = full.decode(&mut br)?;
                                    let (a, b) = (p & 0xFF, p >> 8);
                                    for row in [2 * half, 2 * half + 1] {
                                        put(row, 0, a | a << 8);
                                        put(row, 2, b | b << 8);
                                    }
                                }
                            }
                            _ => {
                                // Half: each pair of rows repeats.
                                for half in 0..2 {
                                    let right = full.decode(&mut br)?;
                                    let left = full.decode(&mut br)?;
                                    for row in [2 * half, 2 * half + 1] {
                                        put(row, 0, left);
                                        put(row, 2, right);
                                    }
                                }
                            }
                        }
                        block += 1;
                        run -= 1;
                    }
                }
                2 => block += run, // skip: unchanged
                _ => {
                    let color = (code >> 8) as u8;
                    while run > 0 && block < blocks {
                        let base = (block / bw) * 4 * w + (block % bw) * 4;
                        for row in 0..4 {
                            self.pixels[base + row * w..base + row * w + 4].fill(color);
                        }
                        block += 1;
                        run -= 1;
                    }
                }
            }
        }
        Ok(br.position())
    }
}
