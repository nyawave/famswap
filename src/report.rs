use crate::cache::{Cache, file_stamp};
use crate::game::{CONTENT_ROOT, Game};
use crate::mouth::{self, MouthTrack};
use crate::project::{
    ProjectConfig, REFERENCE_DIR, REPORT_FILE, SlotsFile, Status, check_project, find_custom,
};
use crate::slots::{Group, Slot, SlotKind};
use anyhow::{Context, Result};
use image::RgbaImage;
use serde::Serialize;
use std::path::{Path, PathBuf};

const TEMPLATE: &str = include_str!("report.html");
const THUMB: u32 = 480;
const PREVIEW: u32 = 1280;
const POSTER: u32 = 480;
const WAVE_W: u32 = 480;
const WAVE_H: u32 = 160;

pub struct Report {
    pub path: PathBuf,
    pub warnings: Vec<(String, String)>,
}

#[derive(Serialize, Default)]
struct Media {
    thumb: Option<String>,
    full: Option<String>,
    video: Option<String>,
    poster: Option<String>,
    audio: Option<String>,
}

#[derive(Serialize)]
struct FaceFrame {
    img: String,
    rect: [f64; 4],
    frame: usize,
}

#[derive(Serialize)]
struct Face {
    video: String,
    custom_video: bool,
    bare: Option<String>,
    frames: Vec<FaceFrame>,
    base: Option<String>,
}

#[derive(Serialize)]
struct Item {
    key: String,
    file: String,
    name: String,
    group: Group,
    folder: String,
    video: bool,
    audio: bool,
    lines: std::collections::BTreeMap<String, String>,
    w: u32,
    h: u32,
    format: String,
    duration: f64,
    fps: f64,
    note: String,
    status: &'static str,
    errors: Vec<String>,
    warnings: Vec<String>,
    visible: Option<[u32; 4]>,
    orig: Media,
    mine: Media,
    face: Option<Face>,
}

#[derive(Serialize)]
struct GroupInfo {
    id: Group,
    title: &'static str,
}

#[derive(Serialize)]
struct Model<'a> {
    title: String,
    id: String,
    author: String,
    version: String,
    description: String,
    tool: &'static str,
    generated: String,
    ffmpeg: bool,
    game: bool,
    reference: bool,
    groups: Vec<GroupInfo>,
    items: Vec<Item>,
    config: &'a ProjectConfig,
    languages: std::collections::BTreeMap<&'static str, (&'static str, &'static str)>,
    voice_quality: u8,
}

#[derive(Clone)]
enum Orig {
    File(PathBuf),
    Game(String),
    Missing,
}

enum Job {
    Thumb {
        src: PathBuf,
        out: PathBuf,
    },
    GameTexture {
        key: String,
        thumb: PathBuf,
        full: PathBuf,
    },
    Poster {
        src: Orig,
        out: PathBuf,
        key: bool,
    },
    Mouth(Box<MouthJob>),
    Waveform {
        src: Orig,
        out: PathBuf,
    },
}

struct MouthOut {
    texture: Option<Orig>,
    frame: usize,
    out: PathBuf,
    count: Option<PathBuf>,
}

struct MouthJob {
    video: Orig,
    size: (u32, u32),
    track: MouthTrack,
    crop: [u32; 4],
    outs: Vec<MouthOut>,
    spill: Option<PathBuf>,
}

fn rel(dir: &Path, p: &Path) -> String {
    p.strip_prefix(dir)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn url(p: &str) -> String {
    p.split('/')
        .map(|s| {
            s.replace('%', "%25")
                .replace(' ', "%20")
                .replace('#', "%23")
                .replace('?', "%3F")
        })
        .collect::<Vec<_>>()
        .join("/")
}

static TMP_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn tmp_seq() -> usize {
    TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn save_png(img: &RgbaImage, out: &Path) -> Result<()> {
    let tmp = out.with_extension(format!("{}.tmp", tmp_seq()));
    img.save_with_format(&tmp, image::ImageFormat::Png)
        .with_context(|| tmp.display().to_string())?;
    if let Err(e) = std::fs::rename(&tmp, out) {
        let _ = std::fs::remove_file(&tmp);
        if !out.is_file() {
            return Err(e).with_context(|| out.display().to_string());
        }
    }
    Ok(())
}

fn shrink(img: &RgbaImage, max: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    if w <= max && h <= max {
        return img.clone();
    }
    let s = max as f64 / w.max(h) as f64;
    image::imageops::thumbnail(
        img,
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    )
}

fn load_orig_image(game: Option<&Game>, src: &Orig) -> Result<RgbaImage> {
    match src {
        Orig::File(p) => Ok(image::open(p)
            .with_context(|| p.display().to_string())?
            .to_rgba8()),
        Orig::Game(key) => crate::project::original_texture(game.context("game not found")?, key),
        Orig::Missing => anyhow::bail!("no source"),
    }
}

fn video_file(game: Option<&Game>, src: &Orig) -> Result<(PathBuf, bool)> {
    match src {
        Orig::File(p) => Ok((p.clone(), false)),
        Orig::Game(key) => {
            let g = game.context("game not found")?;
            let e = g
                .pak
                .find(&format!("{CONTENT_ROOT}{key}.mp4"))
                .context("video not found")?;
            let tmp = std::env::temp_dir().join(format!(
                "famswap-{}-{}-{}.mp4",
                std::process::id(),
                &blake3::hash(key.as_bytes()).to_hex()[..12],
                tmp_seq()
            ));
            std::fs::write(&tmp, g.pak.read(e)?)?;
            Ok((tmp, true))
        }
        Orig::Missing => anyhow::bail!("no source"),
    }
}

fn run_job(game: Option<&Game>, job: &Job) -> Result<()> {
    match job {
        Job::Thumb { src, out } => {
            let img = image::open(src)
                .with_context(|| src.display().to_string())?
                .to_rgba8();
            save_png(&shrink(&img, THUMB), out)
        }
        Job::GameTexture { key, thumb, full } => {
            let img = crate::project::original_texture(game.context("game not found")?, key)?;
            save_png(&shrink(&img, PREVIEW), full)?;
            save_png(&shrink(&img, THUMB), thumb)
        }
        Job::Poster { src, out, key } => {
            let (p, temp) = video_file(game, src)?;
            let r = crate::video::poster(&p, out, POSTER, *key);
            if temp {
                let _ = std::fs::remove_file(&p);
            }
            r
        }
        Job::Mouth(m) => run_mouth(game, m),
        Job::Waveform { src, out } => {
            let pcm = match src {
                Orig::File(p) => crate::audio::load(p)?.channels,
                Orig::Game(key) => {
                    crate::project::original_voice(game.context("game not found")?, key)?
                }
                Orig::Missing => anyhow::bail!("no source"),
            };
            save_png(&crate::audio::waveform(&pcm, WAVE_W, WAVE_H), out)
        }
    }
}

fn run_mouth(game: Option<&Game>, m: &MouthJob) -> Result<()> {
    let (p, temp) = video_file(game, &m.video)?;
    let mut frames: Vec<usize> = m.outs.iter().map(|o| o.frame).collect();
    frames.push(0);
    frames.sort_unstable();
    frames.dedup();
    let decoded = crate::video::extract_frames(&p, &frames);
    if temp {
        let _ = std::fs::remove_file(&p);
    }
    let decoded = decoded?;
    let frame = |n: usize| &decoded[frames.iter().position(|f| *f == n).unwrap()];
    let (vw, vh) = m.size;
    if let Some(spill) = &m.spill {
        let fits: Vec<mouth::MouthFit> = frames
            .iter()
            .map(|&n| {
                let f = frame(n);
                mouth::mouth_fit(f, m.track.rect_px(n, f.width(), f.height()))
            })
            .collect();
        let verdict = if fits.contains(&mouth::MouthFit::NoMouth) {
            "none"
        } else if fits.contains(&mouth::MouthFit::Crosses) {
            "cross"
        } else {
            "ok"
        };
        std::fs::write(spill, verdict)?;
    }
    let [cx, cy, cw, ch] = m.crop;
    for o in &m.outs {
        let mut f = frame(o.frame).clone();
        if (f.width(), f.height()) != (vw, vh) {
            f = image::imageops::resize(&f, vw, vh, image::imageops::FilterType::Triangle);
        }
        if let Some(t) = &o.texture {
            let tex = load_orig_image(game, t)?;
            let r = m.track.rect_px(o.frame, vw, vh);
            let (w, h) = ((r[2].round() as u32).max(1), (r[3].round() as u32).max(1));
            let scaled = image::imageops::resize(&tex, w, h, image::imageops::FilterType::Lanczos3);
            let (x, y) = (r[0].round() as i64, r[1].round() as i64);
            if let Some(c) = &o.count {
                std::fs::write(c, mouth::show_through(&f, r, &scaled, x, y).to_string())?;
            }
            image::imageops::overlay(&mut f, &scaled, x, y);
        }
        let crop = image::imageops::crop_imm(&f, cx, cy, cw, ch).to_image();
        save_png(&crop, &o.out)?;
    }
    Ok(())
}

fn mouth_crop(t: &MouthTrack, frames: &[usize], vw: u32, vh: u32) -> [u32; 4] {
    let rs: Vec<[f64; 4]> = frames.iter().map(|&f| t.rect_px(f, vw, vh)).collect();
    let x0 = rs.iter().map(|r| r[0]).fold(f64::MAX, f64::min);
    let y0 = rs.iter().map(|r| r[1]).fold(f64::MAX, f64::min);
    let x1 = rs.iter().map(|r| r[0] + r[2]).fold(0.0, f64::max);
    let y1 = rs.iter().map(|r| r[1] + r[3]).fold(0.0, f64::max);
    let (w, h) = (x1 - x0, y1 - y0);
    let pad_x = (w * 0.9).max(70.0);
    let pad_y = (h * 0.9).max(55.0);
    let cx0 = (x0 - pad_x).max(0.0).floor() as u32;
    let cy0 = (y0 - pad_y).max(0.0).floor() as u32;
    let cx1 = ((x1 + pad_x).ceil() as u32).min(vw);
    let cy1 = ((y1 + pad_y).ceil() as u32).min(vh);
    [cx0, cy0, cx1 - cx0, cy1 - cy0]
}

fn orig_source(dir: &Path, s: &Slot, game: Option<&Game>) -> Orig {
    let r = dir.join(REFERENCE_DIR).join(&s.file);
    if r.is_file() {
        Orig::File(r)
    } else if game.is_some() {
        Orig::Game(s.key.clone())
    } else {
        Orig::Missing
    }
}

fn stamp(game_build: &str, src: &Orig) -> String {
    match src {
        Orig::File(p) => file_stamp(p),
        Orig::Game(k) => format!("game|{game_build}|{k}"),
        Orig::Missing => "missing".into(),
    }
}

fn run_parallel(game: Option<&Game>, jobs: &[Job], log: &mut dyn FnMut(&str)) -> Vec<String> {
    if jobs.is_empty() {
        return vec![];
    }
    log(&format!("Preparing previews: {}…", jobs.len()));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let errors = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(12);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(job) = jobs.get(i) else { break };
                    if let Err(e) = run_job(game, job) {
                        errors.lock().unwrap().push(format!("{e:#}"));
                    }
                }
            });
        }
    });
    errors.into_inner().unwrap()
}

pub fn write(
    dir: &Path,
    sf: &SlotsFile,
    cfg: &ProjectConfig,
    game: Option<&Game>,
    log: &mut dyn FnMut(&str),
) -> Result<Report> {
    let cache = Cache::open(dir)?;
    let ffmpeg = crate::video::ffmpeg_available();
    let checks = check_project(dir, cfg, &sf.slots);
    let build = &sf.game_build;
    let mut jobs: Vec<Job> = Vec::new();
    let mut items = Vec::new();
    let mut warnings_out = Vec::new();

    let tracks = &sf.mouths;
    let preview_frames = |t: &MouthTrack| -> Vec<usize> {
        if t.frames() > 1 {
            vec![0, t.frames() / 2]
        } else {
            vec![0]
        }
    };
    let mut spill_files: Vec<(String, PathBuf)> = Vec::new();
    let mut show_files: Vec<(String, usize, PathBuf)> = Vec::new();
    let mut planned_bare: std::collections::HashSet<PathBuf> = Default::default();

    for c in &checks {
        let s = c.slot;
        let custom = match &c.status {
            Status::Custom(p) => Some(p.clone()),
            _ => None,
        };
        let osrc = orig_source(dir, s, game);
        let mut orig = Media::default();
        let mut mine = Media::default();
        let (w, h) = s.dims();
        let (format, duration, fps) = match &s.kind {
            SlotKind::Texture { format, .. } => (format.clone(), 0.0, 0.0),
            SlotKind::Video { duration, fps, .. } => (String::new(), *duration, *fps),
            SlotKind::Audio { rate, channels, .. } => (
                format!(
                    "{rate} Hz {}",
                    if *channels == 1 { "mono" } else { "stereo" }
                ),
                match &s.kind {
                    SlotKind::Audio { duration, .. } => *duration,
                    _ => 0.0,
                },
                0.0,
            ),
        };
        if s.is_audio() {
            if let Orig::File(p) = &osrc {
                orig.audio = Some(url(&rel(dir, p)));
            }
            if !matches!(osrc, Orig::Missing) {
                let out = cache.path(&["wave", &stamp(build, &osrc)], "png");
                if !out.is_file() {
                    jobs.push(Job::Waveform {
                        src: osrc.clone(),
                        out: out.clone(),
                    });
                }
                orig.thumb = Some(cache.url(&out));
            }
            if let Some(p) = &custom {
                mine.audio = Some(url(&rel(dir, p)));
                let out = cache.path(&["wave", &file_stamp(p)], "png");
                if !out.is_file() {
                    jobs.push(Job::Waveform {
                        src: Orig::File(p.clone()),
                        out: out.clone(),
                    });
                }
                mine.thumb = Some(cache.url(&out));
            }
        } else if s.is_texture() {
            match &osrc {
                Orig::File(p) => {
                    let out = cache.path(&["thumb", &file_stamp(p)], "png");
                    if !out.is_file() {
                        jobs.push(Job::Thumb {
                            src: p.clone(),
                            out: out.clone(),
                        });
                    }
                    orig.thumb = Some(cache.url(&out));
                    orig.full = Some(url(&rel(dir, p)));
                }
                Orig::Game(k) => {
                    let thumb = cache.path(&["gthumb", build, k], "png");
                    let full = cache.path(&["gfull", build, k], "png");
                    if !thumb.is_file() || !full.is_file() {
                        jobs.push(Job::GameTexture {
                            key: k.clone(),
                            thumb: thumb.clone(),
                            full: full.clone(),
                        });
                    }
                    orig.thumb = Some(cache.url(&thumb));
                    orig.full = Some(cache.url(&full));
                }
                Orig::Missing => {}
            }
            if let Some(p) = &custom {
                let out = cache.path(&["thumb", &file_stamp(p)], "png");
                if !out.is_file() {
                    jobs.push(Job::Thumb {
                        src: p.clone(),
                        out: out.clone(),
                    });
                }
                mine.thumb = Some(cache.url(&out));
                mine.full = Some(url(&rel(dir, p)));
            }
        } else {
            if let Orig::File(p) = &osrc {
                orig.video = Some(url(&rel(dir, p)));
            }
            let key = s.group == Group::Videos;
            let tag = if key { "poster-keyed" } else { "poster" };
            if ffmpeg && !matches!(osrc, Orig::Missing) {
                let out = cache.path(&[tag, &stamp(build, &osrc)], "png");
                if !out.is_file() {
                    jobs.push(Job::Poster {
                        src: osrc.clone(),
                        out: out.clone(),
                        key,
                    });
                }
                orig.poster = Some(cache.url(&out));
            }
            if let Some(p) = &custom {
                mine.video = Some(url(&rel(dir, p)));
                if ffmpeg {
                    let out = cache.path(&[tag, &file_stamp(p)], "png");
                    if !out.is_file() {
                        jobs.push(Job::Poster {
                            src: Orig::File(p.clone()),
                            out: out.clone(),
                            key,
                        });
                    }
                    mine.poster = Some(cache.url(&out));
                }
            }
        }

        let mut face = None;
        if ffmpeg
            && s.is_texture()
            && let Some(t) = mouth::track_for(s, tracks, &sf.slots)
            && let Some(vs) = mouth::video_slot(t, &sf.slots)
        {
            let vcustom = find_custom(dir, vs);
            let vsrc = match &vcustom {
                Some(p) => Orig::File(p.clone()),
                None => orig_source(dir, vs, game),
            };
            if !matches!(vsrc, Orig::Missing) {
                let (vw, vh) = vs.dims();
                let fr = preview_frames(t);
                let crop = mouth_crop(t, &fr, vw, vh);
                let tex_src = match &c.status {
                    Status::Custom(p) => Some(Orig::File(p.clone())),
                    Status::Blank => None,
                    Status::Original => Some(osrc.clone()).filter(|o| !matches!(o, Orig::Missing)),
                };
                let vstamp = stamp(build, &vsrc);
                let tstamp = tex_src
                    .as_ref()
                    .map(|t| stamp(build, t))
                    .unwrap_or("blank".into());
                let bare = cache.path(&["face-bare", &vstamp, &format!("{crop:?}")], "png");
                let mut outs = Vec::new();
                if !bare.is_file() && planned_bare.insert(bare.clone()) {
                    outs.push(MouthOut {
                        texture: None,
                        frame: 0,
                        out: bare.clone(),
                        count: None,
                    });
                }
                let mut frames_out = Vec::new();
                for &f in &fr {
                    let crop_key = format!("{crop:?}");
                    let parts = [
                        "face-v2",
                        vstamp.as_str(),
                        tstamp.as_str(),
                        &f.to_string(),
                        &crop_key,
                    ];
                    let out = cache.path(&parts, "png");
                    let count = cache.path(&parts, "txt");
                    if !out.is_file() || !count.is_file() {
                        outs.push(MouthOut {
                            texture: tex_src.clone(),
                            frame: f,
                            out: out.clone(),
                            count: Some(count.clone()),
                        });
                    }
                    if c.status != Status::Blank {
                        show_files.push((s.file.clone(), f, count));
                    }
                    let r = t.rect_px(f, vw, vh);
                    frames_out.push(FaceFrame {
                        img: cache.url(&out),
                        rect: [
                            (r[0] - crop[0] as f64) / crop[2] as f64,
                            (r[1] - crop[1] as f64) / crop[3] as f64,
                            r[2] / crop[2] as f64,
                            r[3] / crop[3] as f64,
                        ],
                        frame: f,
                    });
                }
                if !outs.is_empty() {
                    jobs.push(Job::Mouth(Box::new(MouthJob {
                        video: vsrc.clone(),
                        size: (vw, vh),
                        track: t.clone(),
                        crop,
                        outs,
                        spill: None,
                    })));
                }
                let base = dir
                    .join(crate::project::MOUTH_BASE_DIR)
                    .join(Path::new(&s.file).file_name().unwrap_or_default());
                face = Some(Face {
                    video: vs.file.clone(),
                    custom_video: vcustom.is_some(),
                    bare: Some(cache.url(&bare)),
                    frames: frames_out,
                    base: base.is_file().then(|| url(&rel(dir, &base))),
                });
            }
        }

        items.push(Item {
            key: s.key.clone(),
            file: s.file.clone(),
            name: Path::new(&s.file)
                .file_stem()
                .map(|x| x.to_string_lossy().into_owned())
                .unwrap_or_default(),
            group: s.group,
            folder: s
                .file
                .rsplit_once('/')
                .map(|x| x.0.to_string())
                .unwrap_or_default(),
            video: s.is_video(),
            audio: s.is_audio(),
            lines: s.lines.clone(),
            w,
            h,
            format,
            duration,
            fps,
            note: s.note.clone(),
            status: match c.status {
                Status::Original => "original",
                Status::Custom(_) => "custom",
                Status::Blank => "blank",
            },
            errors: c.errors.clone(),
            warnings: c.warnings.clone(),
            visible: s.visible.filter(|v| *v != [0, 0, w, h]),
            orig,
            mine,
            face,
        });
    }

    if ffmpeg {
        for t in tracks {
            let Some(vs) = mouth::video_slot(t, &sf.slots) else {
                continue;
            };
            let Some(p) = find_custom(dir, vs) else {
                continue;
            };
            let fr = preview_frames(t);
            let spill = cache.path(
                &["spill-v4", &file_stamp(&p), &format!("{:?}", t.rect)],
                "txt",
            );
            if !spill.is_file() {
                let (vw, vh) = vs.dims();
                jobs.push(Job::Mouth(Box::new(MouthJob {
                    video: Orig::File(p.clone()),
                    size: (vw, vh),
                    track: t.clone(),
                    crop: mouth_crop(t, &fr, vw, vh),
                    outs: fr
                        .iter()
                        .map(|&f| MouthOut {
                            texture: None,
                            frame: f,
                            out: cache
                                .path(&["spill-frame", &file_stamp(&p), &f.to_string()], "png"),
                            count: None,
                        })
                        .collect(),
                    spill: Some(spill.clone()),
                })));
            } else {
                for &f in &fr {
                    cache.path(&["spill-frame", &file_stamp(&p), &f.to_string()], "png");
                }
            }
            spill_files.push((vs.file.clone(), spill));
        }
    }

    for e in run_parallel(game, &jobs, log) {
        log(&format!("  preview skipped: {e}"));
    }

    for (file, spill) in &spill_files {
        let msg = match std::fs::read_to_string(spill).unwrap_or_default().as_str() {
            "cross" => {
                "lines drawn in this video run past the lip-sync area and stay visible \
                around the mouth overlay; keep the mouth in the video inside the area \
                (open one of its mouth slots, On face)"
            }
            "none" => {
                "no mouth inside the lip-sync area: the game will draw mouths where the \
                original face had its mouth, so frame the face like the original video"
            }
            _ => continue,
        };
        if let Some(it) = items.iter_mut().find(|i| &i.file == file) {
            it.warnings.push(msg.into());
            warnings_out.push((file.clone(), msg.to_string()));
        }
    }

    let mut worst: std::collections::BTreeMap<String, (usize, usize)> = Default::default();
    for (file, frame, count) in &show_files {
        let n: usize = std::fs::read_to_string(count)
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(0);
        let e = worst.entry(file.clone()).or_insert((0, 0));
        if n > e.0 {
            *e = (n, *frame);
        }
    }
    for (file, (n, frame)) in worst {
        if n < 6 {
            continue;
        }
        let Some(it) = items.iter_mut().find(|i| i.file == file) else {
            continue;
        };
        let msg = if it.status == "custom" {
            format!(
                "the mouth drawn in the video shows through transparent parts of this overlay \
                 ({n} px at frame {frame}); make it opaque there, e.g. paint over mouth_base/"
            )
        } else {
            format!(
                "the original overlay does not hide the mouth drawn in your video \
                 ({n} px at frame {frame}); replace this mouth or blank it"
            )
        };
        it.warnings.push(msg.clone());
        warnings_out.push((file, msg));
    }

    let model = Model {
        title: cfg.title.clone(),
        id: cfg.id.clone(),
        author: cfg.author.clone(),
        version: cfg.version.clone(),
        description: cfg.description.clone(),
        tool: env!("CARGO_PKG_VERSION"),
        generated: crate::install::now_string(),
        ffmpeg,
        game: game.is_some(),
        reference: dir.join(REFERENCE_DIR).is_dir(),
        groups: Group::all()
            .into_iter()
            .map(|g| GroupInfo {
                id: g,
                title: g.title(),
            })
            .collect(),
        items,
        config: cfg,
        languages: crate::text::original_names(),
        voice_quality: crate::binka::DEFAULT_QUALITY,
    };
    let json = serde_json::to_string(&model)?.replace("</", "<\\/");
    let html = TEMPLATE.replace("/*FAMSWAP_DATA*/null", &json).replace(
        "{{TITLE}}",
        &html_escape(if cfg.title.is_empty() {
            "project"
        } else {
            &cfg.title
        }),
    );
    let p = dir.join(REPORT_FILE);
    std::fs::write(&p, html)?;
    cache.prune();
    Ok(Report {
        path: p,
        warnings: warnings_out,
    })
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn outline(img: &mut RgbaImage, r: [f64; 4], color: [u8; 4]) {
    let (x0, y0) = (r[0].round() as i64 - 1, r[1].round() as i64 - 1);
    let (x1, y1) = ((r[0] + r[2]).round() as i64, (r[1] + r[3]).round() as i64);
    let mut put = |x: i64, y: i64| {
        if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
            img.put_pixel(x as u32, y as u32, image::Rgba(color));
        }
    };
    for x in x0..=x1 {
        if (x - x0) % 6 < 4 {
            put(x, y0);
            put(x, y1);
        }
    }
    for y in y0..=y1 {
        if (y - y0) % 6 < 4 {
            put(x0, y);
            put(x1, y);
        }
    }
}

pub fn mouth_bases(
    dir: &Path,
    sf: &SlotsFile,
    game: Option<&Game>,
    force: bool,
    log: &mut dyn FnMut(&str),
) -> Result<usize> {
    let base_dir = dir.join(crate::project::MOUTH_BASE_DIR);
    let ctx_dir = base_dir.join("context");
    std::fs::create_dir_all(&ctx_dir)?;
    let mut written = 0;
    for t in &sf.mouths {
        let slots: Vec<&Slot> = mouth::textures_for(t, &sf.mouths, &sf.slots)
            .into_iter()
            .filter(|s| mouth::track_for(s, &sf.mouths, &sf.slots) == Some(t))
            .collect();
        let Some(vs) = mouth::video_slot(t, &sf.slots) else {
            continue;
        };
        if slots.is_empty() {
            continue;
        }
        let vsrc = match find_custom(dir, vs) {
            Some(p) => Orig::File(p),
            None => {
                log(&format!(
                    "  {}: no custom video, using the original",
                    vs.file
                ));
                orig_source(dir, vs, game)
            }
        };
        let (p, temp) = match video_file(game, &vsrc) {
            Ok(v) => v,
            Err(e) => {
                log(&format!("  {}: skipped ({e:#})", vs.file));
                continue;
            }
        };
        let frame = crate::video::extract_frames(&p, &[0]);
        if temp {
            let _ = std::fs::remove_file(&p);
        }
        let frame = frame?.remove(0);
        let (vw, vh) = (frame.width(), frame.height());
        let r = t.rect_px(0, vw, vh);
        let crop = image::imageops::crop_imm(
            &frame,
            r[0].round() as u32,
            r[1].round() as u32,
            (r[2].round() as u32).max(1),
            (r[3].round() as u32).max(1),
        )
        .to_image();
        let [cx, cy, cw, ch] = mouth_crop(t, &[0], vw, vh);
        let mut ctx = image::imageops::crop_imm(&frame, cx, cy, cw, ch).to_image();
        outline(
            &mut ctx,
            [r[0] - cx as f64, r[1] - cy as f64, r[2], r[3]],
            [255, 178, 62, 255],
        );
        let ctx =
            image::imageops::resize(&ctx, cw * 2, ch * 2, image::imageops::FilterType::Nearest);
        for s in slots {
            let name = Path::new(&s.file).file_name().unwrap();
            let out = base_dir.join(name);
            if out.exists() && !force {
                log(&format!(
                    "  {} exists, kept (use --force to overwrite)",
                    rel(dir, &out)
                ));
                continue;
            }
            let (w, h) = s.dims();
            let base = image::imageops::resize(&crop, w, h, image::imageops::FilterType::Lanczos3);
            base.save(&out)?;
            ctx.save(ctx_dir.join(name))?;
            written += 1;
        }
    }
    Ok(written)
}
