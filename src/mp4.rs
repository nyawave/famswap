use anyhow::{Result, bail};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration: f64,
    pub codec: String,
    pub has_audio: bool,
    pub fps: f64,
    pub frames: u64,
}

fn boxes(d: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = Vec::new();
    let mut p = 0usize;
    while p + 8 <= d.len() {
        let mut size = u32::from_be_bytes(d[p..p + 4].try_into().unwrap()) as usize;
        let ty = &d[p + 4..p + 8];
        let mut hdr = 8;
        if size == 1 && p + 16 <= d.len() {
            size = u64::from_be_bytes(d[p + 8..p + 16].try_into().unwrap()) as usize;
            hdr = 16;
        } else if size == 0 {
            size = d.len() - p;
        }
        if size < hdr || p + size > d.len() {
            break;
        }
        out.push((ty, &d[p + hdr..p + size]));
        p += size;
    }
    out
}

fn child<'a>(d: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    boxes(d)
        .into_iter()
        .find(|(t, _)| *t == name)
        .map(|(_, b)| b)
}

pub fn probe(d: &[u8]) -> Result<VideoInfo> {
    let top = boxes(d);
    if !top.iter().any(|(t, _)| *t == b"ftyp") {
        bail!("not an mp4 file");
    }
    let Some(moov) = top.iter().find(|(t, _)| *t == b"moov").map(|(_, b)| *b) else {
        bail!("mp4 has no moov box");
    };
    let mut info = VideoInfo::default();
    if let Some(mvhd) = child(moov, b"mvhd") {
        let v = mvhd[0];
        let (ts, dur) = if v == 1 {
            (
                u32::from_be_bytes(mvhd[20..24].try_into()?),
                u64::from_be_bytes(mvhd[24..32].try_into()?),
            )
        } else {
            (
                u32::from_be_bytes(mvhd[12..16].try_into()?),
                u32::from_be_bytes(mvhd[16..20].try_into()?) as u64,
            )
        };
        if ts > 0 {
            info.duration = dur as f64 / ts as f64;
        }
    }
    for (t, trak) in boxes(moov) {
        if t != b"trak" {
            continue;
        }
        let Some(mdia) = child(trak, b"mdia") else {
            continue;
        };
        let Some(hdlr) = child(mdia, b"hdlr") else {
            continue;
        };
        let kind = &hdlr[8..12];
        if kind == b"soun" {
            info.has_audio = true;
        }
        if kind != b"vide" {
            continue;
        }
        if let Some(tkhd) = child(trak, b"tkhd") {
            let off = if tkhd[0] == 1 { 88 } else { 76 };
            if tkhd.len() >= off + 8 {
                info.width = u32::from_be_bytes(tkhd[off..off + 4].try_into()?) >> 16;
                info.height = u32::from_be_bytes(tkhd[off + 4..off + 8].try_into()?) >> 16;
            }
        }
        let stbl = child(mdia, b"minf").and_then(|m| child(m, b"stbl"));
        if let (Some(mdhd), Some(stts)) =
            (child(mdia, b"mdhd"), stbl.and_then(|s| child(s, b"stts")))
        {
            let (ts, dur) = if mdhd[0] == 1 {
                (
                    u32::from_be_bytes(mdhd[20..24].try_into()?),
                    u64::from_be_bytes(mdhd[24..32].try_into()?),
                )
            } else {
                (
                    u32::from_be_bytes(mdhd[12..16].try_into()?),
                    u32::from_be_bytes(mdhd[16..20].try_into()?) as u64,
                )
            };
            let n = u32::from_be_bytes(stts[4..8].try_into()?) as usize;
            let mut frames = 0u64;
            let mut first_delta = 0u32;
            for i in 0..n {
                let o = 8 + i * 8;
                if o + 8 > stts.len() {
                    break;
                }
                frames += u32::from_be_bytes(stts[o..o + 4].try_into()?) as u64;
                if i == 0 {
                    first_delta = u32::from_be_bytes(stts[o + 4..o + 8].try_into()?);
                }
            }
            info.frames = frames;
            if ts > 0 && dur > 0 {
                info.duration = dur as f64 / ts as f64;
            }
            if first_delta > 0 {
                info.fps = ts as f64 / first_delta as f64;
            }
        }
        if let Some(stsd) = stbl.and_then(|s| child(s, b"stsd"))
            && stsd.len() >= 16
        {
            info.codec = String::from_utf8_lossy(&stsd[12..16]).to_string();
        }
    }
    if info.width == 0 {
        bail!("mp4 has no video track");
    }
    Ok(info)
}
