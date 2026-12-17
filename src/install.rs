use crate::famchar::{AssetRef, FamChar, Fit, Special};
use crate::game::{CONTENT_ROOT, Game, MOD_NAME};
use crate::iostore::{ChunkId, ContainerHeader, WriteChunk, chunk_type};
use crate::pak::PakSource;
use crate::slots::{Slot, SlotKind};
use crate::texcodec::{self, Quality};
use crate::{text, zen};
use anyhow::{Context, Result, bail};
use image::RgbaImage;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct Receipt {
    pub tool_version: String,
    pub id: String,
    pub title: String,
    pub author: String,
    pub version: String,
    pub installed_at: String,
    pub textures: usize,
    pub videos: usize,
    #[serde(default)]
    pub voices: usize,
    pub text_lines: usize,
    pub files: Vec<String>,
}

/// "Title v1.0 by nick", leaving out the version and author when they're empty.
pub fn byline(title: &str, version: &str, author: &str) -> String {
    let mut s = title.to_string();
    if !version.is_empty() {
        s += &format!(" v{version}");
    }
    if !author.is_empty() {
        s += &format!(" by {author}");
    }
    s
}

pub fn mod_files(game: &Game) -> Vec<PathBuf> {
    let d = game.mod_dir();
    ["pak", "utoc", "ucas", "json"]
        .iter()
        .map(|e| d.join(format!("{MOD_NAME}.{e}")))
        .collect()
}

pub fn read_receipt(game: &Game) -> Option<Receipt> {
    let p = game.mod_dir().join(format!("{MOD_NAME}.json"));
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

pub fn uninstall(game: &Game) -> Result<bool> {
    let mut any = false;
    for f in mod_files(game) {
        if f.exists() {
            std::fs::remove_file(&f).with_context(|| {
                format!(
                    "remove {} (is the game running? close it and retry)",
                    f.display()
                )
            })?;
            any = true;
        }
    }
    let d = game.mod_dir();
    if d.is_dir() && std::fs::read_dir(&d)?.next().is_none() {
        let _ = std::fs::remove_dir(&d);
    }
    Ok(any)
}

pub fn fit_image(img: RgbaImage, w: u32, h: u32, fit: Fit) -> Result<RgbaImage> {
    let (iw, ih) = img.dimensions();
    if (iw, ih) == (w, h) {
        return Ok(img);
    }
    use image::imageops::{FilterType, overlay, resize};
    Ok(match fit {
        Fit::Exact => bail!("size is {iw}x{ih}, expected exactly {w}x{h}"),
        Fit::Stretch => resize(&img, w, h, FilterType::Lanczos3),
        Fit::Contain | Fit::Cover => {
            let sx = w as f64 / iw as f64;
            let sy = h as f64 / ih as f64;
            let s = if fit == Fit::Contain {
                sx.min(sy)
            } else {
                sx.max(sy)
            };
            let nw = ((iw as f64 * s).round() as u32).max(1);
            let nh = ((ih as f64 * s).round() as u32).max(1);
            let scaled = resize(&img, nw, nh, FilterType::Lanczos3);
            let mut canvas = RgbaImage::new(w, h);
            let x = (w as i64 - nw as i64) / 2;
            let y = (h as i64 - nh as i64) / 2;
            overlay(&mut canvas, &scaled, x, y);
            canvas
        }
    })
}

pub struct InstallOptions {
    pub quality: Quality,
    pub fit: Fit,
    pub dry_run: bool,
}

pub struct Patch {
    pub chunks: Vec<WriteChunk>,
    pub pak_files: Vec<(String, PakSource)>,
    pub text_changes: Vec<text::Change>,
    pub textures: usize,
    pub videos: usize,
    pub voices: usize,
}

fn spills_outside(img: &RgbaImage, [x0, y0, x1, y1]: [u32; 4]) -> bool {
    img.enumerate_pixels()
        .any(|(x, y, p)| p.0[3] > 0 && (x < x0 || x >= x1 || y < y0 || y >= y1))
}

fn widened_sprite(game: &Game, texture_key: &str) -> Result<Option<WriteChunk>> {
    let path = format!(
        "{CONTENT_ROOT}{}.uasset",
        crate::sprite::sprite_key(texture_key)
    );
    let Some(i) = game.toc.find_file(&path) else {
        return Ok(None);
    };
    let mut data = game.toc.read_entry(i)?;
    let Some(g) = crate::sprite::find(&data) else {
        return Ok(None);
    };
    g.widen(&mut data);
    Ok(Some(WriteChunk {
        id: game.toc.entries[i].id,
        data,
        path: Some(path),
    }))
}

pub fn build_patch(
    game: &Game,
    pack: &mut FamChar,
    slots: &[Slot],
    opt: &InstallOptions,
    log: &mut dyn FnMut(&str),
) -> Result<Patch> {
    let slot_map: BTreeMap<&str, &Slot> = slots.iter().map(|s| (s.key.as_str(), s)).collect();
    let man = pack.manifest.clone();
    let mut chunks = Vec::new();
    let mut unknown = Vec::new();

    let total = man.textures.len();
    let mut done = 0usize;
    let mut widened = 0usize;
    let mut decoded: BTreeMap<usize, RgbaImage> = BTreeMap::new();
    for (key, aref) in &man.textures {
        let Some(slot) = slot_map.get(key.as_str()) else {
            unknown.push(key.clone());
            continue;
        };
        let SlotKind::Texture { .. } = &slot.kind else {
            continue;
        };
        let vpath = format!("{CONTENT_ROOT}{key}.uasset");
        let idx = game
            .toc
            .find_file(&vpath)
            .with_context(|| format!("{vpath} not found in the game"))?;
        let mut data = game.toc.read_entry(idx)?;
        let pkg = zen::ZenPackage::parse(&data)?;
        let tex = zen::parse_texture(&data, &pkg)?;
        let mip0 = &tex.mips[0];
        let img = match aref {
            AssetRef::Special(Special::Blank) => RgbaImage::new(mip0.width, mip0.height),
            AssetRef::Blob { blob } => {
                if !decoded.contains_key(blob) {
                    let bytes = pack.read_blob(*blob)?;
                    let im = image::load_from_memory(&bytes)
                        .with_context(|| format!("image for {key}"))?
                        .to_rgba8();
                    decoded.insert(*blob, im);
                }
                fit_image(decoded[blob].clone(), mip0.width, mip0.height, opt.fit)
                    .with_context(|| key.clone())?
            }
        };
        if let Some(v) = slot.visible
            && spills_outside(&img, v)
            && let Some(c) = widened_sprite(game, key)?
        {
            chunks.push(c);
            widened += 1;
        }
        let pkg_id = game.toc.entries[idx].id.id();
        let mut bulk: Option<Vec<u8>> = None;
        let mut cur = img;
        for (mi, m) in tex.mips.iter().enumerate() {
            if mi > 0 {
                cur = image::imageops::resize(
                    &cur,
                    m.width,
                    m.height,
                    image::imageops::FilterType::Triangle,
                );
            }
            let enc = texcodec::encode(&tex.pixel_format, &cur, opt.quality)?;
            if enc.len() != m.size {
                bail!("{key}: encoded mip size {} ≠ {}", enc.len(), m.size);
            }
            match m.loc {
                zen::PayloadLoc::Inline(at) => data[at..at + m.size].copy_from_slice(&enc),
                zen::PayloadLoc::BulkChunk(off) => {
                    if bulk.is_none() {
                        bulk = Some(game.toc.read_chunk(&ChunkId::new(
                            pkg_id,
                            0,
                            chunk_type::BULK_DATA,
                        ))?);
                    }
                    bulk.as_mut().unwrap()[off..off + m.size].copy_from_slice(&enc);
                }
            }
        }
        chunks.push(WriteChunk {
            id: game.toc.entries[idx].id,
            data,
            path: Some(vpath.clone()),
        });
        if let Some(b) = bulk {
            chunks.push(WriteChunk {
                id: ChunkId::new(pkg_id, 0, chunk_type::BULK_DATA),
                data: b,
                path: Some(vpath.replace(".uasset", ".ubulk")),
            });
        }
        done += 1;
        if done.is_multiple_of(10) || done == total {
            log(&format!("  textures: {done}/{total}"));
        }
    }
    if widened > 0 {
        log(&format!(
            "  sprites widened to the full texture (art outside the original area): {widened}"
        ));
    }

    let mut text_changes = Vec::new();
    if !man.text.is_empty() {
        let mut tables: Vec<(String, usize)> = game
            .toc
            .files
            .iter()
            .filter(|(p, _)| {
                p.starts_with(&format!(
                    "{CONTENT_ROOT}{}{}",
                    text::TEXT_DIR,
                    text::TEXT_PREFIX
                )) && p.ends_with(".uasset")
            })
            .map(|(p, i)| (p.clone(), *i))
            .collect();
        tables.sort();
        for (path, idx) in tables {
            let data = game.toc.read_entry(idx)?;
            let pkg = zen::ZenPackage::parse(&data)?;
            let mut ta = match text::parse(&data, &pkg) {
                Ok(t) => t,
                Err(e) => {
                    log(&format!("  ! skipped table {path}: {e}"));
                    continue;
                }
            };
            let asset = path
                .rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".uasset")
                .to_string();
            let ch = text::apply(&asset, &mut ta, &man.text);
            if ch.is_empty() {
                continue;
            }
            text_changes.extend(ch);
            let out = text::rebuild(&data, &pkg, &ta);
            chunks.push(WriteChunk {
                id: game.toc.entries[idx].id,
                data: out,
                path: Some(path),
            });
        }
        log(&format!("  text: {} lines changed", text_changes.len()));
    }

    let mut voices = 0usize;
    let total_voices = man.voices.len();
    for (key, aref) in &man.voices {
        let Some(slot) = slot_map.get(key.as_str()) else {
            unknown.push(key.clone());
            continue;
        };
        let SlotKind::Audio {
            channels,
            rate,
            duration,
        } = slot.kind
        else {
            continue;
        };
        let vpath = format!("{CONTENT_ROOT}{key}.uasset");
        let idx = game
            .toc
            .find_file(&vpath)
            .with_context(|| format!("{vpath} not found in the game"))?;
        let data = game.toc.read_entry(idx)?;
        let pkg = zen::ZenPackage::parse(&data)?;
        let sw = crate::sound::SoundWave::parse(&data, &pkg).with_context(|| key.clone())?;
        let voice = match aref {
            AssetRef::Special(Special::Blank) => crate::sound::Voice::silence(
                channels as usize,
                rate,
                (duration * rate as f64).round() as usize,
            )?,
            AssetRef::Blob { blob } => crate::sound::Voice::from_bytes(&pack.read_blob(*blob)?)
                .with_context(|| format!("voice line for {key}"))?,
        };
        let (pkg_data, ubulk) = sw.rebuild(&data, &pkg, &voice.stream, Some(&voice.envelope))?;
        let pkg_id = game.toc.entries[idx].id.id();
        chunks.push(WriteChunk {
            id: game.toc.entries[idx].id,
            data: pkg_data,
            path: Some(vpath.clone()),
        });
        chunks.push(WriteChunk {
            id: ChunkId::new(pkg_id, 0, chunk_type::BULK_DATA),
            data: ubulk,
            path: Some(vpath.replace(".uasset", ".ubulk")),
        });
        voices += 1;
        if voices.is_multiple_of(50) || voices == total_voices {
            log(&format!("  voice lines: {voices}/{total_voices}"));
        }
    }

    let mut pak_files = Vec::new();
    let tmp_dir = std::env::temp_dir().join(format!("famswap-{}", std::process::id()));
    for (key, aref) in &man.videos {
        if !slot_map.contains_key(key.as_str()) {
            unknown.push(key.clone());
            continue;
        }
        let AssetRef::Blob { blob } = aref else {
            continue;
        };
        let data = pack.read_blob(*blob)?;
        let path = format!("{CONTENT_ROOT}{key}.mp4");
        std::fs::create_dir_all(&tmp_dir)?;
        let staged = tmp_dir.join(format!("{blob}.mp4"));
        if !staged.exists() {
            std::fs::write(&staged, &data)?;
        }
        pak_files.push((path, PakSource::File(staged)));
    }
    let (unsupported, missing): (Vec<&String>, Vec<&String>) = unknown.iter().partition(|k| {
        game.toc
            .find_file(&format!("{CONTENT_ROOT}{k}.uasset"))
            .is_some()
            || game.pak.find(&format!("{CONTENT_ROOT}{k}.mp4")).is_some()
    });
    let sample = |keys: &[&String]| {
        let mut s = keys
            .iter()
            .take(5)
            .map(|k| k.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if keys.len() > 5 {
            s.push_str(", …");
        }
        s
    };
    if !missing.is_empty() {
        log(&format!(
            "  ! {} slot(s) from the package not found in this game version (skipped): {}",
            missing.len(),
            sample(&missing)
        ));
    }
    if !unsupported.is_empty() {
        log(&format!(
            "  ! {} slot(s) from the package aren't supported by this FamSwap version, \
             probably made with a newer or modified one (skipped, these stay original): {}",
            unsupported.len(),
            sample(&unsupported)
        ));
    }
    let textures = man.textures.len()
        - unknown
            .iter()
            .filter(|k| man.textures.contains_key(*k))
            .count();
    let videos = pak_files.len();
    Ok(Patch {
        chunks,
        pak_files,
        text_changes,
        textures,
        videos,
        voices,
    })
}

pub fn install(
    game: &Game,
    pack_path: &Path,
    opt: &InstallOptions,
    log: &mut dyn FnMut(&str),
) -> Result<Patch> {
    let mut pack = FamChar::open(pack_path)?;
    let m = pack.manifest.clone();
    log(&format!(
        "Character: {}",
        byline(&m.title, &m.version, &m.author)
    ));
    let fp = game.build_fingerprint();
    if !m.game_build.is_empty() && m.game_build != fp {
        log(
            "  ! the package was built for a different game build; most slots usually still match, check the result",
        );
    }
    log("Scanning character slots in the game…");
    let slots = crate::slots::discover(game)?;
    let mut patch = build_patch(game, &mut pack, &slots, opt, log)?;
    if opt.dry_run {
        log("Dry run: nothing was written.");
        return Ok(patch);
    }
    write_mod(game, &mut patch, &m, log)?;
    Ok(patch)
}

pub fn write_mod(
    game: &Game,
    patch: &mut Patch,
    m: &crate::famchar::Manifest,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let dir = game.mod_dir();
    std::fs::create_dir_all(&dir)?;
    uninstall(game)?;
    std::fs::create_dir_all(&dir)?;
    let utoc = dir.join(format!("{MOD_NAME}.utoc"));
    let pak = dir.join(format!("{MOD_NAME}.pak"));

    let base_hdr_idx = game
        .toc
        .entries
        .iter()
        .position(|e| e.id.ty() == chunk_type::CONTAINER_HEADER)
        .context("game has no container header")?;
    let base_hdr = ContainerHeader::parse(&game.toc.read_entry(base_hdr_idx)?)?;
    let container_id =
        u64::from_le_bytes(blake3::hash(MOD_NAME.as_bytes()).as_bytes()[..8].try_into()?);
    let mut pkgs = Vec::new();
    for c in &patch.chunks {
        if c.id.ty() == chunk_type::EXPORT_BUNDLE_DATA {
            let e = base_hdr
                .entries
                .get(&c.id.id())
                .context("package missing from the game container header")?;
            pkgs.push((c.id.id(), e.clone()));
        }
    }
    let mut chunks = std::mem::take(&mut patch.chunks);
    if !chunks.is_empty() {
        chunks.push(WriteChunk {
            id: ChunkId::new(container_id, 0, chunk_type::CONTAINER_HEADER),
            data: ContainerHeader::write(base_hdr.version, container_id, &pkgs),
            path: None,
        });
        crate::iostore::write_container(&utoc, container_id, &chunks)?;
    }
    patch.chunks = chunks;

    let mut files = std::mem::take(&mut patch.pak_files);
    let marker = format!(
        "FamSwap character mod\nid: {}\ntitle: {}\nauthor: {}\nversion: {}\n",
        m.id, m.title, m.author, m.version
    );
    files.push((
        format!("{CONTENT_ROOT}FamSwap/famswap.txt"),
        PakSource::Bytes(marker.into_bytes()),
    ));
    crate::pak::write_pak(&pak, &files)?;
    for (_, src) in &files {
        if let PakSource::File(p) = src {
            let _ = std::fs::remove_file(p);
        }
    }
    patch.pak_files = files;

    let receipt = Receipt {
        tool_version: env!("CARGO_PKG_VERSION").into(),
        id: m.id.clone(),
        title: m.title.clone(),
        author: m.author.clone(),
        version: m.version.clone(),
        installed_at: now_string(),
        textures: patch.textures,
        videos: patch.videos,
        voices: patch.voices,
        text_lines: patch.text_changes.len(),
        files: mod_files(game)
            .iter()
            .filter(|p| p.exists() || p.extension().map(|e| e == "json").unwrap_or(false))
            .map(|p| p.display().to_string())
            .collect(),
    };
    std::fs::write(
        dir.join(format!("{MOD_NAME}.json")),
        serde_json::to_vec_pretty(&receipt)?,
    )?;
    log(&format!("Done: mod written to {}", dir.display()));
    Ok(())
}

pub fn now_string() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{mo:02}-{d:02} {:02}:{:02} UTC",
        rem / 3600,
        (rem % 3600) / 60
    )
}
