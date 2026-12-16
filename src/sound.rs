use crate::binka::Stream;
use crate::util::*;
use crate::zen::ZenPackage;
use anyhow::{Context, Result, bail, ensure};

const PROP_ENVELOPE: usize = 12;
const PROP_CHANNELS: usize = 22;
const PROP_RATE: usize = 23;
const PROP_SOUND_CLASS: usize = 27;
const PROP_DURATION: usize = 39;
const PROP_TOTAL_SAMPLES: usize = 41;
const PROP_TIMESTAMP: usize = 51;
pub const ENVELOPE_FRAME: usize = 1024;
const ENVELOPE_ATTACK_MS: f64 = 10.0;
const ENVELOPE_RELEASE_MS: f64 = 100.0;
const ANALOG_TIME_CONSTANT: f64 = 1.002_397_95;
const BULK_ENTRY: usize = 32;
const SUMMARY_OFFSETS: usize = 24;

#[derive(Clone, Debug)]
pub struct SoundWave {
    pub channels: i32,
    pub rate: i32,
    pub duration: f32,
    pub total_samples: f32,
    pub envelope: Option<Vec<(f32, f32)>>,
    pub ueba: Vec<u8>,
    pub chunk_count: usize,
    sound_class: i32,
    timestamp: Option<Vec<u8>>,
    header_frags: Vec<u8>,
    props: Vec<usize>,
    tail: Vec<u8>,
    tail_ueba: usize,
}

fn read_frags(r: &mut Rd) -> Result<(Vec<usize>, bool)> {
    let mut idx = Vec::new();
    let mut next = 0usize;
    let mut zeros = false;
    loop {
        let v = r.u16()?;
        let skip = (v & 0x7f) as usize;
        zeros |= v & 0x80 != 0;
        let n = (v >> 9) as usize;
        next += skip;
        idx.extend(next..next + n);
        next += n;
        if v & 0x100 != 0 {
            return Ok((idx, zeros));
        }
    }
}

pub fn is_sound(pkg: &ZenPackage) -> bool {
    pkg.names.iter().any(|n| n == "BINKA")
}

impl SoundWave {
    pub fn parse(d: &[u8], pkg: &ZenPackage) -> Result<Self> {
        ensure!(is_sound(pkg), "not a Bink Audio sound");
        ensure!(
            pkg.exports.len() == 1 && pkg.bulk.len() >= 2,
            "unsupported SoundWave package layout ({} exports, {} bulk entries)",
            pkg.exports.len(),
            pkg.bulk.len()
        );
        let (es, ee) = pkg.export_range(0);
        let ex = &d[es..ee];
        let mut r = Rd::new(ex);
        let (props, zeros) = read_frags(&mut r)?;
        ensure!(!zeros, "unsupported SoundWave property layout");
        let mut s = Self {
            channels: 0,
            rate: 0,
            duration: 0.0,
            total_samples: 0.0,
            envelope: None,
            ueba: Vec::new(),
            chunk_count: pkg.bulk.len() - 1,
            sound_class: 0,
            timestamp: None,
            header_frags: ex[..r.pos].to_vec(),
            props: props.clone(),
            tail: Vec::new(),
            tail_ueba: 0,
        };
        for p in &props {
            match *p {
                PROP_ENVELOPE => {
                    let n = r.i32()?;
                    ensure!((0..10_000_000).contains(&n), "bad envelope size");
                    let mut env = Vec::with_capacity(n as usize);
                    for _ in 0..n {
                        let (mut amp, mut time) = (0.0f32, 0.0f32);
                        match r.u16()? {
                            0x0500 => {
                                amp = f32::from_bits(r.u32()?);
                                time = f32::from_bits(r.u32()?);
                            }
                            0x0580 => {
                                let mask = r.u8()?;
                                if mask & 1 == 0 {
                                    amp = f32::from_bits(r.u32()?);
                                }
                                if mask & 2 == 0 {
                                    time = f32::from_bits(r.u32()?);
                                }
                            }
                            h => bail!("unsupported envelope entry layout {h:#x}"),
                        }
                        env.push((amp, time));
                    }
                    s.envelope = Some(env);
                }
                PROP_CHANNELS => s.channels = r.i32()?,
                PROP_RATE => s.rate = r.i32()?,
                PROP_SOUND_CLASS => s.sound_class = r.i32()?,
                PROP_DURATION => s.duration = f32::from_bits(r.u32()?),
                PROP_TOTAL_SAMPLES => s.total_samples = f32::from_bits(r.u32()?),
                PROP_TIMESTAMP => {
                    let start = r.pos;
                    match r.u16()? {
                        0x0300 => {
                            r.bytes(8)?;
                        }
                        0x0380 => {
                            r.u8()?;
                        }
                        h => {
                            bail!("unsupported struct layout {h:#x} in property #{PROP_TIMESTAMP}")
                        }
                    }
                    s.timestamp = Some(ex[start..r.pos].to_vec());
                }
                other => bail!("unsupported SoundWave property #{other}"),
            }
        }
        s.tail = ex[r.pos..].to_vec();
        let h = crate::zen::find(&s.tail, b"ABEU").context("Bink Audio header not found")?;
        let k = s.chunk_count;
        ensure!(
            h >= 36 && h + 36 + 20 * k <= s.tail.len(),
            "unexpected stream chunk layout"
        );
        let u = |o: usize| u32::from_le_bytes(s.tail[o..o + 4].try_into().unwrap());
        ensure!(
            u(h - 20) as usize == k + 1
                && u(h - 8) == 5
                && u(h - 4) == 0
                && u(h + 28) == 28
                && u(h + 32) == 28,
            "unexpected stream chunk layout"
        );
        for i in 0..k {
            let c = h + 36 + 20 * i;
            let size = pkg.bulk[i + 1].serial_size as u32;
            ensure!(
                u(c) == 3 && u(c + 4) as usize == i + 1 && u(c + 8) == size && u(c + 12) == size,
                "unexpected streamed chunk table"
            );
        }
        ensure!(
            pkg.bulk[0].serial_offset as usize == r.pos + h,
            "inline header offset mismatch"
        );
        s.tail_ueba = h;
        s.ueba = s.tail[h..h + 28].to_vec();
        Ok(s)
    }

    pub fn read_stream(&self, pkg: &ZenPackage, ubulk: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for b in &pkg.bulk[1..] {
            let (o, n) = (b.serial_offset as usize, b.serial_size as usize);
            ensure!(o + n <= ubulk.len(), "audio data is truncated");
            out.extend_from_slice(&ubulk[o..o + n]);
        }
        Ok(out)
    }

    pub fn decode_from(&self, pkg: &ZenPackage, ubulk: &[u8]) -> Result<Vec<Vec<f32>>> {
        Stream::parse(&self.ueba, &self.read_stream(pkg, ubulk)?)?.decode()
    }

    pub fn rebuild(
        &self,
        d: &[u8],
        pkg: &ZenPackage,
        s: &Stream,
        envelope: Option<&[(f32, f32)]>,
    ) -> Result<(Vec<u8>, Vec<u8>)> {
        let duration = s.samples as f32 / s.rate as f32;
        let mut ex = self.header_frags.clone();
        for p in &self.props {
            match *p {
                PROP_ENVELOPE => {
                    let env = envelope
                        .or(self.envelope.as_deref())
                        .context("missing envelope")?;
                    put_i32(&mut ex, env.len() as i32);
                    for &(a, t) in env {
                        if a != 0.0 && t != 0.0 {
                            ex.extend_from_slice(&0x0500u16.to_le_bytes());
                            put_u32(&mut ex, a.to_bits());
                            put_u32(&mut ex, t.to_bits());
                        } else {
                            ex.extend_from_slice(&0x0580u16.to_le_bytes());
                            ex.push((a == 0.0) as u8 | ((t == 0.0) as u8) << 1);
                            if a != 0.0 {
                                put_u32(&mut ex, a.to_bits());
                            }
                            if t != 0.0 {
                                put_u32(&mut ex, t.to_bits());
                            }
                        }
                    }
                }
                PROP_CHANNELS => put_i32(&mut ex, s.channels as i32),
                PROP_RATE => put_i32(&mut ex, s.rate as i32),
                PROP_SOUND_CLASS => put_i32(&mut ex, self.sound_class),
                PROP_DURATION => put_u32(&mut ex, duration.to_bits()),
                PROP_TOTAL_SAMPLES => put_u32(&mut ex, (duration * s.rate as f32).to_bits()),
                PROP_TIMESTAMP => {
                    ex.extend_from_slice(self.timestamp.as_deref().unwrap_or_default())
                }
                _ => unreachable!(),
            }
        }
        let props_len = ex.len();
        let n = s.chunk_count(self.chunk_count);
        let chunks = s.chunks(n);
        let starts = s.chunk_starts(n);
        let h = self.tail_ueba;
        let k = self.chunk_count;
        let mut tail = self.tail[..h + 36].to_vec();
        let mut hasher = blake3::Hasher::new();
        for c in &chunks {
            hasher.update(c);
        }
        tail[h - 36..h - 20].copy_from_slice(&hasher.finalize().as_bytes()[..16]);
        tail[h - 20..h - 16].copy_from_slice(&(n as u32 + 1).to_le_bytes());
        tail[h..h + 28].copy_from_slice(&s.header(Some(&self.ueba)));
        let template = &self.tail[h + 36..h + 56];
        for (i, c) in chunks.iter().enumerate() {
            let mut entry = template.to_vec();
            entry[4..8].copy_from_slice(&(i as u32 + 1).to_le_bytes());
            entry[8..12].copy_from_slice(&(c.len() as u32).to_le_bytes());
            entry[12..16].copy_from_slice(&(c.len() as u32).to_le_bytes());
            entry[16..20].copy_from_slice(&starts[i].to_le_bytes());
            tail.extend_from_slice(&entry);
        }
        tail.extend_from_slice(&self.tail[h + 36 + 20 * k..]);
        ex.extend_from_slice(&tail);

        let mut hdr = d[..pkg.header_size].to_vec();
        let map = pkg.bulk[0].pos;
        let last = pkg.bulk[k].pos;
        let entry_template = hdr[last..last + BULK_ENTRY].to_vec();
        let mut entries = Vec::with_capacity((n + 1) * BULK_ENTRY);
        entries.extend_from_slice(&hdr[map..map + BULK_ENTRY]);
        let mut offset = 0i64;
        for c in &chunks {
            let mut e = entry_template.clone();
            e[0..8].copy_from_slice(&offset.to_le_bytes());
            e[16..24].copy_from_slice(&(c.len() as i64).to_le_bytes());
            entries.extend_from_slice(&e);
            offset += c.len() as i64;
        }
        entries[0..8].copy_from_slice(&((props_len + h) as i64).to_le_bytes());
        let old_len = (k + 1) * BULK_ENTRY;
        hdr.splice(map..map + old_len, entries);
        let delta = (n as i64 - k as i64) * BULK_ENTRY as i64;
        if delta != 0 {
            let size_at = map - 8;
            ensure!(
                u64::from_le_bytes(hdr[size_at..map].try_into()?) == old_len as u64,
                "unexpected bulk data map size"
            );
            hdr[size_at..map].copy_from_slice(&(((n + 1) * BULK_ENTRY) as u64).to_le_bytes());
            let header_size = pkg.header_size as i64 + delta;
            hdr[4..8].copy_from_slice(&(header_size as u32).to_le_bytes());
            for o in (SUMMARY_OFFSETS..SUMMARY_OFFSETS + 4 * 9).step_by(4) {
                let v = i32::from_le_bytes(hdr[o..o + 4].try_into()?) as i64;
                ensure!(
                    v as usize >= map + old_len,
                    "unexpected package header layout"
                );
                hdr[o..o + 4].copy_from_slice(&((v + delta) as i32).to_le_bytes());
            }
        }
        let e = (pkg.exports[0].entry_pos as i64 + delta) as usize + 8;
        hdr[e..e + 8].copy_from_slice(&(ex.len() as u64).to_le_bytes());

        let (es, ee) = pkg.export_range(0);
        ensure!(es == pkg.header_size, "unexpected export layout");
        let mut out = Vec::with_capacity(hdr.len() + ex.len() + d.len() - ee);
        out.extend_from_slice(&hdr);
        out.extend_from_slice(&ex);
        out.extend_from_slice(&d[ee..]);
        Ok((out, chunks.concat()))
    }
}

const VOICE_MAGIC: &[u8; 4] = b"FSV1";

pub struct Voice {
    pub stream: Stream,
    pub envelope: Vec<(f32, f32)>,
}

impl Voice {
    pub fn encode(pcm: &[Vec<f32>], rate: u32, quality: u8) -> Result<Self> {
        let stream = Stream::encode(pcm, rate, crate::binka::Quality::from_level(quality))?;
        Ok(Self {
            envelope: envelope(pcm, rate),
            stream,
        })
    }

    pub fn silence(channels: usize, rate: u32, samples: usize) -> Result<Self> {
        Self::encode(&vec![vec![0.0f32; samples.max(1)]; channels], rate, 1)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let data = self.stream.chunks(1).concat();
        let mut o = Vec::with_capacity(40 + data.len() + self.envelope.len() * 8);
        o.extend_from_slice(VOICE_MAGIC);
        o.extend_from_slice(&self.stream.header(None));
        put_u32(&mut o, data.len() as u32);
        o.extend_from_slice(&data);
        put_u32(&mut o, self.envelope.len() as u32);
        for &(a, t) in &self.envelope {
            put_u32(&mut o, a.to_bits());
            put_u32(&mut o, t.to_bits());
        }
        o
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        ensure!(
            b.len() >= 40 && &b[..4] == VOICE_MAGIC,
            "not a FamSwap voice blob"
        );
        let mut r = Rd::new(b);
        r.bytes(4)?;
        let header = r.bytes(28)?.to_vec();
        let n = r.u32()? as usize;
        let stream = Stream::parse(&header, r.bytes(n)?)?;
        let e = r.u32()? as usize;
        let mut envelope = Vec::with_capacity(e);
        for _ in 0..e {
            envelope.push((f32::from_bits(r.u32()?), f32::from_bits(r.u32()?)));
        }
        Ok(Self { stream, envelope })
    }
}

pub fn envelope(pcm: &[Vec<f32>], rate: u32) -> Vec<(f32, f32)> {
    let len = pcm.iter().map(|c| c.len()).max().unwrap_or(0);
    let coef = |ms: f64| (-ANALOG_TIME_CONSTANT / (ms * 0.001 * rate as f64)).exp();
    let (ga, gr) = (coef(ENVELOPE_ATTACK_MS), coef(ENVELOPE_RELEASE_MS));
    let mut env = 0.0f64;
    let mut out = vec![(0.0f32, 0.0f32)];
    let mut i = 0;
    while i < len {
        let end = (i + ENVELOPE_FRAME).min(len);
        for s in i..end {
            let x = pcm
                .iter()
                .map(|c| c.get(s).map(|v| v.abs()).unwrap_or(0.0) as f64)
                .fold(0.0, f64::max);
            let g = if x > env { ga } else { gr };
            env = g * env + (1.0 - g) * x;
        }
        out.push((env as f32, (end as f64 / rate as f64) as f32));
        i = end;
    }
    out.truncate(len.div_ceil(ENVELOPE_FRAME).max(1));
    out
}
