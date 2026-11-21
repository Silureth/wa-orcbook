//! Bink audio, DCT variant: the audio codec of the (remastered)
//! cutscenes. Each Smacker audio chunk holds a u32 decoded size followed
//! by blocks, each aligned to 32 bits. A block holds, per channel,
//! quantised transform coefficients; an inverse DCT turns them into
//! `frame_len` samples, of which the last `frame_len/16` overlap the next
//! block and are cross-faded.

use std::f64::consts::PI;

use crate::bits::BitReader;
use crate::Result;

/// Band edges (Hz), as in WMA.
const CRITICAL_FREQS: [u32; 25] = [
    100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150, 3700, 4400, 5300, 6400,
    7700, 9500, 12000, 15500, 24500,
];

const RLE_LENGTHS: [usize; 16] = [2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 32, 64];

pub struct BinkAudio {
    channels: usize,
    frame_len: usize,
    overlap: usize,
    bands: Vec<usize>,
    quant: [f32; 96],
    root: f32,
    previous: Vec<Vec<f32>>,
    first: bool,
    fft: Fft,
}

impl BinkAudio {
    pub fn new(sample_rate: u32, channels: usize) -> BinkAudio {
        let bits = if sample_rate < 22050 {
            9
        } else if sample_rate < 44100 {
            10
        } else {
            11
        };
        let frame_len = 1usize << bits;
        let overlap = frame_len / 16;
        let half = sample_rate.div_ceil(2);
        let root = frame_len as f32 / ((frame_len as f32).sqrt() * 32768.0);
        let mut quant = [0f32; 96];
        for (i, q) in quant.iter_mut().enumerate() {
            *q = (i as f32 * 0.152_891_65).exp() * root;
        }
        let mut num_bands = 1;
        while num_bands < 25 && half > CRITICAL_FREQS[num_bands - 1] {
            num_bands += 1;
        }
        let mut bands = vec![2];
        for i in 1..num_bands {
            bands.push(((CRITICAL_FREQS[i - 1] as usize * frame_len) / half as usize) & !1);
        }
        bands.push(frame_len);
        BinkAudio {
            channels,
            frame_len,
            overlap,
            bands,
            quant,
            root,
            previous: vec![vec![0.0; overlap]; channels],
            first: true,
            fft: Fft::new(2 * frame_len),
        }
    }

    /// Samples per channel produced by one block.
    pub fn block_samples(&self) -> usize {
        self.frame_len - self.overlap
    }

    /// Decode one Smacker audio chunk to interleaved floats in [-1, 1].
    pub fn decode_chunk(&mut self, chunk: &[u8]) -> Result<Vec<f32>> {
        let mut br = BitReader::new(chunk);
        // Decoded size in bytes of 16-bit samples. Blocks are whole, so the
        // last chunk of a video can hold more than this (Mix_Cs07: 2.5 of 3
        // blocks); the excess is cut off.
        let size = br.bits(32)? as usize;
        let total = chunk.len() * 8;
        let mut out = Vec::new();
        while total - br.position() >= 32 {
            let block = self.decode_block(&mut br)?;
            let n = self.block_samples();
            for i in 0..n {
                for ch in block.iter() {
                    out.push(ch[i]);
                }
            }
            let rem = br.position() % 32;
            if rem != 0 {
                br.bits(32 - rem as u32)?;
            }
        }
        out.truncate(size / 2);
        Ok(out)
    }

    fn float(br: &mut BitReader) -> Result<f32> {
        let power = br.bits(5)? as i32;
        let mantissa = br.bits(23)? as f32;
        let f = mantissa * 2f32.powi(power - 23);
        Ok(if br.bit()? { -f } else { f })
    }

    fn decode_block(&mut self, br: &mut BitReader) -> Result<Vec<Vec<f32>>> {
        br.bits(2)?; // DCT variant: two unused bits
        let n = self.frame_len;
        let mut out = Vec::with_capacity(self.channels);
        for _ in 0..self.channels {
            let mut c = vec![0f32; n];
            c[0] = Self::float(br)? * self.root;
            c[1] = Self::float(br)? * self.root;
            let nb = self.bands.len() - 1;
            let mut quant = [0f32; 25];
            for q in quant.iter_mut().take(nb) {
                *q = self.quant[(br.bits(8)? as usize).min(95)];
            }
            let mut k = 0;
            let mut q = quant[0];
            let mut i = 2;
            while i < n {
                let j = if br.bit()? { i + RLE_LENGTHS[br.bits(4)? as usize] * 8 } else { i + 8 }.min(n);
                let width = br.bits(4)?;
                if width == 0 {
                    i = j;
                    while k < nb && self.bands[k] < i {
                        q = quant[k];
                        k += 1;
                    }
                } else {
                    while i < j {
                        if k < nb && self.bands[k] == i {
                            q = quant[k];
                            k += 1;
                        }
                        let coeff = br.bits(width)?;
                        if coeff != 0 {
                            c[i] = if br.bit()? { -q * coeff as f32 } else { q * coeff as f32 };
                        }
                        i += 1;
                    }
                }
            }
            c[0] *= 2.0;
            out.push(self.dct_iii(&c));
        }
        // Cross-fade the overlap with the previous block's tail.
        let count = (self.overlap * self.channels) as f32;
        for (ch, samples) in out.iter_mut().enumerate() {
            if !self.first {
                for (i, (s, &p)) in samples.iter_mut().zip(&self.previous[ch]).enumerate() {
                    let j = (ch + i * self.channels) as f32;
                    *s = (p * (count - j) + *s * j) / count;
                }
            }
            self.previous[ch].copy_from_slice(&samples[n - self.overlap..]);
        }
        self.first = false;
        Ok(out)
    }

    /// DCT-III, `2/N · (x_0/2 + Σ_{n≥1} x_n cos(π n (k + ½) / N))`, computed
    /// as the real part of a 2N-point inverse DFT.
    fn dct_iii(&mut self, x: &[f32]) -> Vec<f32> {
        let n = x.len();
        let mut buf: Vec<(f64, f64)> = vec![(0.0, 0.0); 2 * n];
        for (i, &v) in x.iter().enumerate() {
            let a = if i == 0 { v as f64 / 2.0 } else { v as f64 };
            let ang = PI * i as f64 / (2.0 * n as f64);
            buf[i] = (a * ang.cos(), a * ang.sin());
        }
        self.fft.run(&mut buf, true);
        // Normalisation 2/N: established from the data. Unscaled, the
        // 4-minute intro peaks at 1022.3 = 0.998 × 1024 (N = 2048), i.e. a
        // mastered track just below full scale.
        let scale = 2.0 / n as f64;
        buf[..n].iter().map(|c| (c.0 * scale) as f32).collect()
    }

    /// The DCT-III without normalisation (for tests).
    #[cfg(test)]
    fn dct_iii_raw(&mut self, x: &[f32]) -> Vec<f32> {
        let n = x.len() as f32;
        self.dct_iii(x).into_iter().map(|v| v * n / 2.0).collect()
    }
}

/// A plain radix-2 complex FFT.
struct Fft {
    n: usize,
    twiddles: Vec<(f64, f64)>,
}

impl Fft {
    fn new(n: usize) -> Fft {
        let twiddles = (0..n / 2).map(|k| {
            let a = -2.0 * PI * k as f64 / n as f64;
            (a.cos(), a.sin())
        });
        Fft { n, twiddles: twiddles.collect() }
    }

    /// In place; `inverse` uses e^{+i…} (no 1/N scaling).
    fn run(&self, a: &mut [(f64, f64)], inverse: bool) {
        let n = self.n;
        let mut j = 0;
        for i in 1..n {
            let mut bit = n >> 1;
            while j & bit != 0 {
                j ^= bit;
                bit >>= 1;
            }
            j |= bit;
            if i < j {
                a.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for start in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (wr, wi) = self.twiddles[k * step];
                    let wi = if inverse { -wi } else { wi };
                    let (ur, ui) = a[start + k];
                    let (vr0, vi0) = a[start + k + len / 2];
                    let (vr, vi) = (vr0 * wr - vi0 * wi, vr0 * wi + vi0 * wr);
                    a[start + k] = (ur + vr, ui + vi);
                    a[start + k + len / 2] = (ur - vr, ui - vi);
                }
            }
            len <<= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dct_iii_matches_definition() {
        let mut b = BinkAudio::new(8000, 1);
        let n = 16;
        b.fft = Fft::new(2 * n);
        let x: Vec<f32> = (0..n).map(|i| ((i * 7 + 3) % 11) as f32 - 5.0).collect();
        let fast = b.dct_iii_raw(&x);
        for (k, &y) in fast.iter().enumerate() {
            let mut s = x[0] as f64 / 2.0;
            for (i, &xi) in x.iter().enumerate().skip(1) {
                s += xi as f64 * (PI * i as f64 * (k as f64 + 0.5) / n as f64).cos();
            }
            assert!((s - y as f64).abs() < 1e-3, "k={k}: {s} vs {y}");
        }
    }

    #[test]
    fn bands_for_48khz() {
        let b = BinkAudio::new(48000, 2);
        assert_eq!((b.frame_len, b.overlap, b.block_samples()), (2048, 128, 1920));
        assert_eq!(b.bands.len(), 26);
        assert_eq!(*b.bands.last().unwrap(), 2048);
    }
}
