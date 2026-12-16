use anyhow::{Context, Result, bail, ensure};
use std::path::Path;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

pub const EXTS: &[&str] = &["wav", "flac", "ogg", "mp3"];

pub struct Audio {
    pub rate: u32,
    pub channels: Vec<Vec<f32>>,
}

impl Audio {
    pub fn len(&self) -> usize {
        self.channels.iter().map(|c| c.len()).max().unwrap_or(0)
    }
    pub fn duration(&self) -> f64 {
        self.len() as f64 / self.rate.max(1) as f64
    }
    pub fn peak(&self) -> f32 {
        self.channels
            .iter()
            .flatten()
            .fold(0.0f32, |a, v| a.max(v.abs()))
    }
    pub fn clipped(&self) -> bool {
        let mut run = 0;
        for i in 0..self.len() {
            if self
                .channels
                .iter()
                .any(|c| c.get(i).is_some_and(|v| v.abs() >= 0.999))
            {
                run += 1;
                if run >= 4 {
                    return true;
                }
            } else {
                run = 0;
            }
        }
        false
    }
}

pub fn load(path: &Path) -> Result<Audio> {
    let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(e) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(e);
    }
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .with_context(|| format!("{}: unsupported or broken audio file", path.display()))?;
    let track = format
        .default_track(TrackType::Audio)
        .context("no audio track")?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .context("no audio track")?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .context("unsupported audio codec")?;
    let mut rate = 0u32;
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut buf: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e).context("read audio"),
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(b) => b,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(e).context("decode audio"),
        };
        let n = decoded.spec().channels().count().max(1);
        rate = decoded.spec().rate();
        if channels.is_empty() {
            channels = vec![Vec::new(); n];
        }
        ensure!(
            channels.len() == n,
            "the channel count changes inside the file"
        );
        buf.resize(decoded.samples_interleaved(), 0.0);
        decoded.copy_to_slice_interleaved(&mut buf);
        for frame in buf.chunks(n) {
            for (c, v) in frame.iter().enumerate() {
                channels[c].push(*v);
            }
        }
    }
    if channels.is_empty() || channels[0].is_empty() || rate == 0 {
        bail!("{}: no audio samples", path.display());
    }
    Ok(Audio { rate, channels })
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        let px = std::f64::consts::PI * x;
        px.sin() / px
    }
}

pub fn resample(src: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || src.is_empty() {
        return src.to_vec();
    }
    const HALF: i64 = 24;
    let ratio = to as f64 / from as f64;
    let cutoff = ratio.min(1.0) * 0.96;
    let out_len = ((src.len() as f64) * ratio).round() as usize;
    let window = |x: f64| {
        let t = x / (HALF as f64 + 1.0);
        if t.abs() >= 1.0 {
            0.0
        } else {
            0.42 + 0.5 * (std::f64::consts::PI * t).cos()
                + 0.08 * (2.0 * std::f64::consts::PI * t).cos()
        }
    };
    (0..out_len)
        .map(|n| {
            let pos = n as f64 / ratio;
            let center = pos.floor() as i64;
            let mut acc = 0.0;
            let mut norm = 0.0;
            for k in center - HALF..=center + HALF {
                let d = pos - k as f64;
                let w = cutoff * sinc(cutoff * d) * window(d);
                norm += w;
                if k >= 0 && (k as usize) < src.len() {
                    acc += src[k as usize] as f64 * w;
                }
            }
            (if norm.abs() > 1e-9 { acc / norm } else { 0.0 }) as f32
        })
        .collect()
}

pub fn conform(a: &Audio, channels: usize, rate: u32) -> Vec<Vec<f32>> {
    let len = a.len();
    let mixed: Vec<Vec<f32>> = match (a.channels.len(), channels) {
        (n, m) if n == m => a.channels.clone(),
        (_, 1) => vec![
            (0..len)
                .map(|i| {
                    a.channels
                        .iter()
                        .map(|c| c.get(i).copied().unwrap_or(0.0))
                        .sum::<f32>()
                        / a.channels.len() as f32
                })
                .collect(),
        ],
        (1, m) => vec![a.channels[0].clone(); m],
        (_, m) => (0..m)
            .map(|c| a.channels[c.min(a.channels.len() - 1)].clone())
            .collect(),
    };
    mixed.iter().map(|c| resample(c, a.rate, rate)).collect()
}

pub fn write_wav(path: &Path, channels: &[Vec<f32>], rate: u32) -> Result<()> {
    let n = channels.len().max(1);
    let len = channels.iter().map(|c| c.len()).max().unwrap_or(0);
    let data_len = (len * n * 2) as u32;
    let mut o = Vec::with_capacity(44 + data_len as usize);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + data_len).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&(n as u16).to_le_bytes());
    o.extend_from_slice(&rate.to_le_bytes());
    o.extend_from_slice(&(rate * n as u32 * 2).to_le_bytes());
    o.extend_from_slice(&(n as u16 * 2).to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..len {
        for c in channels {
            let v = (c.get(i).copied().unwrap_or(0.0).clamp(-1.0, 1.0) * 32767.0).round() as i16;
            o.extend_from_slice(&v.to_le_bytes());
        }
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(path, o)?;
    Ok(())
}

pub fn waveform(channels: &[Vec<f32>], w: u32, h: u32) -> image::RgbaImage {
    let len = channels.iter().map(|c| c.len()).max().unwrap_or(0).max(1);
    let mut img = image::RgbaImage::new(w, h);
    let mid = h as f32 / 2.0;
    for x in 0..w {
        let a = len * x as usize / w as usize;
        let b = (len * (x as usize + 1) / w as usize).max(a + 1).min(len);
        let (mut lo, mut hi) = (0.0f32, 0.0f32);
        for c in channels {
            for v in c.get(a..b.min(c.len())).unwrap_or(&[]) {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
        }
        let y0 = (mid - hi.clamp(-1.0, 1.0) * mid).floor().max(0.0) as u32;
        let y1 = (mid - lo.clamp(-1.0, 1.0) * mid).ceil().min(h as f32 - 1.0) as u32;
        for y in y0..=y1.max(y0) {
            img.put_pixel(x, y, image::Rgba([255, 120, 180, 255]));
        }
        img.put_pixel(x, mid as u32, image::Rgba([255, 120, 180, 160]));
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resample_keeps_tone() {
        let from = 44100;
        let to = 48000;
        let src: Vec<f32> = (0..44100)
            .map(|i| {
                (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / from as f64).sin() as f32 * 0.5
            })
            .collect();
        let out = resample(&src, from, to);
        assert_eq!(out.len(), 48000);
        let expect = |i: usize| {
            (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / to as f64).sin() as f32 * 0.5
        };
        let err = (1000..47000)
            .map(|i| (out[i] - expect(i)).abs())
            .fold(0.0f32, f32::max);
        assert!(err < 0.01, "max error {err}");
    }
}
