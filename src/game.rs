use crate::iostore::IoStoreReader;
use crate::pak::PakReader;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

pub const PROJECT: &str = "PUKEY_GODDESS_SHOT_TRICK";
pub const CONTENT_ROOT: &str = "PUKEY_GODDESS_SHOT_TRICK/Content/Bacchus/";
pub const MOD_DIR: &str = "~mods";
pub const MOD_NAME: &str = "zzz_FamSwap_P";

pub struct Game {
    pub paks_dir: PathBuf,
    pub toc: IoStoreReader,
    pub pak: PakReader,
}

impl Game {
    pub fn locate(hint: Option<&Path>) -> Result<PathBuf> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(h) = hint {
            candidates.push(h.to_path_buf());
        } else {
            if let Ok(cwd) = std::env::current_dir() {
                candidates.push(cwd);
            }
            if let Ok(exe) = std::env::current_exe()
                && let Some(p) = exe.parent()
            {
                candidates.push(p.to_path_buf());
            }
            for steam in [
                r"C:\Program Files (x86)\Steam\steamapps\common",
                r"D:\SteamLibrary\steamapps\common",
                r"E:\SteamLibrary\steamapps\common",
            ] {
                candidates.push(Path::new(steam).join("PUKEY GODDESS SHOT TRICK"));
            }
        }
        for c in &candidates {
            let mut cur: Option<&Path> = Some(c.as_path());
            for _ in 0..6 {
                let Some(p) = cur else { break };
                for probe in [
                    p.join(PROJECT).join("Content").join("Paks"),
                    p.join("Content").join("Paks"),
                    p.to_path_buf(),
                ] {
                    if probe.join(format!("{PROJECT}-Windows.utoc")).is_file() {
                        return Ok(probe);
                    }
                }
                cur = p.parent();
            }
        }
        bail!(
            "game folder not found. Pass it with --game \"path\\to\\PUKEY GODDESS SHOT TRICK\" \
             (the folder with PUKEY_GODDESS_SHOT_TRICK.exe)"
        )
    }

    pub fn open(hint: Option<&Path>) -> Result<Self> {
        let paks_dir = Self::locate(hint)?;
        let toc = IoStoreReader::open(&paks_dir.join(format!("{PROJECT}-Windows.utoc")))
            .context("read game utoc")?;
        let pak = PakReader::open(&paks_dir.join(format!("{PROJECT}-Windows.pak")))
            .context("read game pak")?;
        Ok(Self { paks_dir, toc, pak })
    }

    pub fn mod_dir(&self) -> PathBuf {
        self.paks_dir.join(MOD_DIR)
    }

    pub fn build_fingerprint(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(&self.toc.container_id.to_le_bytes());
        h.update(&(self.toc.entries.len() as u64).to_le_bytes());
        for e in self.toc.entries.iter().step_by(97) {
            h.update(&e.id.0);
            h.update(&e.len.to_le_bytes());
        }
        h.finalize().to_hex()[..16].to_string()
    }
}
