use std::collections::HashSet;
use std::path::{Path, PathBuf};

pub const DIR: &str = ".famswap-cache";

pub struct Cache {
    root: PathBuf,
    used: std::sync::Mutex<HashSet<PathBuf>>,
}

pub fn file_stamp(p: &Path) -> String {
    let m = std::fs::metadata(p).ok();
    let len = m.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = m
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}|{len}|{mtime}", p.display())
}

impl Cache {
    pub fn open(project: &Path) -> std::io::Result<Self> {
        let root = project.join(DIR);
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            root,
            used: Default::default(),
        })
    }

    pub fn path(&self, parts: &[&str], ext: &str) -> PathBuf {
        let mut h = blake3::Hasher::new();
        for p in parts {
            h.update(p.as_bytes());
            h.update(b"\0");
        }
        let name = format!("{}.{ext}", &h.finalize().to_hex()[..20]);
        let p = self.root.join(name);
        self.used.lock().unwrap().insert(p.clone());
        p
    }

    pub fn url(&self, p: &Path) -> String {
        format!("{DIR}/{}", p.file_name().unwrap().to_string_lossy())
    }

    pub fn prune(&self) {
        let used = self.used.lock().unwrap();
        if let Ok(rd) = std::fs::read_dir(&self.root) {
            for e in rd.flatten() {
                if !used.contains(&e.path()) {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
}
