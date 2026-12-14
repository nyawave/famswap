use crate::slots::{Slot, SlotKind};
use anyhow::{Context, Result, bail};
use std::path::Path;
use std::process::Command;

pub fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn find_slot<'a>(slots: &'a [Slot], q: &str) -> Option<&'a Slot> {
    let q = q.trim_end_matches(".mp4");
    slots.iter().filter(|s| !s.is_texture()).find(|s| {
        s.key == q || s.file.trim_end_matches(".mp4") == q || s.key.rsplit('/').next() == Some(q)
    })
}

pub struct VideoOpts {
    pub keep_duration: bool,
    pub crf: u32,
    pub key: Option<String>,
}

pub fn convert(input: &str, slot: &Slot, out: &Path, o: &VideoOpts) -> Result<()> {
    if !ffmpeg_available() {
        bail!("ffmpeg not found in PATH. Install ffmpeg (https://ffmpeg.org) and try again");
    }
    let SlotKind::Video {
        width: w,
        height: h,
        duration,
        fps,
    } = slot.kind
    else {
        bail!("not a video slot")
    };
    let fps = if fps > 0.0 { fps } else { 24.0 };
    let mut args: Vec<String> = vec![
        "-y".into(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "warning".into(),
        "-stats".into(),
    ];
    let ip = Path::new(input);
    if ip.is_dir() {
        let mut pngs: Vec<_> = std::fs::read_dir(ip)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .map(|e| e.eq_ignore_ascii_case("png"))
                    .unwrap_or(false)
            })
            .collect();
        pngs.sort();
        if pngs.is_empty() {
            bail!("no PNG files in {input}");
        }
        let list = std::env::temp_dir().join("famswap_frames.txt");
        let mut s = String::new();
        for p in &pngs {
            s.push_str(&format!(
                "file '{}'\nduration {}\n",
                p.display().to_string().replace('\'', "'\\''"),
                1.0 / fps
            ));
        }
        std::fs::write(&list, s)?;
        args.extend([
            "-f".into(),
            "concat".into(),
            "-safe".into(),
            "0".into(),
            "-i".into(),
            list.display().to_string(),
        ]);
    } else if input.contains('%') {
        args.extend([
            "-framerate".into(),
            format!("{fps}"),
            "-i".into(),
            input.into(),
        ]);
    } else {
        args.extend(["-i".into(), input.into()]);
    }
    args.extend([
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        format!("color=c=0x00FF00:s={w}x{h}:r={fps}"),
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        "anullsrc=r=48000:cl=stereo".into(),
    ]);
    let keyf = o
        .key
        .as_ref()
        .map(|k| format!("colorkey={k}:0.25:0.08,"))
        .unwrap_or_default();
    let mut fg = format!(
        "[0:v]{keyf}format=rgba,scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos,fps={fps}"
    );
    if o.keep_duration {
        fg.push_str(&format!(
            ",tpad=stop_mode=clone:stop_duration={:.3}",
            duration + 1.0
        ));
    }
    let filter = format!("{fg}[fg];[1:v][fg]overlay=(W-w)/2:(H-h)/2:shortest=1,format=yuv420p[v]");
    args.extend([
        "-filter_complex".into(),
        filter,
        "-map".into(),
        "[v]".into(),
        "-map".into(),
        "2:a".into(),
    ]);
    if o.keep_duration {
        let frames = (duration * fps).round().max(1.0) as u64;
        args.extend([
            "-frames:v".into(),
            frames.to_string(),
            "-t".into(),
            format!("{:.3}", frames as f64 / fps),
        ]);
    } else {
        args.push("-shortest".into());
    }
    args.extend(
        [
            "-c:v",
            "libx264",
            "-preset",
            "slow",
            "-profile:v",
            "high",
            "-pix_fmt",
            "yuv420p",
            "-crf",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    args.push(o.crf.to_string());
    args.extend(
        [
            "-g",
            "24",
            "-c:a",
            "aac",
            "-b:a",
            "64k",
            "-movflags",
            "+faststart",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    args.push(out.display().to_string());
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    let st = Command::new("ffmpeg")
        .args(&args)
        .status()
        .context("run ffmpeg")?;
    if !st.success() {
        bail!("ffmpeg failed");
    }
    Ok(())
}

pub fn extract_frames(video: &Path, frames: &[usize]) -> Result<Vec<image::RgbaImage>> {
    let mut sorted: Vec<usize> = frames.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp = std::env::temp_dir().join(format!(
        "famswap-frames-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&tmp)?;
    let select = sorted
        .iter()
        .map(|n| format!(r"eq(n\,{n})"))
        .collect::<Vec<_>>()
        .join("+");
    let st = Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(video)
        .args([
            "-vf",
            &format!("select={select}"),
            "-fps_mode",
            "passthrough",
        ])
        .args(["-frames:v", &sorted.len().to_string()])
        .arg(tmp.join("%04d.png"))
        .output()
        .context("run ffmpeg")?;
    let read = || -> Result<Vec<image::RgbaImage>> {
        if !st.status.success() {
            bail!(
                "ffmpeg could not read {}: {}",
                video.display(),
                String::from_utf8_lossy(&st.stderr).trim()
            );
        }
        let mut by_frame = std::collections::HashMap::new();
        for (i, n) in sorted.iter().enumerate() {
            let p = tmp.join(format!("{:04}.png", i + 1));
            if let Ok(img) = image::open(&p) {
                by_frame.insert(*n, img.to_rgba8());
            }
        }
        frames
            .iter()
            .map(|n| {
                by_frame
                    .get(n)
                    .or_else(|| by_frame.values().next())
                    .cloned()
                    .with_context(|| format!("no frames decoded from {}", video.display()))
            })
            .collect()
    };
    let out = read();
    let _ = std::fs::remove_dir_all(&tmp);
    out
}

pub fn poster(video: &Path, out: &Path, width: u32, key: bool) -> Result<()> {
    let filter = if key {
        format!("chromakey=0x00FF00:0.18:0.06,scale={width}:-2,format=rgba")
    } else {
        format!("scale={width}:-2")
    };
    let st = Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error", "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", &filter])
        .arg(out)
        .output()
        .context("run ffmpeg")?;
    if !st.status.success() || !out.is_file() {
        bail!(
            "ffmpeg could not make a poster for {}: {}",
            video.display(),
            String::from_utf8_lossy(&st.stderr).trim()
        );
    }
    Ok(())
}
