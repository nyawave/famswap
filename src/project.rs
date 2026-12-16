use crate::famchar::{AssetRef, FORMAT_VERSION, FamCharWriter, Fit, Manifest, Special};
use crate::game::Game;
use crate::install::fit_image;
use crate::slots::{Group, Slot, SlotKind, wildcard};
use crate::text::{NameForms, TextReplace, TextRules};
use crate::{mp4, texcodec, zen};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = "character.toml";
pub const SLOTS_FILE: &str = "slots.json";
pub const REPORT_FILE: &str = "slots.html";
pub const REFERENCE_DIR: &str = "reference";
pub const MOUTH_BASE_DIR: &str = "mouth_base";

#[derive(Debug, Serialize, Deserialize, Default)]
pub struct ProjectConfig {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub fit: Fit,
    #[serde(default)]
    pub blank: Vec<String>,
    #[serde(default)]
    pub names: BTreeMap<String, NameForms>,
    #[serde(default)]
    pub overrides: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub replace: Vec<TextReplace>,
    #[serde(default)]
    pub voice_quality: Option<u8>,
}

pub const CONTENT_DIRS: &[&str] = &[
    "sprites",
    "mouth",
    "portrait",
    "events",
    "endings",
    "paintings",
    "theme",
    "videos",
    "voice",
];

pub const VOICE_SCRIPT: &str = "voice_script.tsv";

const TOOL_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize)]
pub struct SlotsFile {
    #[serde(default)]
    pub tool_version: String,
    pub game_build: String,
    pub slots: Vec<Slot>,
    #[serde(default)]
    pub mouths: Vec<crate::mouth::MouthTrack>,
}

pub fn load_config(dir: &Path) -> Result<ProjectConfig> {
    let p = dir.join(CONFIG_FILE);
    let s = std::fs::read_to_string(&p).with_context(|| format!("missing {}", p.display()))?;
    let c: ProjectConfig =
        toml::from_str(&s).with_context(|| format!("invalid {}", p.display()))?;
    if c.id.trim().is_empty()
        || !c
            .id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
    {
        bail!("id in {CONFIG_FILE} may only contain ASCII letters, digits, '-' or '_'");
    }
    Ok(c)
}

pub fn scan_slots(dir: &Path, game: &Game) -> Result<SlotsFile> {
    let sf = SlotsFile {
        tool_version: TOOL_VERSION.into(),
        game_build: game.build_fingerprint(),
        slots: crate::slots::discover(game)?,
        mouths: crate::mouth::discover(game),
    };
    std::fs::write(dir.join(SLOTS_FILE), serde_json::to_vec_pretty(&sf)?)?;
    write_voice_script(dir, &sf.slots)?;
    Ok(sf)
}

pub fn write_voice_script(dir: &Path, slots: &[Slot]) -> Result<()> {
    let voices: Vec<&Slot> = slots.iter().filter(|s| s.is_audio()).collect();
    if voices.is_empty() {
        return Ok(());
    }
    let mut langs: Vec<String> = vec!["ja".into(), "en".into(), "ru".into()];
    for s in &voices {
        for l in s.lines.keys() {
            if !langs.contains(l) {
                langs.push(l.clone());
            }
        }
    }
    let clean = |t: &str| t.replace('\t', " ").replace('\r', "").replace('\n', " / ");
    let mut out = format!("\u{feff}file\tseconds\t{}\n", langs.join("\t"));
    for s in voices {
        let SlotKind::Audio { duration, .. } = s.kind else {
            continue;
        };
        let cols: Vec<String> = langs
            .iter()
            .map(|l| clean(s.lines.get(l).map(|t| t.as_str()).unwrap_or("")))
            .collect();
        out.push_str(&format!("{}\t{duration:.2}\t{}\n", s.file, cols.join("\t")));
    }
    std::fs::write(dir.join(VOICE_SCRIPT), out)?;
    Ok(())
}

pub fn load_slots(
    dir: &Path,
    rescan: bool,
    game_path: Option<&Path>,
    log: &mut dyn FnMut(&str),
) -> Result<SlotsFile> {
    let p = dir.join(SLOTS_FILE);
    let cached: Option<SlotsFile> = if rescan {
        None
    } else {
        std::fs::read(&p)
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
    };
    match cached {
        Some(sf) if sf.tool_version == TOOL_VERSION => Ok(sf),
        Some(sf) => match Game::open(game_path) {
            Ok(g) => {
                log(&format!(
                    "{SLOTS_FILE} was made by another famswap version, rescanning the game…"
                ));
                scan_slots(dir, &g)
            }
            Err(e) => {
                log(&format!(
                    "warning: {SLOTS_FILE} was made by another famswap version and the game \
                     was not found ({e:#}); some slots may be missing. Pass --game to rescan."
                ));
                Ok(sf)
            }
        },
        None => scan_slots(dir, &Game::open(game_path)?),
    }
}

pub fn unused_files(dir: &Path, slots: &[Slot]) -> Vec<String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let known: std::collections::HashSet<String> = slots
        .iter()
        .map(|s| {
            s.file
                .to_ascii_lowercase()
                .trim_end_matches(".png")
                .trim_end_matches(".wav")
                .to_string()
        })
        .collect();
    let mut files = Vec::new();
    for d in CONTENT_DIRS {
        walk(dir, &dir.join(d), &mut files);
    }
    files.sort();
    files
        .into_iter()
        .filter(|f| {
            let lower = f.to_ascii_lowercase();
            let (stem, ext) = lower.rsplit_once('.').unwrap_or((&lower, ""));
            let key = if ext == "mp4" { lower.as_str() } else { stem };
            (ext == "mp4" || IMAGE_EXTS.contains(&ext) || crate::audio::EXTS.contains(&ext))
                && !known.contains(key)
        })
        .collect()
}

const IMAGE_EXTS: &[&str] = &["png", "webp", "jpg", "jpeg", "tga", "bmp"];

pub fn find_custom(dir: &Path, slot: &Slot) -> Option<PathBuf> {
    let base = dir.join(&slot.file);
    if slot.is_texture() {
        IMAGE_EXTS
            .iter()
            .map(|e| base.with_extension(e))
            .find(|p| p.is_file())
    } else if slot.is_audio() {
        crate::audio::EXTS
            .iter()
            .map(|e| base.with_extension(e))
            .find(|p| p.is_file())
    } else {
        Some(base).filter(|p| p.is_file())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Reference {
    All,
    Textures,
    None,
}

pub fn create_template(
    dir: &Path,
    game: &Game,
    reference: Reference,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    log("Scanning the game…");
    let sf = scan_slots(dir, game)?;
    let cfg = dir.join(CONFIG_FILE);
    if !cfg.exists() {
        std::fs::write(&cfg, config_template(dir))?;
    }
    std::fs::write(dir.join("README.txt"), project_readme(&sf.slots))?;
    for g in [
        "sprites",
        "mouth",
        "portrait",
        "events",
        "endings",
        "paintings",
        "theme",
        "videos/cutscenes",
        "voice",
    ] {
        std::fs::create_dir_all(dir.join(g))?;
    }
    if reference != Reference::None {
        let refdir = dir.join(REFERENCE_DIR);
        let n = sf.slots.len();
        for (i, s) in sf.slots.iter().enumerate() {
            let dst = refdir.join(&s.file);
            if dst.exists() {
                continue;
            }
            std::fs::create_dir_all(dst.parent().unwrap())?;
            match &s.kind {
                SlotKind::Texture { .. } => {
                    let img = original_texture(game, &s.key)?;
                    img.save(&dst)?;
                }
                SlotKind::Video { .. } => {
                    if reference == Reference::All {
                        let e = game
                            .pak
                            .find(&format!("{}{}.mp4", crate::game::CONTENT_ROOT, s.key))
                            .context("video not found")?;
                        std::fs::write(&dst, game.pak.read(e)?)?;
                    }
                }
                SlotKind::Audio { rate, .. } => {
                    if reference == Reference::All {
                        crate::audio::write_wav(&dst, &original_voice(game, &s.key)?, *rate)?;
                    }
                }
            }
            if (i + 1) % 25 == 0 || i + 1 == n {
                log(&format!("  originals: {}/{n}", i + 1));
            }
        }
    }
    crate::report::write(
        dir,
        &sf,
        &load_config(dir).unwrap_or_default(),
        Some(game),
        log,
    )?;
    Ok(())
}

pub fn original_voice(game: &Game, key: &str) -> Result<Vec<Vec<f32>>> {
    let vpath = format!("{}{key}.uasset", crate::game::CONTENT_ROOT);
    let idx = game.toc.find_file(&vpath).context("voice line not found")?;
    let data = game.toc.read_entry(idx)?;
    let pkg = zen::ZenPackage::parse(&data)?;
    let sw = crate::sound::SoundWave::parse(&data, &pkg)?;
    let id = crate::iostore::ChunkId::new(
        game.toc.entries[idx].id.id(),
        0,
        crate::iostore::chunk_type::BULK_DATA,
    );
    sw.decode_from(&pkg, &game.toc.read_chunk(&id)?)
}

pub fn original_texture(game: &Game, key: &str) -> Result<image::RgbaImage> {
    let vpath = format!("{}{key}.uasset", crate::game::CONTENT_ROOT);
    let idx = game.toc.find_file(&vpath).context("texture not found")?;
    let data = game.toc.read_entry(idx)?;
    let pkg = zen::ZenPackage::parse(&data)?;
    let t = zen::parse_texture(&data, &pkg)?;
    let m = &t.mips[0];
    let payload = match m.loc {
        zen::PayloadLoc::Inline(at) => data[at..at + m.size].to_vec(),
        zen::PayloadLoc::BulkChunk(off) => {
            let id = crate::iostore::ChunkId::new(
                game.toc.entries[idx].id.id(),
                0,
                crate::iostore::chunk_type::BULK_DATA,
            );
            game.toc.read_chunk(&id)?[off..off + m.size].to_vec()
        }
    };
    texcodec::decode(&t.pixel_format, &payload, m.width, m.height)
}

fn config_template(dir: &Path) -> String {
    let id: String = dir
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let id = if id.trim_matches('-').is_empty() {
        "my-character".to_string()
    } else {
        id
    };
    let mut orig = String::new();
    for (l, (f, s)) in crate::text::original_names() {
        orig.push_str(&format!("#   {l:<8} {f}  /  {s}\n"));
    }
    format!(
        r#"# FamSwap character. Only the heroine (Femme Soule) is replaced.

id = "{id}"              # ASCII letters, digits, - or _; used as the package file name
title = "New Character"    # package title shown in mod lists
author = ""
version = "1.0"
description = ""

# What to do when an image does not match the slot size:
#   contain — fit inside, pad with transparency (default)
#   cover   — fill and crop the edges
#   stretch — stretch to the slot size
#   exact   — fail on any size mismatch
fit = "contain"

# Slots to make fully transparent if you don't draw them.
# Paths are relative to the project folder; * matches anything. For example, the
# original lip-sync mouths are useless over your own idle videos:  blank = ["mouth/*"]
blank = []

# Name in the game text (all 15 languages).
#   full  — full name   (original: "Femme Soule")
#   short — short name  (original: "Femme")
# [names.default] applies to every language without its own section.
# Remove the section to keep the original name.
[names.default]
full = "New Name"
short = "New"

# [names.ru]
# full = "Новое Имя"
# short = "Новое"

# [names.ja]
# full = "ニュー・ネーム"
# short = "ニュー"

# Original names by language:
{orig}
# Korean particles (이/가, 은/는, 을/를, 과/와, 이랑/랑…) are adjusted automatically.
# To list every changed line:  famswap names <project folder>

# Voice lines: put recordings into voice/ (wav, flac, ogg or mp3; any sample rate).
# The text of every line is in voice_script.tsv. Encoding quality, 1–10:
# voice_quality = 8

# Override a single line (take the key from the names report):
# [overrides.SYS_MEMO_040_TITLE]
# ru = "Новое Имя"
#
# Free-form replacement applied after the name substitution (lang = language code or "*"):
# [[replace]]
# lang = "ru"
# find = "Новое,"
# replace = "Новая,"
"#
    )
}

fn project_readme(slots: &[Slot]) -> String {
    let mut s = String::from(
        "FamSwap CHARACTER PROJECT\n=========================\n\n\
Put your files NEXT TO this README, at the same paths as in the reference/ folder.\n\
Example: reference/sprites/T_FAM_CHEERS_A_TYPEA/T_FAM_CHEERS_A_TYPEA_0001.png\n\
     ->  sprites/T_FAM_CHEERS_A_TYPEA/T_FAM_CHEERS_A_TYPEA_0001.png\n\n\
Anything missing from the project stays original (or becomes transparent if listed in blank).\n\n\
Rules:\n\
 * Images: PNG with transparency (webp/jpg/tga also work). Ideally the exact size of the original.\n\
 * The character must stand where the original does: sprites are layered (FRONT/BACK)\n\
   over the scene, lip-sync mouths are drawn over the idle videos.\n\
 * Videos: MP4 H.264, same size and FPS, pure green #00FF00 background (chroma key).\n\
   Don't use bright green on the character itself. Keep the original duration if you can.\n\
   Converter: famswap video my_clip.mov --slot T_FAM_BOW_A -o videos/T_FAM_BOW_A.mp4\n\
 * Voice: voice/<LINE>.wav (or .flac/.ogg/.mp3), any sample rate, mono is best.\n\
   The text of every line is in voice_script.tsv. Silence a line with blank = [\"voice/...\"].\n\
 * preview.png in the project root is the package cover (optional).\n\n\
Commands:\n\
  famswap check .      — validate the project and refresh the slots.html gallery\n\
  famswap names .      — list every line where the name changes\n\
  famswap build .      — pack <id>.famchar for sharing\n\
  famswap install <file>.famchar  — install into the game\n\n\
Slots by group:\n",
    );
    for g in Group::all() {
        let n = slots.iter().filter(|x| x.group == g).count();
        s.push_str(&format!("  {:<40} {n}\n", g.title()));
    }
    s
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Original,
    Custom(PathBuf),
    Blank,
}

pub struct SlotCheck<'a> {
    pub slot: &'a Slot,
    pub status: Status,
    pub warnings: Vec<String>,
    pub errors: Vec<String>,
}

pub fn check_project<'a>(dir: &Path, cfg: &ProjectConfig, slots: &'a [Slot]) -> Vec<SlotCheck<'a>> {
    let mut out = Vec::new();
    for s in slots {
        let mut c = SlotCheck {
            slot: s,
            status: Status::Original,
            warnings: vec![],
            errors: vec![],
        };
        if let Some(p) = find_custom(dir, s) {
            c.status = Status::Custom(p.clone());
            match &s.kind {
                SlotKind::Texture { width, height, .. } => match image::image_dimensions(&p) {
                    Ok((w, h)) => {
                        if (w, h) != (*width, *height) {
                            let same_aspect =
                                (w as f64 / h as f64 - *width as f64 / *height as f64).abs() < 0.01;
                            let msg = format!("size {w}x{h}, slot is {width}x{height}");
                            if cfg.fit == Fit::Exact {
                                c.errors.push(msg);
                            } else if same_aspect {
                                if w < *width {
                                    c.warnings
                                        .push(format!("{msg}, will be upscaled and look soft"));
                                }
                            } else {
                                c.warnings.push(format!(
                                    "{msg}, different aspect ratio, fit={:?}",
                                    cfg.fit
                                ));
                            }
                        }
                    }
                    Err(e) => c.errors.push(format!("unreadable: {e}")),
                },
                SlotKind::Video {
                    width,
                    height,
                    duration,
                    fps,
                } => match std::fs::read(&p)
                    .map_err(anyhow::Error::from)
                    .and_then(|d| mp4::probe(&d))
                {
                    Ok(v) => {
                        if v.codec != "avc1" && v.codec != "avc3" {
                            c.errors
                                .push(format!("codec {}, H.264 (avc1) required", v.codec));
                        }
                        if (v.width, v.height) != (*width, *height) {
                            let same_aspect = (v.width as f64 / v.height.max(1) as f64
                                - *width as f64 / (*height).max(1) as f64)
                                .abs()
                                < 0.01;
                            c.warnings.push(format!(
                                "size {}x{}, original is {width}x{height}{}",
                                v.width,
                                v.height,
                                if same_aspect {
                                    ""
                                } else {
                                    ", different aspect ratio, will be stretched"
                                }
                            ));
                        }
                        if (v.duration - duration).abs() > 0.15 {
                            c.warnings.push(format!(
                                "duration {:.2}s, original is {:.2}s",
                                v.duration, duration
                            ));
                        }
                        if *fps > 0.0 && v.fps > 0.0 && (v.fps - fps).abs() > 0.5 {
                            c.warnings
                                .push(format!("FPS {:.2}, original is {:.0}", v.fps, fps));
                        }
                    }
                    Err(e) => c.errors.push(format!("{e}")),
                },
                SlotKind::Audio { duration, .. } => match crate::audio::load(&p) {
                    Ok(a) => {
                        let d = a.duration();
                        if (d - duration).abs() > 0.5 && (d - duration).abs() > duration * 0.25 {
                            c.warnings.push(format!(
                                "duration {d:.2}s, original is {duration:.2}s; the game may cut it off or wait for it"
                            ));
                        }
                        if a.clipped() {
                            c.warnings
                                .push("clipping; lower the recording level".into());
                        } else if a.peak() < 0.01 {
                            c.warnings
                                .push("almost silent; raise the recording level".into());
                        }
                    }
                    Err(e) => c.errors.push(format!("{e:#}")),
                },
            }
        } else if (s.is_texture() || s.is_audio()) && cfg.blank.iter().any(|p| wildcard(p, &s.file))
        {
            c.status = Status::Blank;
        }
        out.push(c);
    }
    let mut folders: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for c in &out {
        if c.slot.group == Group::Sprites {
            let folder = c
                .slot
                .file
                .rsplit_once('/')
                .map(|x| x.0.to_string())
                .unwrap_or_default();
            let e = folders.entry(folder).or_default();
            e.0 += 1;
            if c.status != Status::Original {
                e.1 += 1;
            }
        }
    }
    for c in out.iter_mut() {
        if c.slot.group == Group::Sprites && c.status == Status::Original {
            let folder = c
                .slot
                .file
                .rsplit_once('/')
                .map(|x| x.0.to_string())
                .unwrap_or_default();
            if let Some((total, custom)) = folders.get(&folder)
                && *custom > 0
                && custom < total
            {
                c.warnings.push(
                    "not every frame of this animation is replaced, this one stays original".into(),
                );
            }
        }
    }
    out
}

pub fn text_rules(cfg: &ProjectConfig) -> TextRules {
    let names = cfg
        .names
        .iter()
        .filter(|(_, f)| !(f.full.trim().is_empty() && f.short.trim().is_empty()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    TextRules {
        names,
        overrides: cfg.overrides.clone(),
        replace: cfg.replace.clone(),
    }
}

pub fn build(
    dir: &Path,
    out: &Path,
    sf: &SlotsFile,
    log: &mut dyn FnMut(&str),
) -> Result<Manifest> {
    let cfg = load_config(dir)?;
    let checks = check_project(dir, &cfg, &sf.slots);
    let errors: Vec<String> = checks
        .iter()
        .flat_map(|c| {
            c.errors
                .iter()
                .map(move |e| format!("{}: {e}", c.slot.file))
        })
        .collect();
    if !errors.is_empty() {
        for e in &errors {
            log(&format!("  ERROR {e}"));
        }
        bail!("fix the errors ({}) and run again", errors.len());
    }
    for f in unused_files(dir, &sf.slots) {
        log(&format!("  warning {f}: matches no slot, not packed"));
    }
    let mut w = FamCharWriter::new(out)?;
    let mut man = Manifest {
        format: FORMAT_VERSION,
        id: cfg.id.clone(),
        title: cfg.title.clone(),
        author: cfg.author.clone(),
        version: cfg.version.clone(),
        description: cfg.description.clone(),
        game_build: sf.game_build.clone(),
        tool_version: env!("CARGO_PKG_VERSION").into(),
        text: text_rules(&cfg),
        ..Default::default()
    };
    let n_custom = checks
        .iter()
        .filter(|c| matches!(c.status, Status::Custom(_)))
        .count();
    let mut i = 0;
    for c in &checks {
        match &c.status {
            Status::Original => {}
            Status::Blank => {
                let map = if c.slot.is_audio() {
                    &mut man.voices
                } else {
                    &mut man.textures
                };
                map.insert(c.slot.key.clone(), AssetRef::Special(Special::Blank));
            }
            Status::Custom(p) => {
                i += 1;
                match &c.slot.kind {
                    SlotKind::Texture { width, height, .. } => {
                        let raw = std::fs::read(p)?;
                        let is_png = raw.starts_with(b"\x89PNG");
                        let img = image::load_from_memory(&raw)
                            .with_context(|| p.display().to_string())?;
                        let needs_fit = (img.width(), img.height()) != (*width, *height);
                        let blob = if is_png && !needs_fit {
                            w.add(&raw)?
                        } else {
                            let fitted = fit_image(img.to_rgba8(), *width, *height, cfg.fit)?;
                            let mut buf = Vec::new();
                            fitted.write_to(
                                &mut std::io::Cursor::new(&mut buf),
                                image::ImageFormat::Png,
                            )?;
                            w.add(&buf)?
                        };
                        man.textures
                            .insert(c.slot.key.clone(), AssetRef::Blob { blob });
                    }
                    SlotKind::Video { .. } => {
                        let blob = w.add_file(p)?;
                        man.videos
                            .insert(c.slot.key.clone(), AssetRef::Blob { blob });
                    }
                    SlotKind::Audio { channels, rate, .. } => {
                        let a = crate::audio::load(p)?;
                        let pcm = crate::audio::conform(&a, *channels as usize, *rate);
                        let quality = cfg.voice_quality.unwrap_or(crate::binka::DEFAULT_QUALITY);
                        let v = crate::sound::Voice::encode(&pcm, *rate, quality)
                            .with_context(|| p.display().to_string())?;
                        let blob = w.add(&v.to_bytes())?;
                        man.voices
                            .insert(c.slot.key.clone(), AssetRef::Blob { blob });
                    }
                }
                if i % 20 == 0 || i == n_custom {
                    log(&format!("  packed {i}/{n_custom}"));
                }
            }
        }
        for wmsg in &c.warnings {
            log(&format!("  warning {}: {wmsg}", c.slot.file));
        }
    }
    for name in ["preview.png", "preview.jpg", "preview.webp"] {
        let p = dir.join(name);
        if p.is_file() {
            let img = image::open(&p)?;
            let thumb = img.thumbnail(512, 512);
            let mut buf = Vec::new();
            thumb.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
            man.preview = Some(w.add(&buf)?);
            break;
        }
    }
    if man.textures.is_empty()
        && man.videos.is_empty()
        && man.voices.is_empty()
        && man.text.is_empty()
    {
        bail!("the project replaces nothing; put your files into sprites/, videos/, etc.");
    }
    if man.voices.is_empty() {
        man.format = 1;
    }
    let blobs = w.blob_count();
    let size = w.finish(out, &man)?;
    log(&format!(
        "Built: {} — {} textures, {} videos, {} voice lines, {blobs} unique files, {:.1} MB",
        out.display(),
        man.textures.len(),
        man.videos.len(),
        man.voices.len(),
        size as f64 / 1048576.0
    ));
    Ok(man)
}
