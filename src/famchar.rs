use crate::text::TextRules;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const MAGIC: &[u8; 8] = b"FAMCHAR\x1a";
pub const FORMAT_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AssetRef {
    Blob { blob: usize },
    Special(Special),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Special {
    Blank,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Default, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// keep aspect ratio, center, pad with transparency (default)
    #[default]
    Contain,
    /// keep aspect ratio, center, crop overflow
    Cover,
    /// stretch to the slot size
    Stretch,
    /// refuse images of a different size
    Exact,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub game_build: String,
    #[serde(default)]
    pub tool_version: String,
    #[serde(default)]
    pub text: TextRules,
    #[serde(default)]
    pub textures: BTreeMap<String, AssetRef>,
    #[serde(default)]
    pub videos: BTreeMap<String, AssetRef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub voices: BTreeMap<String, AssetRef>,
    #[serde(default)]
    pub preview: Option<usize>,
}

pub struct BlobInfo {
    pub offset: u64,
    pub size: u64,
    pub hash: [u8; 32],
}

pub struct FamCharWriter {
    tmp_path: std::path::PathBuf,
    tmp: std::io::BufWriter<File>,
    table: Vec<BlobInfo>,
    by_hash: BTreeMap<[u8; 32], usize>,
    data_len: u64,
}

impl FamCharWriter {
    pub fn new(out: &Path) -> Result<Self> {
        let tmp_path = out.with_extension("famchar.tmp");
        let tmp = std::io::BufWriter::new(File::create(&tmp_path)?);
        Ok(Self {
            tmp_path,
            tmp,
            table: Vec::new(),
            by_hash: BTreeMap::new(),
            data_len: 0,
        })
    }
    pub fn add(&mut self, data: &[u8]) -> Result<usize> {
        let h: [u8; 32] = *blake3::hash(data).as_bytes();
        if let Some(&i) = self.by_hash.get(&h) {
            return Ok(i);
        }
        self.tmp.write_all(data)?;
        self.table.push(BlobInfo {
            offset: self.data_len,
            size: data.len() as u64,
            hash: h,
        });
        self.data_len += data.len() as u64;
        self.by_hash.insert(h, self.table.len() - 1);
        Ok(self.table.len() - 1)
    }
    pub fn add_file(&mut self, path: &Path) -> Result<usize> {
        let d = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        self.add(&d)
    }
    pub fn blob_count(&self) -> usize {
        self.table.len()
    }
    pub fn finish(mut self, path: &Path, manifest: &Manifest) -> Result<u64> {
        self.tmp.flush()?;
        drop(self.tmp);
        let json = serde_json::to_vec_pretty(manifest)?;
        let mut f = std::io::BufWriter::new(File::create(path)?);
        f.write_all(MAGIC)?;
        f.write_all(&manifest.format.to_le_bytes())?;
        f.write_all(&0u32.to_le_bytes())?;
        f.write_all(&(json.len() as u64).to_le_bytes())?;
        f.write_all(&json)?;
        f.write_all(&(self.table.len() as u64).to_le_bytes())?;
        let base = 24 + json.len() as u64 + 8 + 48 * self.table.len() as u64;
        for b in &self.table {
            f.write_all(&(base + b.offset).to_le_bytes())?;
            f.write_all(&b.size.to_le_bytes())?;
            f.write_all(&b.hash)?;
        }
        std::io::copy(&mut File::open(&self.tmp_path)?, &mut f)?;
        f.flush()?;
        let _ = std::fs::remove_file(&self.tmp_path);
        Ok(base + self.data_len)
    }
}

pub struct FamChar {
    file: File,
    pub manifest: Manifest,
    pub blobs: Vec<BlobInfo>,
}

impl FamChar {
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let mut hdr = [0u8; 24];
        file.read_exact(&mut hdr).context("file is too short")?;
        if &hdr[..8] != MAGIC {
            bail!("not a .famchar character file");
        }
        let ver = u32::from_le_bytes(hdr[8..12].try_into()?);
        if ver > FORMAT_VERSION {
            bail!("file was made by a newer famswap (format {ver}), please update");
        }
        let mlen = u64::from_le_bytes(hdr[16..24].try_into()?) as usize;
        if mlen > 64 << 20 {
            bail!("corrupted manifest");
        }
        let mut json = vec![0u8; mlen];
        file.read_exact(&mut json)?;
        let manifest: Manifest = serde_json::from_slice(&json).context("parse manifest")?;
        let mut n = [0u8; 8];
        file.read_exact(&mut n)?;
        let n = u64::from_le_bytes(n) as usize;
        if n > 1_000_000 {
            bail!("corrupted blob table");
        }
        let mut blobs = Vec::with_capacity(n);
        let total = file.metadata()?.len();
        for _ in 0..n {
            let mut e = [0u8; 48];
            file.read_exact(&mut e)?;
            let b = BlobInfo {
                offset: u64::from_le_bytes(e[..8].try_into()?),
                size: u64::from_le_bytes(e[8..16].try_into()?),
                hash: e[16..48].try_into()?,
            };
            if b.offset + b.size > total {
                bail!("character file is truncated or corrupted");
            }
            blobs.push(b);
        }
        Ok(Self {
            file,
            manifest,
            blobs,
        })
    }

    pub fn read_blob(&mut self, idx: usize) -> Result<Vec<u8>> {
        let b = self
            .blobs
            .get(idx)
            .context("reference to a missing blob in the package")?;
        let mut out = vec![0u8; b.size as usize];
        self.file.seek(SeekFrom::Start(b.offset))?;
        self.file.read_exact(&mut out)?;
        if blake3::hash(&out).as_bytes() != &b.hash {
            bail!("checksum mismatch, the character file is corrupted");
        }
        Ok(out)
    }

    pub fn total_size(&self) -> u64 {
        self.blobs.iter().map(|b| b.size).sum()
    }
}
