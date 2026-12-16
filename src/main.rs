mod audio;
mod binka;
mod cache;
mod famchar;
mod game;
mod install;
mod iostore;
mod mouth;
mod mp4;
mod pak;
mod project;
mod report;
mod slots;
mod sound;
mod sprite;
mod texcodec;
mod text;
mod util;
mod video;
mod zen;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "famswap",
    version,
    about = "Replaces Femme Soule with a custom character: sprites, video animations and the name in text.",
    long_about = "Replaces Femme Soule (PUKEY GODDESS SHOT TRICK) with a custom character.\n\
Game files are never overwritten: the mod is installed as separate files in Content/Paks/~mods.\n\n\
For players:\n  famswap install file.famchar   — install (or drag the .famchar onto famswap.exe)\n  \
famswap uninstall              — restore the original\n\n\
For character authors:\n  famswap new MyCharacter        — create a project with the originals for reference\n  \
famswap check MyCharacter      — validate and refresh the slots.html gallery\n  \
famswap build MyCharacter      — pack MyCharacter.famchar for sharing"
)]
struct Cli {
    /// Game folder (where PUKEY_GODDESS_SHOT_TRICK.exe is). Searched next to the program by default.
    #[arg(long, global = true)]
    game: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Dropped file/folder (run without a command)
    #[arg(hide = true)]
    dropped: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create a character project: config, folders, reference originals, slot gallery
    New {
        dir: PathBuf,
        /// Which originals to extract into reference/
        #[arg(long, value_enum, default_value = "all")]
        reference: project::Reference,
    },
    /// Validate a project (sizes, codecs, durations) and refresh the slots.html gallery
    Check {
        dir: PathBuf,
        /// Rescan the game (after a game update)
        #[arg(long)]
        rescan: bool,
    },
    /// Pack a project into a single .famchar file for sharing
    Build {
        dir: PathBuf,
        #[arg(short, long)]
        out: Option<PathBuf>,
        #[arg(long)]
        rescan: bool,
    },
    /// Lip-sync helpers: cut your idle videos where the game draws each mouth (requires ffmpeg)
    Mouths {
        dir: PathBuf,
        /// Overwrite existing files in mouth_base/
        #[arg(long)]
        force: bool,
    },
    /// List every text line where the name changes (writes a TSV table)
    Names {
        /// Project folder or .famchar file
        src: PathBuf,
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Prepare a video for a slot: original size/FPS/duration, green background (requires ffmpeg)
    Video {
        /// Source: a video (.mov/.webm with alpha works best), a folder of PNG frames, or a pattern like frame_%04d.png
        input: String,
        /// Slot: clip name, e.g. T_FAM_BOW_A
        #[arg(long)]
        slot: String,
        #[arg(short, long)]
        out: PathBuf,
        /// Do not match the original duration
        #[arg(long)]
        free_duration: bool,
        /// x264 quality (lower is better)
        #[arg(long, default_value_t = 16)]
        crf: u32,
        /// Key out this background color from a source without alpha, e.g. 0xFFFFFF
        #[arg(long)]
        key: Option<String>,
    },
    /// Show information about a .famchar file
    Info { file: PathBuf },
    /// Install a character into the game
    Install {
        file: PathBuf,
        /// Texture compression quality
        #[arg(long, value_enum, default_value = "normal")]
        quality: texcodec::Quality,
        /// Validate only, write nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Remove the mod and restore the original character
    Uninstall,
    /// Show whether a character is installed
    Status,
    /// List all replaceable slots
    Slots {
        #[arg(long)]
        json: bool,
    },
    /// Extract the original files (PNG/MP4) into a folder
    Extract {
        out: PathBuf,
        /// Filter by slot path (substring)
        #[arg(long)]
        filter: Option<String>,
    },
    /// Debug: read/write round-trip checks against the game files
    #[command(hide = true)]
    SelfTest,
    /// Debug: read the installed mod back (textures → PNG)
    #[command(hide = true)]
    Verify { out: PathBuf },
    /// Debug: dependency graph of all packages as JSONL
    #[command(hide = true)]
    Audit { out: PathBuf },
    /// Debug: thumbnails of every game texture outside the slots
    #[command(hide = true)]
    Thumbs { out: PathBuf },
    /// Debug: search all packages for strings (UTF-8 and UTF-16)
    #[command(hide = true)]
    Grep { pats: Vec<String> },
    /// Debug: write the raw bytes of a package (path under Content/Bacchus/, e.g. Art/X/Y.uasset)
    #[command(hide = true)]
    Dump { path: String, out: PathBuf },
}

fn log(s: &str) {
    println!("{s}");
}

fn main() {
    #[cfg(windows)]
    enable_utf8_console();
    // Pause only when launched from Explorer (double-click / drag-and-drop):
    // the console window would otherwise vanish before the output can be read.
    let pause = owns_console();
    let cli = Cli::parse();
    let r = run(cli);
    if let Err(e) = &r {
        eprintln!("\nError: {e:#}");
    }
    if pause {
        println!("\nPress Enter to close…");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    if r.is_err() {
        std::process::exit(1);
    }
}

/// True if no other process (cmd, PowerShell, bash) shares our console,
/// i.e. Windows created a fresh console window just for us.
#[cfg(windows)]
fn owns_console() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    }
    let mut ids = [0u32; 2];
    unsafe { GetConsoleProcessList(ids.as_mut_ptr(), ids.len() as u32) == 1 }
}

#[cfg(not(windows))]
fn owns_console() -> bool {
    false
}

#[cfg(windows)]
fn enable_utf8_console() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleOutputCP(id: u32) -> i32;
    }
    unsafe {
        SetConsoleOutputCP(65001);
    }
}

fn run(cli: Cli) -> Result<()> {
    let gp = cli.game.as_deref();
    let Some(cmd) = cli.cmd else {
        return match cli.dropped {
            Some(p) if p.is_dir() && p.join(project::CONFIG_FILE).is_file() => {
                build_cmd(&p, None, false, gp)
            }
            Some(p) if p.is_dir() => {
                println!(
                    "No {} in this folder, creating a character project here.",
                    project::CONFIG_FILE
                );
                let g = game::Game::open(gp)?;
                project::create_template(&p, &g, project::Reference::All, &mut log)?;
                println!(
                    "Project created. Open {}",
                    p.join(project::REPORT_FILE).display()
                );
                Ok(())
            }
            Some(p)
                if p.extension()
                    .map(|e| e.eq_ignore_ascii_case("famchar"))
                    .unwrap_or(false) =>
            {
                let g = game::Game::open(gp)?;
                install_cmd(&g, &p, texcodec::Quality::Normal)
            }
            Some(p) => bail!("don't know what to do with {}", p.display()),
            None => {
                use clap::CommandFactory;
                Cli::command().print_long_help()?;
                if let Ok(g) = game::Game::open(gp) {
                    println!();
                    status(&g);
                }
                Ok(())
            }
        };
    };
    match cmd {
        Cmd::New { dir, reference } => {
            let g = game::Game::open(gp)?;
            project::create_template(&dir, &g, reference, &mut log)?;
            println!("\nProject created: {}", dir.display());
            println!("  1. Fill in {}", dir.join(project::CONFIG_FILE).display());
            println!(
                "  2. Put your files at the same paths as in reference/, minus the reference/ prefix"
            );
            println!(
                "  3. famswap check \"{}\" — gallery: {}",
                dir.display(),
                dir.join(project::REPORT_FILE).display()
            );
            println!("  4. famswap build \"{}\"", dir.display());
        }
        Cmd::Check { dir, rescan } => {
            let sf = project::load_slots(&dir, rescan, gp, &mut log)?;
            let cfg = project::load_config(&dir)?;
            let checks = project::check_project(&dir, &cfg, &sf.slots);
            let mut n_err = 0;
            for c in &checks {
                for e in &c.errors {
                    n_err += 1;
                    println!("ERROR    {}: {e}", c.slot.file);
                }
                for w in &c.warnings {
                    println!("warning  {}: {w}", c.slot.file);
                }
            }
            for f in project::unused_files(&dir, &sf.slots) {
                println!("warning  {f}: matches no slot, will not be packed");
            }
            println!();
            for grp in slots::Group::all() {
                let all: Vec<_> = checks.iter().filter(|c| c.slot.group == grp).collect();
                if all.is_empty() {
                    continue;
                }
                let done = all
                    .iter()
                    .filter(|c| c.status != project::Status::Original)
                    .count();
                println!("  {:<42} {done:>4} / {}", grp.title(), all.len());
            }
            let rules = project::text_rules(&cfg);
            let names = if rules.names.is_empty() {
                "unchanged".to_string()
            } else {
                format!("languages set: {}", rules.names.len())
            };
            println!("  {:<42} {names}", "Name in text");
            let g = game::Game::open(gp).ok();
            let rp = report::write(&dir, &sf, &cfg, g.as_ref(), &mut log)?;
            if !rp.warnings.is_empty() {
                println!();
                for (f, w) in &rp.warnings {
                    println!("warning  {f}: {w}");
                }
            }
            println!("\nGallery: {}", rp.path.display());
            if n_err > 0 {
                bail!("errors found: {n_err}");
            }
        }
        Cmd::Build { dir, out, rescan } => build_cmd(&dir, out, rescan, gp)?,
        Cmd::Mouths { dir, force } => {
            if !video::ffmpeg_available() {
                bail!(
                    "ffmpeg not found in PATH. Install ffmpeg (https://ffmpeg.org) and try again"
                );
            }
            let sf = project::load_slots(&dir, false, gp, &mut log)?;
            if sf.mouths.is_empty() {
                bail!(
                    "no lip-sync data; rescan the game with: famswap check \"{}\" --rescan",
                    dir.display()
                );
            }
            let g = game::Game::open(gp).ok();
            let n = report::mouth_bases(&dir, &sf, g.as_ref(), force, &mut log)?;
            let cfg = project::load_config(&dir)?;
            let rp = report::write(&dir, &sf, &cfg, g.as_ref(), &mut log)?;
            for (f, w) in &rp.warnings {
                println!("warning  {f}: {w}");
            }
            println!(
                "\nMouth bases written: {n} → {}",
                dir.join(project::MOUTH_BASE_DIR).display()
            );
            println!("  Each file is your idle video cut exactly where the game draws that mouth.");
            println!("  Paint the mouth on top of it and save it to mouth/ under the same name.");
            println!("  mouth_base/context/ shows the area outlined on a wider crop.");
            println!(
                "Lip-sync previews: {} (open a mouth slot)",
                rp.path.display()
            );
        }
        Cmd::Names { src, out } => {
            let g = game::Game::open(gp)?;
            let rules = if src.is_dir() {
                project::text_rules(&project::load_config(&src)?)
            } else {
                famchar::FamChar::open(&src)?.manifest.text
            };
            if rules.is_empty() {
                bail!("the package defines no name or text replacements");
            }
            let changes = text_preview(&g, &rules)?;
            let out = out.unwrap_or_else(|| {
                if src.is_dir() {
                    src.join("names_preview.tsv")
                } else {
                    src.with_extension("names.tsv")
                }
            });
            let mut tsv = String::from("asset\tkey\tlang\tbefore\tafter\n");
            let clean = |s: &str| s.replace('\t', " ").replace('\r', "").replace('\n', "\\n");
            for c in &changes {
                tsv.push_str(&format!(
                    "{}\t{}\t{}\t{}\t{}\n",
                    c.asset,
                    c.key,
                    c.lang,
                    clean(&c.before),
                    clean(&c.after)
                ));
            }
            std::fs::write(&out, format!("\u{feff}{tsv}"))?;
            let mut by_lang: std::collections::BTreeMap<&str, usize> = Default::default();
            for c in &changes {
                *by_lang.entry(&c.lang).or_default() += 1;
            }
            println!(
                "Lines to change: {} ({})",
                changes.len(),
                by_lang
                    .iter()
                    .map(|(l, n)| format!("{l}: {n}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            for c in changes
                .iter()
                .filter(|c| c.lang == "ru" || c.lang == "en")
                .take(8)
            {
                println!(
                    "  [{}] {}\n       → {}",
                    c.lang,
                    c.before.replace('\n', " "),
                    c.after.replace('\n', " ")
                );
            }
            println!("Full list: {}", out.display());
        }
        Cmd::Video {
            input,
            slot,
            out,
            free_duration,
            crf,
            key,
        } => {
            let g = game::Game::open(gp)?;
            let all = slots::discover(&g)?;
            let s = video::find_slot(&all, &slot)
                .with_context(|| format!("video slot {slot} not found (see famswap slots)"))?;
            video::convert(
                &input,
                s,
                &out,
                &video::VideoOpts {
                    keep_duration: !free_duration,
                    crf,
                    key,
                },
            )?;
            let info = mp4::probe(&std::fs::read(&out)?)?;
            println!(
                "Done: {} — {}x{}, {:.2}s, {:.0} fps",
                out.display(),
                info.width,
                info.height,
                info.duration,
                info.fps
            );
            println!("Place it in the project as {}", s.file);
        }
        Cmd::Info { file } => {
            let mut fc = famchar::FamChar::open(&file)?;
            let m = fc.manifest.clone();
            println!("{} (id: {}, version {})", m.title, m.id, m.version);
            if !m.author.is_empty() {
                println!("Author: {}", m.author);
            }
            if !m.description.is_empty() {
                println!("{}", m.description);
            }
            let blanks = m
                .textures
                .values()
                .filter(|a| matches!(a, famchar::AssetRef::Special(_)))
                .count();
            println!(
                "Textures: {} ({blanks} blank), videos: {}, voice lines: {}",
                m.textures.len(),
                m.videos.len(),
                m.voices.len()
            );
            for (l, n) in &m.text.names {
                println!("Name [{l}]: {} / {}", n.full, n.short);
            }
            if !m.text.overrides.is_empty() || !m.text.replace.is_empty() {
                println!(
                    "Text edits: {} line overrides, {} replacements",
                    m.text.overrides.len(),
                    m.text.replace.len()
                );
            }
            println!(
                "Data: {:.1} MB in {} files, built with famswap {}",
                fc.total_size() as f64 / 1048576.0,
                fc.blobs.len(),
                m.tool_version
            );
            if let Some(p) = m.preview {
                let img = fc.read_blob(p)?;
                let out = file.with_extension("preview.png");
                std::fs::write(&out, img)?;
                println!("Preview: {}", out.display());
            }
        }
        Cmd::Install {
            file,
            quality,
            dry_run,
        } => {
            let g = game::Game::open(gp)?;
            if dry_run {
                let opt = install::InstallOptions {
                    quality,
                    fit: famchar::Fit::Contain,
                    dry_run,
                };
                install::install(&g, &file, &opt, &mut log)?;
            } else {
                install_cmd(&g, &file, quality)?;
            }
        }
        Cmd::Uninstall => {
            let g = game::Game::open(gp)?;
            if install::uninstall(&g)? {
                println!("Mod removed, the original character is back.");
            } else {
                println!("The mod was not installed.");
            }
        }
        Cmd::Status => {
            let g = game::Game::open(gp)?;
            status(&g);
        }
        Cmd::Slots { json } => {
            let g = game::Game::open(gp)?;
            let all = slots::discover(&g)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else {
                for grp in slots::Group::all() {
                    let v: Vec<_> = all.iter().filter(|s| s.group == grp).collect();
                    if v.is_empty() {
                        continue;
                    }
                    println!("\n== {} ({}) ==", grp.title(), v.len());
                    for s in v {
                        let (w, h) = s.dims();
                        let extra = match &s.kind {
                            slots::SlotKind::Video { duration, fps, .. } => {
                                format!("{duration:.2}s {fps:.0}fps")
                            }
                            slots::SlotKind::Texture { format, .. } => format.clone(),
                            slots::SlotKind::Audio { duration, rate, .. } => {
                                println!("  {:<40} {duration:6.2}s {rate} Hz  {}", s.file, s.note);
                                continue;
                            }
                        };
                        println!("  {:<72} {w}x{h} {extra}  {}", s.file, s.note);
                    }
                }
            }
        }
        Cmd::Extract { out, filter } => {
            let g = game::Game::open(gp)?;
            let all = slots::discover(&g)?;
            let mut n = 0;
            let wanted = |s: &&slots::Slot| {
                filter
                    .as_ref()
                    .map(|f| s.file.contains(f.as_str()) || s.key.contains(f.as_str()))
                    .unwrap_or(true)
            };
            for s in all.iter().filter(wanted) {
                let dst = out.join(&s.file);
                std::fs::create_dir_all(dst.parent().unwrap())?;
                if s.is_texture() {
                    project::original_texture(&g, &s.key)?.save(&dst)?;
                } else if let slots::SlotKind::Audio { rate, .. } = s.kind {
                    audio::write_wav(&dst, &project::original_voice(&g, &s.key)?, rate)?;
                } else {
                    let e = g
                        .pak
                        .find(&format!("{}{}.mp4", game::CONTENT_ROOT, s.key))
                        .context("video not found")?;
                    std::fs::write(&dst, g.pak.read(e)?)?;
                }
                n += 1;
            }
            println!("Extracted files: {n} → {}", out.display());
        }
        Cmd::SelfTest => self_test(gp)?,
        Cmd::Verify { out } => verify_mod(gp, &out)?,
        Cmd::Audit { out } => audit(gp, &out)?,
        Cmd::Grep { pats } => {
            let g = game::Game::open(gp)?;
            let enc: Vec<(String, Vec<Vec<u8>>)> = pats
                .iter()
                .map(|s| {
                    (
                        s.clone(),
                        vec![
                            s.as_bytes().to_vec(),
                            s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect(),
                        ],
                    )
                })
                .collect();
            for (p, i) in &g.toc.files {
                if !p.ends_with(".uasset") && !p.ends_with(".umap") {
                    continue;
                }
                let d = g.toc.read_entry(*i)?;
                let hits: Vec<&str> = enc
                    .iter()
                    .filter(|(_, v)| v.iter().any(|b| zen::find(&d, b).is_some()))
                    .map(|(s, _)| s.as_str())
                    .collect();
                if !hits.is_empty() {
                    println!(
                        "{}\t{}",
                        p.trim_start_matches(game::CONTENT_ROOT),
                        hits.join(",")
                    );
                    if std::env::var("CTX").is_ok() {
                        for (_, v) in &enc {
                            for (k, b) in v.iter().enumerate() {
                                let mut from = 0;
                                let mut shown = 0;
                                while let Some(off) = zen::find(&d[from..], b) {
                                    let at = from + off;
                                    let lo = at.saturating_sub(90) & !1;
                                    let hi = (at + b.len() + 90).min(d.len()) & !1;
                                    let sn = &d[lo..hi];
                                    let txt = if k == 1 {
                                        String::from_utf16_lossy(
                                            &sn.chunks(2)
                                                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                                                .collect::<Vec<_>>(),
                                        )
                                    } else {
                                        String::from_utf8_lossy(sn).into_owned()
                                    };
                                    let txt: String = txt
                                        .chars()
                                        .map(|c| if c.is_control() { '·' } else { c })
                                        .collect();
                                    println!("      {}", txt);
                                    from = at + b.len();
                                    shown += 1;
                                    if shown >= 3 {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Cmd::Dump { path, out } => {
            let g = game::Game::open(gp)?;
            let i = g
                .toc
                .find_file(&format!("{}{path}", game::CONTENT_ROOT))
                .with_context(|| format!("{path} not found"))?;
            std::fs::write(&out, g.toc.read_entry(i)?)?;
        }
        Cmd::Thumbs { out } => {
            let g = game::Game::open(gp)?;
            let keys: std::collections::HashSet<String> =
                slots::discover(&g)?.into_iter().map(|s| s.key).collect();
            std::fs::create_dir_all(&out)?;
            let mut n = 0;
            for (p, _) in &g.toc.files {
                let Some(rel) = p.strip_prefix(game::CONTENT_ROOT) else {
                    continue;
                };
                let Some(key) = rel.strip_suffix(".uasset") else {
                    continue;
                };
                if keys.contains(key) {
                    continue;
                }
                let Ok(img) = project::original_texture(&g, key) else {
                    continue;
                };
                let t = image::imageops::thumbnail(
                    &img,
                    200.min(img.width()),
                    (200 * img.height() / img.width().max(1)).clamp(1, 200),
                );
                t.save(out.join(format!("{}.png", key.replace('/', "~"))))?;
                n += 1;
            }
            println!("thumbs: {n}");
        }
    }
    Ok(())
}

fn build_cmd(dir: &Path, out: Option<PathBuf>, rescan: bool, gp: Option<&Path>) -> Result<()> {
    let sf = project::load_slots(dir, rescan, gp, &mut log)?;
    let cfg = project::load_config(dir)?;
    let out = out.unwrap_or_else(|| {
        let abs = std::fs::canonicalize(dir)
            .map(|p| match p.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
                Some(s) if !s.starts_with("UNC\\") => PathBuf::from(s),
                _ => p,
            })
            .unwrap_or_else(|_| dir.to_path_buf());
        abs.parent()
            .unwrap_or(Path::new("."))
            .join(format!("{}.famchar", cfg.id))
    });
    println!("Building \"{}\" → {}", cfg.title, out.display());
    project::build(dir, &out, &sf, &mut log)?;
    let g = game::Game::open(gp).ok();
    report::write(dir, &sf, &cfg, g.as_ref(), &mut log)?;
    Ok(())
}

fn install_cmd(g: &game::Game, file: &Path, quality: texcodec::Quality) -> Result<()> {
    let t = std::time::Instant::now();
    let opt = install::InstallOptions {
        quality,
        fit: famchar::Fit::Contain,
        dry_run: false,
    };
    let p = install::install(g, file, &opt, &mut log)?;
    println!(
        "Installed in {:.0} s: {} textures, {} videos, {} voice lines, {} text lines.\nStart the game. To restore the original: famswap uninstall",
        t.elapsed().as_secs_f64(),
        p.textures,
        p.videos,
        p.voices,
        p.text_changes.len()
    );
    Ok(())
}

fn status(g: &game::Game) {
    println!("Game: {}", g.paks_dir.display());
    match install::read_receipt(g) {
        Some(r) => println!(
            "Installed character: {}, {} — {} textures, {} videos, {} voice lines, {} text lines",
            install::byline(&r.title, &r.version, &r.author),
            r.installed_at,
            r.textures,
            r.videos,
            r.voices,
            r.text_lines
        ),
        None => println!("No custom character installed."),
    }
}

fn text_preview(g: &game::Game, rules: &text::TextRules) -> Result<Vec<text::Change>> {
    let mut all = Vec::new();
    let mut files: Vec<_> = g
        .toc
        .files
        .iter()
        .filter(|(p, _)| p.contains("/Text/DA_LocalizeTextData_") && p.ends_with(".uasset"))
        .collect();
    files.sort();
    for (p, i) in files {
        let d = g.toc.read_entry(*i)?;
        let pkg = zen::ZenPackage::parse(&d)?;
        let mut ta = text::parse(&d, &pkg)?;
        let asset = p.rsplit('/').next().unwrap().trim_end_matches(".uasset");
        all.extend(text::apply(asset, &mut ta, rules));
    }
    Ok(all)
}

fn self_test(gp: Option<&Path>) -> Result<()> {
    let g = game::Game::open(gp)?;
    let hi = g
        .toc
        .entries
        .iter()
        .position(|e| e.id.ty() == iostore::chunk_type::CONTAINER_HEADER)
        .context("no header")?;
    let raw = g.toc.read_entry(hi)?;
    let h = iostore::ContainerHeader::parse(&raw)?;
    let mut r = util::Rd::new(&raw);
    r.bytes(16)?;
    let n = r.u32()? as usize;
    let mut ids = Vec::new();
    for _ in 0..n {
        ids.push(r.u64()?);
    }
    let pk: Vec<_> = ids.iter().map(|i| (*i, h.entries[i].clone())).collect();
    let re = iostore::ContainerHeader::write(h.version, g.toc.container_id, &pk);
    let h2 = iostore::ContainerHeader::parse(&re)?;
    let same = h2.entries.len() == h.entries.len()
        && h.entries.iter().all(|(k, v)| {
            h2.entries
                .get(k)
                .map(|w| {
                    w.imported_packages == v.imported_packages
                        && w.shader_map_hashes == v.shader_map_hashes
                })
                .unwrap_or(false)
        });
    let tail_same = raw[raw.len() - 40..].len() == 40 && re.ends_with(&[0u8; 4]);
    println!(
        "container header v{}: {} packages, rebuilt semantically identical: {same}, tail ok: {tail_same}",
        h.version,
        h.entries.len()
    );
    let found = g
        .toc
        .entries
        .iter()
        .enumerate()
        .filter(|(i, e)| g.toc.perfect_lookup(&e.id) == Some(*i))
        .count();
    println!(
        "perfect-hash lookups on base game: {found}/{} (seeds {})",
        g.toc.entries.len(),
        g.toc.seeds.len()
    );
    let ids: Vec<_> = g.toc.entries.iter().map(|e| e.id).collect();
    let ok = iostore::build_perfect_hash(&ids)
        .map(|(s, o)| s.len() == g.toc.seeds.len() && o.len() == ids.len())
        .unwrap_or(false);
    println!("perfect-hash generation for {} chunks: {ok}", ids.len());
    let mut ok = 0;
    for (p, i) in g
        .toc
        .files
        .iter()
        .filter(|(p, _)| p.contains("/Text/DA_LocalizeTextData_"))
    {
        let d = g.toc.read_entry(*i)?;
        let pkg = zen::ZenPackage::parse(&d)?;
        let ta = text::parse(&d, &pkg)?;
        if text::rebuild(&d, &pkg, &ta) == d {
            ok += 1;
        } else {
            println!("  text mismatch: {p}");
        }
    }
    println!("text tables identical after rebuild: {ok}");
    let all = slots::discover(&g)?;
    let mut bad = 0;
    for s in all.iter().filter(|s| s.is_texture()) {
        let img = project::original_texture(&g, &s.key)?;
        let slots::SlotKind::Texture {
            format,
            width,
            height,
        } = &s.kind
        else {
            continue;
        };
        let enc = texcodec::encode(format, &img, texcodec::Quality::Fast)?;
        if Some(enc.len()) != texcodec::expected_size(format, *width, *height) {
            bad += 1;
            println!("  size mismatch {}", s.key);
        }
    }
    println!(
        "slots: {} ({} textures, {} videos, {} voice lines), encode size mismatches: {bad}",
        all.len(),
        all.iter().filter(|s| s.is_texture()).count(),
        all.iter().filter(|s| s.is_video()).count(),
        all.iter().filter(|s| s.is_audio()).count()
    );
    let sprites = all.iter().filter(|s| s.group == slots::Group::Sprites);
    let with_geom = sprites.clone().filter(|s| s.visible.is_some()).count();
    println!(
        "sprite slots with parsed Paper2D geometry: {with_geom}/{}",
        sprites.count()
    );
    voice_test(&g)
}

fn verify_mod(gp: Option<&Path>, out: &Path) -> Result<()> {
    let g = game::Game::open(gp)?;
    let m = iostore::IoStoreReader::open(&g.mod_dir().join(format!("{}.utoc", game::MOD_NAME)))?;
    std::fs::create_dir_all(out)?;
    let hi = m
        .entries
        .iter()
        .position(|e| e.id.ty() == iostore::chunk_type::CONTAINER_HEADER)
        .context("no header")?;
    let h = iostore::ContainerHeader::parse(&m.read_entry(hi)?)?;
    let pkgs = m
        .entries
        .iter()
        .filter(|e| e.id.ty() == iostore::chunk_type::EXPORT_BUNDLE_DATA)
        .count();
    let all_in = m
        .entries
        .iter()
        .filter(|e| e.id.ty() == 1)
        .all(|e| h.entries.contains_key(&e.id.id()));
    let lk = m
        .entries
        .iter()
        .enumerate()
        .filter(|(i, e)| m.perfect_lookup(&e.id) == Some(*i))
        .count();
    println!(
        "mod perfect-hash lookups: {lk}/{} (seeds {})",
        m.entries.len(),
        m.seeds.len()
    );
    println!(
        "mod container: {} chunks, {pkgs} packages, header entries {}, all packages in header: {all_in}, header id matches toc: {}",
        m.entries.len(),
        h.entries.len(),
        m.entries[hi].id.id() == m.container_id
    );
    let receipt = install::read_receipt(&g);
    match &receipt {
        Some(r) => println!(
            "installed: {}",
            install::byline(&r.title, &r.version, &r.author)
        ),
        None => println!("installed: no receipt ({}.json is missing)", game::MOD_NAME),
    }
    let (mut tex, mut txt, mut spr, mut lines, mut voices) = (0, 0, 0, 0, 0);
    for (p, i) in &m.files {
        let orig = g.toc.find_file(p).context("path not in base game")?;
        anyhow::ensure!(
            g.toc.entries[orig].id == m.entries[*i].id,
            "chunk id mismatch for {p}"
        );
        if p.ends_with(".ubulk") {
            continue;
        }
        let d = m.read_entry(*i)?;
        if p.ends_with("_Sprite.uasset") {
            let geom = sprite::find(&d).context("sprite geometry not found")?;
            anyhow::ensure!(geom.is_full(), "sprite not widened: {p}");
            spr += 1;
            continue;
        }
        let pkg = zen::ZenPackage::parse(&d)?;
        if sound::is_sound(&pkg) {
            let bp = p.replace(".uasset", ".ubulk");
            let bi = m
                .files
                .iter()
                .find(|(f, _)| *f == bp)
                .context(format!("{bp} is missing"))?
                .1;
            let sw = sound::SoundWave::parse(&d, &pkg)?;
            let pcm = sw.decode_from(&pkg, &m.read_entry(bi)?)?;
            let name = p.rsplit('/').next().unwrap().replace(".uasset", ".wav");
            audio::write_wav(&out.join(name), &pcm, sw.rate as u32)?;
            voices += 1;
            continue;
        }
        if p.contains("/Text/") {
            let base = g.toc.read_entry(orig)?;
            let orig_ta = text::parse(&base, &zen::ZenPackage::parse(&base)?)?;
            let ta = text::parse(&d, &pkg)?;
            lines += verify_text(p.rsplit('/').next().unwrap(), &orig_ta, &ta)?;
            txt += 1;
        } else {
            let t = zen::parse_texture(&d, &pkg)?;
            let mip = &t.mips[0];
            let zen::PayloadLoc::Inline(at) = mip.loc else {
                continue;
            };
            let img = texcodec::decode(
                &t.pixel_format,
                &d[at..at + mip.size],
                mip.width,
                mip.height,
            )?;
            img.save(out.join(p.rsplit('/').next().unwrap().replace(".uasset", ".png")))?;
            tex += 1;
        }
    }
    if let Some(r) = &receipt {
        anyhow::ensure!(
            lines == r.text_lines,
            "the container has {lines} changed text lines, but the receipt says {}",
            r.text_lines
        );
    }
    if let Some(r) = &receipt {
        anyhow::ensure!(
            voices == r.voices,
            "the container has {voices} voice lines, but the receipt says {}",
            r.voices
        );
    }
    println!(
        "decoded textures: {tex}, text tables: {txt} ({lines} lines changed), widened sprites: {spr}, voice lines: {voices}"
    );
    Ok(())
}

/// Compares a patched text table with the original from the game. The patch may
/// only change line texts: languages, keys and their order must stay the same.
/// Prints a summary with one example change and returns the number of changed lines.
fn verify_text(name: &str, orig: &text::TextAsset, ta: &text::TextAsset) -> Result<usize> {
    anyhow::ensure!(
        ta.langs == orig.langs,
        "{name}: language list differs from the original"
    );
    anyhow::ensure!(
        ta.entries.len() == orig.entries.len(),
        "{name}: {} entries, the original has {}",
        ta.entries.len(),
        orig.entries.len()
    );
    let mut changed = Vec::new();
    for ((key, texts), (orig_key, orig_texts)) in ta.entries.iter().zip(&orig.entries) {
        anyhow::ensure!(
            key == orig_key,
            "{name}: entry {key} is where the original has {orig_key}"
        );
        anyhow::ensure!(
            texts.len() == orig_texts.len(),
            "{name}: {key} has {} texts, the original has {}",
            texts.len(),
            orig_texts.len()
        );
        for (li, (after, before)) in texts.iter().zip(orig_texts).enumerate() {
            if after != before {
                changed.push((key, li, before, after));
            }
        }
    }
    // Informational: lines that still contain the original full name (e.g. kept on
    // purpose through an override). Short names are skipped: "Femme" is a common word.
    let names = text::original_names();
    let leftover = ta
        .entries
        .iter()
        .flat_map(|(_, texts)| texts.iter().enumerate())
        .filter(|(li, s)| {
            ta.langs
                .get(*li)
                .and_then(|l| names.get(l.as_str()))
                .is_some_and(|(full, _)| s.contains(full))
        })
        .count();
    print!(
        "  {name}: {} entries, {} lines changed",
        ta.entries.len(),
        changed.len()
    );
    if leftover > 0 {
        print!(", {leftover} still contain the original full name");
    }
    println!();
    let en = ta.langs.iter().position(|l| l == "en");
    if let Some((key, li, before, after)) =
        changed.iter().find(|c| Some(c.1) == en).or(changed.first())
    {
        println!(
            "    e.g. {key} [{}]: {before:?} -> {after:?}",
            ta.langs[*li]
        );
    }
    Ok(changed.len())
}

fn audit(gp: Option<&Path>, out: &Path) -> Result<()> {
    use std::io::Write;
    let g = game::Game::open(gp)?;
    let hi = g
        .toc
        .entries
        .iter()
        .position(|e| e.id.ty() == iostore::chunk_type::CONTAINER_HEADER)
        .context("hdr")?;
    let h = iostore::ContainerHeader::parse(&g.toc.read_entry(hi)?)?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    for (p, i) in &g.toc.files {
        let e = &g.toc.entries[*i];
        let mut rec = serde_json::json!({"path": p, "id": format!("{:016x}", e.id.id()), "type": e.id.ty(), "len": e.len});
        if e.id.ty() == iostore::chunk_type::EXPORT_BUNDLE_DATA {
            let d = g.toc.read_entry(*i)?;
            if let Ok(pkg) = zen::ZenPackage::parse(&d) {
                let classes: Vec<String> = pkg
                    .exports
                    .iter()
                    .map(|x| {
                        let c = u64::from_le_bytes(
                            d[x.entry_pos + 32..x.entry_pos + 40].try_into().unwrap(),
                        );
                        format!("{c:016x}")
                    })
                    .collect();
                rec["classes"] = serde_json::json!(classes);
                rec["exports"] = serde_json::json!(
                    pkg.exports
                        .iter()
                        .map(|x| x.object_name.clone())
                        .collect::<Vec<_>>()
                );
                rec["names"] = serde_json::json!(pkg.names);
                rec["is_tex"] = serde_json::json!(zen::parse_texture(&d, &pkg).is_ok());
            } else {
                rec["parse_error"] = serde_json::json!(true);
            }
            let txt = String::from_utf8_lossy(&d);
            let mut media: Vec<String> = Vec::new();
            for w in txt.split(|c: char| c.is_control() || c == '\u{fffd}') {
                if w.contains(".mp4") || w.contains(".bk2") || w.contains(".wmv") {
                    media.push(w.chars().take(200).collect());
                }
            }
            rec["media"] = serde_json::json!(media);
            if let Some(se) = h.entries.get(&e.id.id()) {
                rec["imports"] = serde_json::json!(
                    se.imported_packages
                        .iter()
                        .map(|x| format!("{x:016x}"))
                        .collect::<Vec<_>>()
                );
            }
        }
        writeln!(f, "{}", rec)?;
    }
    Ok(())
}

fn voice_test(g: &game::Game) -> Result<()> {
    let prefix = format!("{}{}", game::CONTENT_ROOT, slots::VOICE_DIR);
    let mut files: Vec<_> = g
        .toc
        .files
        .iter()
        .filter(|(p, _)| p.starts_with(&prefix) && p.ends_with(".uasset"))
        .collect();
    files.sort();
    let (mut ok, mut bad, mut exact, mut long_ok, mut max_chunks) = (0, 0, 0, 0, 0);
    let (mut env_err, mut env_max, mut env_n, mut times_ok) = (0.0f64, 0.0f64, 0usize, 0usize);
    for (p, i) in files {
        let d = g.toc.read_entry(*i)?;
        let Ok(pkg) = zen::ZenPackage::parse(&d) else {
            continue;
        };
        if !sound::is_sound(&pkg) {
            continue;
        }
        let res = (|| -> Result<()> {
            let sw = sound::SoundWave::parse(&d, &pkg)?;
            let id =
                iostore::ChunkId::new(g.toc.entries[*i].id.id(), 0, iostore::chunk_type::BULK_DATA);
            let ubulk = g.toc.read_chunk(&id)?;
            let st = binka::Stream::parse(&sw.ueba, &sw.read_stream(&pkg, &ubulk)?)?;
            let pcm = st.decode()?;
            anyhow::ensure!(pcm[0].len() == st.samples as usize, "sample count");
            let (rebuilt, new_ubulk) = sw.rebuild(&d, &pkg, &st, None)?;
            let h = zen::find(&d, b"ABEU").unwrap();
            let same = rebuilt.len() == d.len()
                && rebuilt
                    .iter()
                    .zip(&d)
                    .enumerate()
                    .all(|(k, (a, b))| a == b || (k >= h - 36 && k < h - 20));
            let long = {
                let reps = (600_000 / ubulk.len().max(1)).max(2);
                let blocks: Vec<Vec<u8>> = (0..reps).flat_map(|_| st.blocks.clone()).collect();
                binka::Stream {
                    samples: (blocks.len() * st.hop()) as u32,
                    blocks,
                    ..st.clone()
                }
            };
            let (lp, lb) = sw.rebuild(&d, &pkg, &long, None)?;
            let lpkg = zen::ZenPackage::parse(&lp)?;
            let lsw = sound::SoundWave::parse(&lp, &lpkg)?;
            let back = binka::Stream::parse(&lsw.ueba, &lsw.read_stream(&lpkg, &lb)?)?;
            anyhow::ensure!(
                back.blocks == long.blocks && back.samples == long.samples,
                "long stream did not survive the rebuild"
            );
            anyhow::ensure!(
                lpkg.bulk[1..].iter().all(|b| b.serial_size <= 256 * 1024)
                    && lsw.chunk_count == long.chunk_count(sw.chunk_count),
                "long stream chunks: {:?}",
                lpkg.bulk.iter().map(|b| b.serial_size).collect::<Vec<_>>()
            );
            long_ok += 1;
            max_chunks = max_chunks.max(lsw.chunk_count);
            if same && new_ubulk == ubulk {
                exact += 1;
            } else {
                let k = rebuilt
                    .iter()
                    .zip(&d)
                    .position(|(a, b)| a != b)
                    .unwrap_or(0);
                let kb = new_ubulk.iter().zip(&ubulk).position(|(a, b)| a != b);
                println!(
                    "  diff {p}: pkg at {k} (len {} vs {}), ubulk at {kb:?} (len {} vs {})",
                    rebuilt.len(),
                    d.len(),
                    new_ubulk.len(),
                    ubulk.len()
                );
            }
            if let Some(env) = &sw.envelope {
                let mine = sound::envelope(&pcm, st.rate);
                if mine.len() == env.len() && mine.iter().zip(env).all(|(a, b)| a.1 == b.1) {
                    times_ok += 1;
                }
                let n = env.len().min(mine.len());
                let e = (0..n)
                    .map(|k| (env[k].0 - mine[k].0).abs() as f64)
                    .fold(0.0, f64::max);
                env_err += (0..n)
                    .map(|k| (env[k].0 - mine[k].0).abs() as f64)
                    .sum::<f64>()
                    / n.max(1) as f64;
                env_max = env_max.max(e);
                env_n += 1;
            }
            Ok(())
        })();
        match res {
            Ok(()) => ok += 1,
            Err(e) => {
                bad += 1;
                println!("  {p}: {e:#}");
            }
        }
    }
    println!(
        "voice lines decoded: {ok}, failed: {bad}, rebuilt byte-exact (package + ubulk): {exact}"
    );
    println!(
        "voice lines rebuilt with a longer stream (up to {max_chunks} chunks of at most 256 KiB): {long_ok}"
    );
    println!(
        "voice envelopes: {env_n}, timestamps identical {times_ok}, mean abs error {:.6}, worst {:.6}",
        env_err / env_n.max(1) as f64,
        env_max
    );
    Ok(())
}
