use crate::game::{CONTENT_ROOT, Game};
use crate::slots::Slot;
use serde::{Deserialize, Serialize};

pub const TABLE: &str = "Art/Character/Fam/Mouth/DA_FamMouthTable";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MouthTrack {
    pub video: String,
    pub canvas: [u32; 2],
    pub rect: [i32; 4],
    pub ys: Vec<i32>,
}

fn u32_at(d: &[u8], p: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?))
}
fn i32_at(d: &[u8], p: usize) -> Option<i32> {
    Some(i32::from_le_bytes(d.get(p..p + 4)?.try_into().ok()?))
}

fn record_at(d: &[u8], at: usize) -> Option<(MouthTrack, usize)> {
    let (cw, ch) = (u32_at(d, at)?, u32_at(d, at + 4)?);
    let (frames, fps) = (u32_at(d, at + 8)?, u32_at(d, at + 12)?);
    if !(256..=8192).contains(&cw) || !(256..=8192).contains(&ch) {
        return None;
    }
    if !(1..=100_000).contains(&frames) || !(1..=240).contains(&fps) {
        return None;
    }
    let mut p = at + 16 + 6;
    let n = i32_at(d, p)?;
    if !(0..=64).contains(&n) {
        return None;
    }
    p += 4 + 4 * n as usize;
    let rect_ok = |r: &[i32; 4]| {
        r[0] >= 0
            && r[1] >= 0
            && r[2] > 0
            && r[3] > 0
            && r[0] + r[2] <= cw as i32
            && r[1] + r[3] <= ch as i32
    };
    let rect = [
        i32_at(d, p)?,
        i32_at(d, p + 4)?,
        i32_at(d, p + 8)?,
        i32_at(d, p + 12)?,
    ];
    let rect2 = [
        i32_at(d, p + 16)?,
        i32_at(d, p + 20)?,
        i32_at(d, p + 24)?,
        i32_at(d, p + 28)?,
    ];
    if !rect_ok(&rect) || !rect_ok(&rect2) || u32_at(d, p + 32)? != frames {
        return None;
    }
    p += 36;
    let ys: Vec<i32> = (0..frames as usize)
        .map(|i| i32_at(d, p + i * 4))
        .collect::<Option<_>>()?;
    if ys.iter().any(|y| *y < 0 || *y + rect[3] > ch as i32) {
        return None;
    }
    let end = p + ys.len() * 4;
    let head = String::from_utf8_lossy(&d[..at]);
    let path = head.rsplit("/Game/").next()?;
    let video = path.split('\0').next()?.rsplit('.').next()?.to_string();
    let track = MouthTrack {
        video,
        canvas: [cw, ch],
        rect,
        ys,
    };
    Some((track, end))
}

pub fn parse(d: &[u8]) -> Vec<MouthTrack> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 16 < d.len() {
        match record_at(d, at) {
            Some((t, end)) => {
                out.push(t);
                at = end;
            }
            None => at += 1,
        }
    }
    out
}

pub fn discover(game: &Game) -> Vec<MouthTrack> {
    game.toc
        .find_file(&format!("{CONTENT_ROOT}{TABLE}.uasset"))
        .and_then(|i| game.toc.read_entry(i).ok())
        .map(|d| parse(&d))
        .unwrap_or_default()
}

impl MouthTrack {
    pub fn frames(&self) -> usize {
        self.ys.len()
    }

    pub fn rect_px(&self, frame: usize, w: u32, h: u32) -> [f64; 4] {
        let sx = w as f64 / self.canvas[0] as f64;
        let sy = h as f64 / self.canvas[1] as f64;
        let y = self.ys[frame.min(self.ys.len() - 1)];
        [
            self.rect[0] as f64 * sx,
            y as f64 * sy,
            self.rect[2] as f64 * sx,
            self.rect[3] as f64 * sy,
        ]
    }

    fn stem(&self) -> &str {
        self.video.strip_prefix("T_FAM_").unwrap_or(&self.video)
    }
}

fn mouth_stem(slot: &Slot) -> Option<&str> {
    slot.key.rsplit('/').next()?.strip_prefix("T_FamMouth_")
}

pub fn textures_for<'a>(
    track: &MouthTrack,
    tracks: &[MouthTrack],
    slots: &'a [Slot],
) -> Vec<&'a Slot> {
    let named = |t: &MouthTrack| -> Vec<&'a Slot> {
        slots
            .iter()
            .filter(|s| {
                mouth_stem(s).is_some_and(|m| {
                    m.strip_prefix(t.stem())
                        .is_some_and(|rest| rest.starts_with('_'))
                })
            })
            .collect()
    };
    let own = named(track);
    if !own.is_empty() {
        return own;
    }
    tracks
        .iter()
        .filter(|t| t.video != track.video && t.rect == track.rect)
        .map(named)
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

pub fn video_slot<'a>(track: &MouthTrack, slots: &'a [Slot]) -> Option<&'a Slot> {
    slots
        .iter()
        .find(|s| !s.is_texture() && s.key.rsplit('/').next() == Some(track.video.as_str()))
}

pub fn track_for<'a>(
    slot: &Slot,
    tracks: &'a [MouthTrack],
    slots: &[Slot],
) -> Option<&'a MouthTrack> {
    tracks.iter().find(|t| {
        textures_for(t, tracks, slots)
            .iter()
            .any(|s| s.key == slot.key)
    })
}

pub fn is_ink(p: [u8; 4]) -> bool {
    let luma = 0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64;
    let green_key = p[1] > 180 && p[0] < 100 && p[2] < 100;
    luma < 90.0 && !green_key
}

#[derive(Debug, PartialEq, Eq)]
pub enum MouthFit {
    Ok,
    Crosses,
    NoMouth,
}

struct Stroke {
    pixels: Vec<(i64, i64)>,
    outside: usize,
}

fn mouth_strokes(frame: &image::RgbaImage, r: [f64; 4]) -> Vec<Stroke> {
    let m = r[2].max(r[3]) * 0.6;
    let wx0 = (r[0] - m).max(0.0) as i64;
    let wy0 = (r[1] - m).max(0.0) as i64;
    let wx1 = ((r[0] + r[2] + m) as i64).min(frame.width() as i64);
    let wy1 = ((r[1] + r[3] + m) as i64).min(frame.height() as i64);
    let (ww, wh) = ((wx1 - wx0).max(0) as usize, (wy1 - wy0).max(0) as usize);
    let ink: Vec<bool> = (0..wh * ww)
        .map(|i| {
            is_ink(
                frame
                    .get_pixel(
                        (wx0 + (i % ww) as i64) as u32,
                        (wy0 + (i / ww) as i64) as u32,
                    )
                    .0,
            )
        })
        .collect();
    let inside =
        |fx: f64, fy: f64| fx >= r[0] && fy >= r[1] && fx < r[0] + r[2] && fy < r[1] + r[3];
    let outside = |fx: f64, fy: f64| {
        fx < r[0] - 1.5 || fy < r[1] - 1.5 || fx >= r[0] + r[2] + 1.5 || fy >= r[1] + r[3] + 1.5
    };
    let mut seen = vec![false; ink.len()];
    let mut out = Vec::new();
    for start in 0..ink.len() {
        if !ink[start] || seen[start] {
            continue;
        }
        let mut pixels = Vec::new();
        let (mut edge, mut n_in, mut n_out, mut sx, mut sy) = (false, 0usize, 0usize, 0.0, 0.0);
        let mut stack = vec![start];
        seen[start] = true;
        while let Some(i) = stack.pop() {
            let (x, y) = (i % ww, i / ww);
            let (fx, fy) = (wx0 + x as i64, wy0 + y as i64);
            pixels.push((fx, fy));
            edge |= x == 0 || y == 0 || x + 1 == ww || y + 1 == wh;
            if inside(fx as f64, fy as f64) {
                n_in += 1;
                sx += fx as f64;
                sy += fy as f64;
            } else if outside(fx as f64, fy as f64) {
                n_out += 1;
            }
            for (dx, dy) in [
                (-1i64, -1i64),
                (0, -1),
                (1, -1),
                (-1, 0),
                (1, 0),
                (-1, 1),
                (0, 1),
                (1, 1),
            ] {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= ww as i64 || ny >= wh as i64 {
                    continue;
                }
                let j = ny as usize * ww + nx as usize;
                if ink[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if n_in < 3 {
            continue;
        }
        if edge {
            let (cx, cy) = (
                (sx / n_in as f64 - r[0]) / r[2],
                (sy / n_in as f64 - r[1]) / r[3],
            );
            if n_in < 10 || !(0.2..0.8).contains(&cx) || !(0.1..0.85).contains(&cy) {
                continue;
            }
        }
        out.push(Stroke {
            pixels,
            outside: n_out,
        });
    }
    out
}

pub fn mouth_fit(frame: &image::RgbaImage, r: [f64; 4]) -> MouthFit {
    let strokes = mouth_strokes(frame, r);
    if strokes.is_empty() {
        MouthFit::NoMouth
    } else if strokes.iter().any(|s| s.outside >= 4) {
        MouthFit::Crosses
    } else {
        MouthFit::Ok
    }
}

pub fn show_through(
    frame: &image::RgbaImage,
    r: [f64; 4],
    overlay: &image::RgbaImage,
    x: i64,
    y: i64,
) -> usize {
    mouth_strokes(frame, r)
        .iter()
        .flat_map(|s| s.pixels.iter())
        .filter(|(fx, fy)| {
            let (ox, oy) = (fx - x, fy - y);
            ox >= 0
                && oy >= 0
                && (ox as u32) < overlay.width()
                && (oy as u32) < overlay.height()
                && overlay.get_pixel(ox as u32, oy as u32).0[3] < 128
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(video: &str, n_extra: i32, frames: u32) -> Vec<u8> {
        let mut d = Vec::new();
        let path = format!("/Game/Bacchus/Movie/Fam/X/{video}.{video}\0");
        d.extend_from_slice(&(path.len() as i32).to_le_bytes());
        d.extend_from_slice(path.as_bytes());
        for v in [3840u32, 2160, frames, 24] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&[0x00, 0x11, 0xe4, 0xff, 0xff, 0xff]);
        d.extend_from_slice(&n_extra.to_le_bytes());
        for i in 0..n_extra {
            d.extend_from_slice(&(-33 - i).to_le_bytes());
        }
        for v in [1866i32, 848, 109, 40, 1864, 846, 116, 44] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        d.extend_from_slice(&frames.to_le_bytes());
        for i in 0..frames as i32 {
            d.extend_from_slice(&(848 - i % 7).to_le_bytes());
        }
        d
    }

    #[test]
    fn parses_records() {
        let mut d = vec![0u8; 13];
        d.extend(record("T_FAM_STANDBY_A_TYPEA_01", 0, 48));
        d.extend(record("T_FAM_STANDBY_A_TYPEA_03", 2, 48));
        d.extend(record("T_FAM_CHEERS_A_TYPEA_Still", 0, 1));
        let t = parse(&d);
        assert_eq!(t.len(), 3);
        assert_eq!(t[0].video, "T_FAM_STANDBY_A_TYPEA_01");
        assert_eq!(t[1].video, "T_FAM_STANDBY_A_TYPEA_03");
        assert_eq!(t[2].video, "T_FAM_CHEERS_A_TYPEA_Still");
        assert_eq!(t[0].rect, [1866, 848, 109, 40]);
        assert_eq!(t[0].frames(), 48);
        assert_eq!(t[0].ys[1], 847);
        let r = t[0].rect_px(0, 2560, 1440);
        assert!((r[0] - 1244.0).abs() < 1e-9 && (r[2] - 109.0 * 2.0 / 3.0).abs() < 1e-9);
    }
}
