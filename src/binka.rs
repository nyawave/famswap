use anyhow::{Result, bail, ensure};
use std::f64::consts::PI;

const CRITICAL_FREQS: [u32; 25] = [
    100, 200, 300, 400, 510, 630, 770, 920, 1080, 1270, 1480, 1720, 2000, 2320, 2700, 3150, 3700,
    4400, 5300, 6400, 7700, 9500, 12000, 15500, 24500,
];
const RLE_LENGTHS: [usize; 16] = [2, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 14, 15, 16, 32, 64];
const QUANT_STEP: f64 = 0.152_891_647_872_219_54;
const BLOCK_MARKER: u16 = 0x9999;
const MAX_CHANNELS: usize = 2;
const MAX_CHUNK_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Version {
    #[cfg_attr(not(test), allow(dead_code))]
    V1,
    V2,
}

#[derive(Clone, Debug)]
pub struct Params {
    pub channels: usize,
    pub frame_len: usize,
    pub overlap: usize,
    pub root: f64,
    pub scale: f64,
    pub bands: Vec<usize>,
}

impl Params {
    pub fn new(rate: u32, channels: usize) -> Result<Self> {
        ensure!(
            (1..=MAX_CHANNELS).contains(&channels),
            "only mono or stereo audio is supported"
        );
        ensure!(
            (8000..=96000).contains(&rate),
            "unsupported sample rate {rate}"
        );
        let bits = if rate < 22050 {
            9
        } else if rate < 44100 {
            10
        } else {
            11
        };
        let frame_len = 1usize << bits;
        let half = (rate as u64).div_ceil(2);
        let mut num_bands = 1;
        while num_bands < 25 {
            if half <= CRITICAL_FREQS[num_bands - 1] as u64 {
                break;
            }
            num_bands += 1;
        }
        let mut bands = vec![2usize];
        for i in 1..num_bands {
            bands.push(((CRITICAL_FREQS[i - 1] as u64 * frame_len as u64 / half) & !1) as usize);
        }
        bands.push(frame_len);
        Ok(Self {
            channels,
            frame_len,
            overlap: frame_len / 16,
            root: frame_len as f64 / ((frame_len as f64).sqrt() * 32768.0),
            scale: 2.0 / frame_len as f64,
            bands,
        })
    }
    pub fn num_bands(&self) -> usize {
        self.bands.len() - 1
    }
    pub fn hop(&self) -> usize {
        self.frame_len - self.overlap
    }
    fn quant(&self, idx: usize) -> f64 {
        (idx.min(95) as f64 * QUANT_STEP).exp() * self.root
    }
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    fn bits(&mut self, n: u32) -> Result<u32> {
        let mut v = 0u32;
        for k in 0..n {
            let byte = *self
                .data
                .get(self.pos >> 3)
                .ok_or_else(|| anyhow::anyhow!("block is truncated"))?;
            v |= (((byte >> (self.pos & 7)) & 1) as u32) << k;
            self.pos += 1;
        }
        Ok(v)
    }
    fn float(&mut self) -> Result<f64> {
        let power = self.bits(5)? as i32;
        let f = self.bits(23)? as f64 * 2f64.powi(power - 23);
        Ok(if self.bits(1)? == 1 { -f } else { f })
    }
}

#[derive(Default)]
struct BitWriter {
    data: Vec<u8>,
    bits: usize,
}

impl BitWriter {
    fn put(&mut self, v: u32, n: u32) {
        for k in 0..n {
            if self.bits & 7 == 0 {
                self.data.push(0);
            }
            let last = self.data.len() - 1;
            self.data[last] |= (((v >> k) & 1) as u8) << (self.bits & 7);
            self.bits += 1;
        }
    }
    fn float(&mut self, f: f64) {
        let a = f.abs();
        let (mut power, mut mant) = (0i32, 0u64);
        if a > 0.0 {
            let e = a.log2().floor() as i32 + 1;
            power = (e).clamp(0, 31);
            mant = (a * 2f64.powi(23 - power)).round() as u64;
            if mant >= 1 << 23 {
                if power < 31 {
                    power += 1;
                    mant = (a * 2f64.powi(23 - power)).round() as u64;
                }
                mant = mant.min((1 << 23) - 1);
            }
        }
        self.put(power as u32, 5);
        self.put(mant as u32, 23);
        self.put((f < 0.0) as u32, 1);
    }
    fn align32(&mut self) {
        while !self.bits.is_multiple_of(32) {
            self.put(0, 1);
        }
    }
}

struct Fft {
    n: usize,
    tw: Vec<(f64, f64)>,
    rev: Vec<usize>,
}

impl Fft {
    fn new(n: usize) -> Self {
        let bits = n.trailing_zeros();
        let rev = (0..n)
            .map(|i| i.reverse_bits() >> (usize::BITS - bits))
            .collect();
        let tw = (0..n / 2)
            .map(|k| {
                let a = -2.0 * PI * k as f64 / n as f64;
                (a.cos(), a.sin())
            })
            .collect();
        Self { n, tw, rev }
    }
    fn run(&self, re: &mut [f64], im: &mut [f64]) {
        let n = self.n;
        for i in 0..n {
            let j = self.rev[i];
            if j > i {
                re.swap(i, j);
                im.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= n {
            let step = n / len;
            for s in (0..n).step_by(len) {
                for k in 0..len / 2 {
                    let (wr, wi) = self.tw[k * step];
                    let (a, b) = (s + k, s + k + len / 2);
                    let xr = re[b] * wr - im[b] * wi;
                    let xi = re[b] * wi + im[b] * wr;
                    re[b] = re[a] - xr;
                    im[b] = im[a] - xi;
                    re[a] += xr;
                    im[a] += xi;
                }
            }
            len <<= 1;
        }
    }
}

pub struct Dct {
    n: usize,
    fft: Fft,
    cos: Vec<f64>,
    sin: Vec<f64>,
}

impl Dct {
    pub fn new(n: usize) -> Self {
        let (cos, sin): (Vec<f64>, Vec<f64>) = (0..n)
            .map(|k| {
                let a = PI * k as f64 / (2.0 * n as f64);
                (a.cos(), a.sin())
            })
            .unzip();
        Self {
            n,
            fft: Fft::new(n),
            cos,
            sin,
        }
    }

    pub fn forward(&self, x: &[f64]) -> Vec<f64> {
        let n = self.n;
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        for i in 0..n / 2 {
            re[i] = x[2 * i];
            re[n - 1 - i] = x[2 * i + 1];
        }
        self.fft.run(&mut re, &mut im);
        (0..n)
            .map(|k| re[k] * self.cos[k] + im[k] * self.sin[k])
            .collect()
    }

    pub fn inverse(&self, c: &[f64]) -> Vec<f64> {
        let n = self.n;
        let mut re = vec![0.0; n];
        let mut im = vec![0.0; n];
        re[0] = c[0];
        for k in 1..n {
            let (a, b) = (c[k], -c[n - k]);
            re[k] = a * self.cos[k] - b * self.sin[k];
            im[k] = -(a * self.sin[k] + b * self.cos[k]);
        }
        self.fft.run(&mut re, &mut im);
        let mut y = vec![0.0; n];
        for i in 0..n / 2 {
            y[2 * i] = re[i] / n as f64;
            y[2 * i + 1] = re[n - 1 - i] / n as f64;
        }
        y
    }

    pub fn synth(&self, c: &[f64]) -> Vec<f64> {
        let h = self.n as f64 / 2.0;
        self.inverse(c).into_iter().map(|v| v * h).collect()
    }

    pub fn analyze(&self, x: &[f64]) -> Vec<f64> {
        let h = 2.0 / self.n as f64;
        self.forward(x).into_iter().map(|v| v * h).collect()
    }
}

pub struct Decoder {
    p: Params,
    version: Version,
    dct: Dct,
    prev: Vec<Vec<f64>>,
    first: bool,
}

impl Decoder {
    pub fn new(p: Params, version: Version) -> Self {
        let dct = Dct::new(p.frame_len);
        let prev = vec![vec![0.0; p.overlap]; p.channels];
        Self {
            p,
            version,
            dct,
            prev,
            first: true,
        }
    }

    pub fn block(&mut self, payload: &[u8]) -> Result<Vec<Vec<f64>>> {
        let p = &self.p;
        let n = p.frame_len;
        let qbits = if self.version == Version::V2 { 7 } else { 8 };
        let mut r = BitReader {
            data: payload,
            pos: 0,
        };
        r.bits(2)?;
        let mut out: Vec<Vec<f64>> = Vec::with_capacity(p.channels);
        for _ in 0..p.channels {
            let mut c = vec![0.0f64; n];
            c[0] = r.float()? * p.root;
            c[1] = r.float()? * p.root;
            let mut quant = Vec::with_capacity(p.num_bands());
            for _ in 0..p.num_bands() {
                quant.push(p.quant(r.bits(qbits)? as usize));
            }
            let (mut k, mut q) = (0usize, quant[0]);
            let mut i = 2;
            while i < n {
                let j = if r.bits(1)? == 1 {
                    i + RLE_LENGTHS[r.bits(4)? as usize] * 8
                } else {
                    i + 8
                }
                .min(n);
                let width = r.bits(4)?;
                if width == 0 {
                    i = j;
                    while p.bands[k] < i {
                        q = quant[k];
                        k += 1;
                    }
                    continue;
                }
                if self.version == Version::V2 {
                    for v in &mut c[i..j] {
                        *v = r.bits(width)? as f64;
                    }
                    while i < j {
                        if p.bands[k] == i {
                            q = quant[k];
                            k += 1;
                        }
                        if c[i] > 0.0 {
                            c[i] *= if r.bits(1)? == 1 { -q } else { q };
                        }
                        i += 1;
                    }
                } else {
                    while i < j {
                        if p.bands[k] == i {
                            q = quant[k];
                            k += 1;
                        }
                        let m = r.bits(width)? as f64;
                        c[i] = if m > 0.0 && r.bits(1)? == 1 {
                            -q * m
                        } else {
                            q * m
                        };
                        i += 1;
                    }
                }
            }
            c[0] *= 2.0;
            out.push(
                self.dct
                    .synth(&c)
                    .into_iter()
                    .map(|v| v * p.scale)
                    .collect(),
            );
        }
        let used = r.pos.div_ceil(32) * 32;
        ensure!(
            used == payload.len() * 8,
            "Bink Audio block size mismatch ({used} bits used, {} available)",
            payload.len() * 8
        );
        let chans = p.channels;
        let count = (p.overlap * chans) as f64;
        for (ch, o) in out.iter_mut().enumerate() {
            if !self.first {
                for (i, (v, prev)) in o.iter_mut().zip(&self.prev[ch]).enumerate() {
                    let j = (ch + i * chans) as f64;
                    *v = (prev * (count - j) + *v * j) / count;
                }
            }
            self.prev[ch].copy_from_slice(&o[n - p.overlap..]);
            o.truncate(p.hop());
        }
        self.first = false;
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Quality {
    pub noise: f64,
    pub floor: f64,
    pub tilt: f64,
    pub deadzone: f64,
}

pub const DEFAULT_QUALITY: u8 = 8;

impl Quality {
    pub fn from_level(level: u8) -> Self {
        let l = level.clamp(1, 10) as f64;
        Self {
            noise: 1.0 - 0.08 * l,
            floor: 3.0e-5 * (11.0 - l),
            tilt: 1.5 - 0.12 * l,
            deadzone: 0.62 - 0.01 * l,
        }
    }
}

pub struct Encoder {
    p: Params,
    version: Version,
    dct: Dct,
    q: Quality,
}

fn bits_for(v: u32) -> u32 {
    32 - v.leading_zeros()
}

impl Encoder {
    pub fn new(p: Params, version: Version, q: Quality) -> Self {
        let dct = Dct::new(p.frame_len);
        Self { p, version, dct, q }
    }

    pub fn block(&self, frames: &[Vec<f64>]) -> Vec<u8> {
        let p = &self.p;
        let n = p.frame_len;
        let qbits = if self.version == Version::V2 { 7 } else { 8 };
        let max_idx = 95usize;
        let mut w = BitWriter::default();
        w.put(0, 2);
        for x in frames {
            let scaled: Vec<f64> = x.iter().map(|v| v / p.scale).collect();
            let c = self.dct.analyze(&scaled);
            w.float(c[0] / (2.0 * p.root));
            w.float(c[1] / p.root);
            let mut idx = vec![0usize; p.num_bands()];
            let mut mags = vec![0u32; n];
            for (b, slot) in idx.iter_mut().enumerate() {
                let (lo, hi) = (p.bands[b], p.bands[b + 1]);
                if lo >= hi {
                    continue;
                }
                let e = c[lo..hi].iter().map(|v| v * v).sum::<f64>() / (hi - lo) as f64;
                let tilt = 1.0 + self.q.tilt * b as f64 / p.num_bands() as f64;
                let target = (e.sqrt() * self.q.noise * tilt)
                    .max(self.q.floor * p.root * 32768.0 / (n as f64).sqrt());
                let mut i = ((target / p.root).ln() / QUANT_STEP)
                    .round()
                    .clamp(0.0, max_idx as f64) as usize;
                let peak = c[lo..hi].iter().fold(0.0f64, |a, v| a.max(v.abs()));
                while i < max_idx && (peak / p.quant(i)).round() > 32767.0 {
                    i += 1;
                }
                *slot = i;
                let qv = p.quant(i);
                for m in lo..hi {
                    let v = c[m].abs() / qv;
                    mags[m] = if v < self.q.deadzone {
                        0
                    } else {
                        (v + 0.5 - (self.q.deadzone - 0.5).max(0.0))
                            .floor()
                            .max(1.0) as u32
                    }
                    .min(32767);
                }
            }
            for &i in &idx {
                w.put(i as u32, qbits);
            }
            for (i, j, width, rle) in self.segments(&mags) {
                match rle {
                    None => w.put(0, 1),
                    Some(t) => {
                        w.put(1, 1);
                        w.put(t as u32, 4);
                    }
                }
                w.put(width, 4);
                if width == 0 {
                    continue;
                }
                if self.version == Version::V2 {
                    for &m in &mags[i..j] {
                        w.put(m, width);
                    }
                    for m in i..j {
                        if mags[m] > 0 {
                            w.put((c[m] < 0.0) as u32, 1);
                        }
                    }
                } else {
                    for m in i..j {
                        w.put(mags[m], width);
                        if mags[m] > 0 {
                            w.put((c[m] < 0.0) as u32, 1);
                        }
                    }
                }
            }
        }
        w.align32();
        w.data
    }

    fn segments(&self, mags: &[u32]) -> Vec<(usize, usize, u32, Option<usize>)> {
        let n = self.p.frame_len;
        let units = (n - 2).div_ceil(8);
        let pos = |k: usize| (2 + k * 8).min(n);
        let unit_w: Vec<u32> = (0..units)
            .map(|k| {
                mags[pos(k)..pos(k + 1)]
                    .iter()
                    .map(|&m| bits_for(m))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let unit_nz: Vec<u64> = (0..units)
            .map(|k| mags[pos(k)..pos(k + 1)].iter().filter(|&&m| m > 0).count() as u64)
            .collect();
        let mut best = vec![u64::MAX; units + 1];
        let mut from = vec![(0usize, 0u32, None::<usize>); units + 1];
        best[0] = 0;
        let mut lens: Vec<(usize, Option<usize>)> = vec![(1, None)];
        lens.extend(RLE_LENGTHS.iter().enumerate().map(|(t, &l)| (l, Some(t))));
        for k in 0..units {
            if best[k] == u64::MAX {
                continue;
            }
            let i = pos(k);
            let (mut width, mut nz, mut covered) = (0u32, 0u64, k);
            for &(l, rle) in &lens {
                let end_k = (k + l).min(units);
                while covered < end_k {
                    width = width.max(unit_w[covered]);
                    nz += unit_nz[covered];
                    covered += 1;
                }
                let j = pos(end_k);
                let cost = 1
                    + if rle.is_some() { 4 } else { 0 }
                    + 4
                    + width as u64 * (j - i) as u64
                    + if width > 0 { nz } else { 0 };
                if best[k] + cost < best[end_k] {
                    best[end_k] = best[k] + cost;
                    from[end_k] = (k, width, rle);
                }
                if end_k == units {
                    break;
                }
            }
        }
        let mut out = Vec::new();
        let mut k = units;
        while k > 0 {
            let (pk, w, rle) = from[k];
            out.push((pos(pk), pos(k), w, rle));
            k = pk;
        }
        out.reverse();
        out
    }

    pub fn encode(&self, pcm: &[Vec<f32>]) -> Vec<Vec<u8>> {
        let p = &self.p;
        let len = pcm.iter().map(|c| c.len()).max().unwrap_or(0);
        let blocks = len.div_ceil(p.hop()).max(1);
        (0..blocks)
            .map(|b| {
                let start = b * p.hop();
                let frames: Vec<Vec<f64>> = pcm
                    .iter()
                    .map(|ch| {
                        (0..p.frame_len)
                            .map(|i| ch.get(start + i).copied().unwrap_or(0.0) as f64)
                            .collect()
                    })
                    .collect();
                self.block(&frames)
            })
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Stream {
    pub channels: u8,
    pub rate: u32,
    pub samples: u32,
    pub blocks: Vec<Vec<u8>>,
}

impl Stream {
    pub fn hop(&self) -> usize {
        Params::new(self.rate, self.channels as usize)
            .map(|p| p.hop())
            .unwrap_or(1920)
    }

    fn escaped_last(&self) -> bool {
        let hop = self.hop();
        let last = self.blocks.len().saturating_sub(1);
        (self.samples as usize).saturating_sub(hop * last) < hop
    }

    fn block_sizes(&self) -> Vec<usize> {
        let last = self.blocks.len().saturating_sub(1);
        let esc = self.escaped_last();
        self.blocks
            .iter()
            .enumerate()
            .map(|(i, b)| b.len() + if i == last && esc { 8 } else { 4 })
            .collect()
    }

    pub fn header(&self, template: Option<&[u8]>) -> Vec<u8> {
        let max_payload = self.blocks.iter().map(|b| b.len()).max().unwrap_or(0) as u16;
        let mut h = template.map(|t| t[..28].to_vec()).unwrap_or_else(|| {
            let mut v = vec![0u8; 28];
            v[..4].copy_from_slice(b"ABEU");
            v[4] = 1;
            v[18..20].copy_from_slice(&1u16.to_le_bytes());
            v[26..28].copy_from_slice(&1u16.to_le_bytes());
            v
        });
        let total = 28 + 2 * self.blocks.len() + self.block_sizes().iter().sum::<usize>();
        h[5] = self.channels;
        h[8..12].copy_from_slice(&self.rate.to_le_bytes());
        h[12..16].copy_from_slice(&self.samples.to_le_bytes());
        h[16..18].copy_from_slice(&max_payload.to_le_bytes());
        h[20..24].copy_from_slice(&(total as u32).to_le_bytes());
        h
    }

    fn packed_bounds(&self) -> Vec<usize> {
        let mut bounds = vec![0usize];
        let mut acc = 15usize;
        for (i, sz) in self.block_sizes().iter().enumerate() {
            if i > 0 && acc + sz + 2 > MAX_CHUNK_BYTES {
                bounds.push(i);
                acc = 15;
            }
            acc += sz + 2;
        }
        bounds
    }

    pub fn chunk_count(&self, original: usize) -> usize {
        let packed = self.packed_bounds().len();
        packed.max(original.min(self.blocks.len())).max(1)
    }

    pub fn chunks(&self, count: usize) -> Vec<Vec<u8>> {
        let hop = self.hop();
        let sizes = self.block_sizes();
        let total: usize = sizes.iter().sum();
        let count = count.clamp(1, self.blocks.len().max(1));
        let mut bounds = self.packed_bounds();
        if bounds.len() != count {
            bounds = vec![0usize];
            let mut acc = 0usize;
            for (i, s) in sizes.iter().enumerate() {
                acc += s;
                let want = total * bounds.len() / count;
                if bounds.len() < count
                    && acc >= want
                    && i + 1 < sizes.len()
                    && sizes.len() - (i + 1) >= count - bounds.len()
                {
                    bounds.push(i + 1);
                }
            }
            while bounds.len() < count {
                let last = *bounds.last().unwrap();
                bounds.push(last + 1);
            }
        }
        bounds.push(self.blocks.len());
        let last = self.blocks.len().saturating_sub(1);
        let esc = self.escaped_last();
        let mut out = Vec::with_capacity(count);
        for w in bounds.windows(2) {
            let (lo, hi) = (w[0], w[1]);
            let mut o = Vec::new();
            o.extend_from_slice(b"SEEK");
            o.push(0);
            o.extend_from_slice(&(hop as u16).to_le_bytes());
            o.extend_from_slice(&((lo * hop) as u32).to_le_bytes());
            o.extend_from_slice(&((hi - lo) as u32).to_le_bytes());
            o.extend_from_slice(&0u16.to_le_bytes());
            for s in &sizes[lo..hi.saturating_sub(1).max(lo)] {
                o.extend_from_slice(&(*s as u16).to_le_bytes());
            }
            for i in lo..hi {
                let b = &self.blocks[i];
                o.extend_from_slice(&BLOCK_MARKER.to_le_bytes());
                if i == last && esc {
                    o.extend_from_slice(&0xFFFFu16.to_le_bytes());
                    o.extend_from_slice(&(b.len() as u16).to_le_bytes());
                    o.extend_from_slice(
                        &((self.samples as usize - hop * last) as u16).to_le_bytes(),
                    );
                } else {
                    o.extend_from_slice(&(b.len() as u16).to_le_bytes());
                }
                o.extend_from_slice(b);
            }
            out.push(o);
        }
        out
    }

    pub fn chunk_starts(&self, count: usize) -> Vec<u32> {
        self.chunks(count)
            .iter()
            .map(|c| u32::from_le_bytes(c[7..11].try_into().unwrap()))
            .collect()
    }

    pub fn parse(header: &[u8], data: &[u8]) -> Result<Self> {
        ensure!(
            header.len() >= 28 && &header[..4] == b"ABEU",
            "not a UE Bink Audio header"
        );
        let channels = header[5];
        let rate = u32::from_le_bytes(header[8..12].try_into()?);
        let samples = u32::from_le_bytes(header[12..16].try_into()?);
        let mut blocks = Vec::new();
        let mut p = 0usize;
        while p + 4 <= data.len() {
            if &data[p..p + 4] == b"SEEK" {
                ensure!(p + 15 <= data.len(), "truncated seek table");
                let count = u32::from_le_bytes(data[p + 11..p + 15].try_into()?) as usize;
                p += 15 + 2 * count;
                continue;
            }
            if u16::from_le_bytes([data[p], data[p + 1]]) != BLOCK_MARKER {
                bail!("bad Bink Audio block marker at {p}");
            }
            let mut size = u16::from_le_bytes([data[p + 2], data[p + 3]]) as usize;
            let mut hdr = 4;
            if size == 0xFFFF {
                size = u16::from_le_bytes([data[p + 4], data[p + 5]]) as usize;
                hdr = 8;
            }
            ensure!(
                p + hdr + size <= data.len(),
                "Bink Audio block is truncated"
            );
            blocks.push(data[p + hdr..p + hdr + size].to_vec());
            p += hdr + size;
        }
        ensure!(!blocks.is_empty(), "Bink Audio stream has no blocks");
        Ok(Self {
            channels,
            rate,
            samples,
            blocks,
        })
    }

    pub fn decode(&self) -> Result<Vec<Vec<f32>>> {
        let p = Params::new(self.rate, self.channels as usize)?;
        let mut dec = Decoder::new(p, Version::V2);
        let mut out = vec![Vec::with_capacity(self.samples as usize); self.channels as usize];
        for b in &self.blocks {
            for (ch, s) in dec.block(b)?.into_iter().enumerate() {
                out[ch].extend(s.into_iter().map(|v| v as f32));
            }
        }
        for ch in out.iter_mut() {
            ch.truncate(self.samples as usize);
        }
        Ok(out)
    }

    pub fn encode(pcm: &[Vec<f32>], rate: u32, quality: Quality) -> Result<Self> {
        let p = Params::new(rate, pcm.len())?;
        let samples = pcm.iter().map(|c| c.len()).max().unwrap_or(0);
        ensure!(samples > 0, "the audio is empty");
        let enc = Encoder::new(p, Version::V2, quality);
        let blocks = enc.encode(pcm);
        ensure!(
            blocks.iter().all(|b| b.len() < 0xFFFF),
            "a Bink Audio block is too large"
        );
        Ok(Self {
            channels: pcm.len() as u8,
            rate,
            samples: samples as u32,
            blocks,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(rate: u32, n: usize) -> Vec<f32> {
        let mut seed = 12345u64;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                let noise = ((seed >> 33) as f64 / (1u64 << 31) as f64 - 0.5) * 0.05;
                let t = i as f64 / rate as f64;
                (0.4 * (2.0 * PI * 330.0 * t).sin() * (1.0 - t / 2.0)
                    + 0.15 * (2.0 * PI * 3100.0 * t).sin()
                    + noise) as f32
            })
            .collect()
    }

    fn snr(a: &[f32], b: &[f32]) -> f64 {
        let (mut sig, mut err) = (0.0f64, 0.0f64);
        for (x, y) in a.iter().zip(b) {
            sig += (*x as f64).powi(2);
            err += (*x as f64 - *y as f64).powi(2);
        }
        10.0 * (sig / err).log10()
    }

    #[test]
    fn dct_round_trip() {
        let d = Dct::new(64);
        let x: Vec<f64> = (0..64).map(|i| ((i * 7 % 13) as f64 - 6.0) / 3.0).collect();
        let y = d.synth(&d.analyze(&x));
        for (a, b) in x.iter().zip(&y) {
            assert!((a - b).abs() < 1e-9, "{a} vs {b}");
        }
    }

    #[test]
    fn codec_round_trip() {
        let rate = 48000;
        let n = 48000;
        let pcm: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / rate as f64;
                (0.3 * (2.0 * PI * 220.0 * t).sin() + 0.1 * (2.0 * PI * 1870.0 * t).sin()) as f32
            })
            .collect();
        let s = Stream::encode(std::slice::from_ref(&pcm), rate, Quality::from_level(7)).unwrap();
        let data = s.chunks(2).concat();
        let back = Stream::parse(&s.header(None), &data).unwrap();
        assert_eq!(back.blocks.len(), s.blocks.len());
        let dec = back.decode().unwrap();
        assert_eq!(dec[0].len(), n);
        let snr = snr(&pcm, &dec[0]);
        assert!(snr > 15.0, "snr {snr}");
    }

    #[test]
    fn stereo_round_trip() {
        for rate in [48000, 32000, 16000] {
            let l = tone(rate, rate as usize * 3 / 2);
            let r: Vec<f32> = l.iter().map(|v| -0.5 * v).collect();
            let s = Stream::encode(&[l.clone(), r.clone()], rate, Quality::from_level(8)).unwrap();
            let back = Stream::parse(&s.header(None), &s.chunks(1).concat()).unwrap();
            let dec = back.decode().unwrap();
            assert_eq!(dec.len(), 2);
            assert_eq!(dec[1].len(), r.len());
            assert!(
                snr(&l, &dec[0]) > 15.0 && snr(&r, &dec[1]) > 15.0,
                "rate {rate}"
            );
        }
    }

    #[test]
    fn both_versions_decode() {
        let pcm = tone(48000, 96000);
        for v in [Version::V2, Version::V1] {
            let p = Params::new(48000, 1).unwrap();
            let blocks = Encoder::new(p.clone(), v, Quality::from_level(9))
                .encode(std::slice::from_ref(&pcm));
            let mut dec = Decoder::new(p, v);
            for (i, b) in blocks.iter().enumerate() {
                if let Err(e) = dec.block(b) {
                    panic!("{v:?} block {i} of {} bytes: {e}", b.len());
                }
            }
        }
    }

    #[test]
    #[ignore]
    fn ffmpeg_fixture() {
        let rate: u32 = std::env::var("FIX_RATE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(48000);
        let n = rate as usize * 2;
        let pcm = tone(rate, n);
        let p = Params::new(rate, 1).unwrap();
        let blocks = Encoder::new(p.clone(), Version::V1, Quality::from_level(9))
            .encode(std::slice::from_ref(&pcm));
        let mut f = Vec::new();
        f.extend_from_slice(b"1FCB");
        f.extend_from_slice(&[1, 1]);
        f.extend_from_slice(&(rate as u16).to_le_bytes());
        f.extend_from_slice(&(n as u32).to_le_bytes());
        f.extend_from_slice(&[0u8; 12]);
        for b in &blocks {
            f.extend_from_slice(&BLOCK_MARKER.to_le_bytes());
            f.extend_from_slice(&(b.len() as u16).to_le_bytes());
            f.extend_from_slice(b);
        }
        let mut dec = Decoder::new(p, Version::V1);
        let mut out = Vec::new();
        for b in &blocks {
            out.extend(dec.block(b).unwrap()[0].iter().map(|v| *v as f32));
        }
        let dir = std::env::temp_dir();
        let raw = |v: &[f32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
        std::fs::write(dir.join("famswap_fixture.binka"), &f).unwrap();
        std::fs::write(dir.join("famswap_fixture.f32"), raw(&out)).unwrap();
    }
}
