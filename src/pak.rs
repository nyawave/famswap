use crate::util::*;
use anyhow::{Context, Result, bail};
use sha1::{Digest, Sha1};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const PAK_MAGIC: u32 = 0x5A6F12E1;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct PakEntry {
    pub path: String,
    pub offset: u64,
    pub size: u64,
    pub usize: u64,
    pub comp: u32,
    pub blocks: Vec<(u64, u64)>,
    pub block_size: u32,
}

#[allow(dead_code)]
pub struct PakReader {
    pub path: PathBuf,
    pub version: u32,
    pub mount: String,
    pub entries: Vec<PakEntry>,
    methods: Vec<String>,
}

impl PakReader {
    pub fn open(path: &Path) -> Result<Self> {
        let mut f = File::open(path).with_context(|| format!("open {}", path.display()))?;
        let len = f.metadata()?.len();
        let tail_len = len.min(512);
        f.seek(SeekFrom::Start(len - tail_len))?;
        let mut tail = vec![0u8; tail_len as usize];
        f.read_exact(&mut tail)?;
        let mpos = (0..tail.len() - 4)
            .rev()
            .find(|&i| u32::from_le_bytes(tail[i..i + 4].try_into().unwrap()) == PAK_MAGIC)
            .context("pak magic not found")?;
        let mut r = Rd::at(&tail, mpos - 1);
        let encrypted_index = r.u8()? != 0;
        r.u32()?;
        let version = r.u32()?;
        let index_off = r.u64()?;
        let index_size = r.u64()?;
        r.bytes(20)?;
        let mut methods = vec!["None".to_string()];
        while r.pos + 32 <= tail.len() {
            let b = r.bytes(32)?;
            let s = String::from_utf8_lossy(b)
                .trim_end_matches('\0')
                .to_string();
            if !s.is_empty() {
                methods.push(s);
            }
        }
        if encrypted_index {
            bail!("encrypted pak index is not supported");
        }
        if version < 10 {
            bail!("pak version {version} not supported");
        }
        f.seek(SeekFrom::Start(index_off))?;
        let mut idx = vec![0u8; index_size as usize];
        f.read_exact(&mut idx)?;
        let mut r = Rd::new(&idx);
        let mount = r.fstring()?;
        let _count = r.u32()?;
        r.u64()?;
        if r.u32()? != 0 {
            r.bytes(8 + 8 + 20)?;
        }
        if r.u32()? == 0 {
            bail!("pak has no full directory index");
        }
        let fdi_off = r.u64()?;
        let fdi_size = r.u64()?;
        r.bytes(20)?;
        let enc_size = r.u32()? as usize;
        let enc = r.bytes(enc_size)?.to_vec();
        f.seek(SeekFrom::Start(fdi_off))?;
        let mut fdi = vec![0u8; fdi_size as usize];
        f.read_exact(&mut fdi)?;
        let mut r = Rd::new(&fdi);
        let mut entries = Vec::new();
        let ndirs = r.u32()?;
        for _ in 0..ndirs {
            let dir = r.fstring()?;
            let nfiles = r.u32()?;
            for _ in 0..nfiles {
                let name = r.fstring()?;
                let off = r.i32()?;
                if off < 0 {
                    continue;
                }
                let mut e = decode_entry(&enc[off as usize..])?;
                let d = dir.trim_start_matches('/');
                e.path = format!("{d}{name}");
                entries.push(e);
            }
        }
        let mount = mount.trim_start_matches("../../../").to_string();
        Ok(Self {
            path: path.to_path_buf(),
            version,
            mount,
            entries,
            methods,
        })
    }

    pub fn find(&self, path: &str) -> Option<&PakEntry> {
        self.entries
            .iter()
            .find(|e| e.path.eq_ignore_ascii_case(path))
    }

    pub fn read(&self, e: &PakEntry) -> Result<Vec<u8>> {
        let mut f = File::open(&self.path)?;
        let hdr = 8
            + 8
            + 8
            + 4
            + 20
            + if e.comp != 0 {
                4 + 16 * e.blocks.len() as u64
            } else {
                0
            }
            + 1
            + 4;
        if e.comp == 0 {
            f.seek(SeekFrom::Start(e.offset + hdr))?;
            let mut out = vec![0u8; e.usize as usize];
            f.read_exact(&mut out)?;
            return Ok(out);
        }
        let method = self
            .methods
            .get(e.comp as usize)
            .cloned()
            .unwrap_or_default();
        let mut out = Vec::with_capacity(e.usize as usize);
        for (i, &(bs, be)) in e.blocks.iter().enumerate() {
            f.seek(SeekFrom::Start(e.offset + bs))?;
            let mut c = vec![0u8; (be - bs) as usize];
            f.read_exact(&mut c)?;
            let want = (e.usize as usize - i * e.block_size as usize).min(e.block_size as usize);
            let mut o = vec![0u8; want];
            match method.to_ascii_lowercase().as_str() {
                "oodle" => {
                    oozextract::Extractor::new()
                        .read_from_slice(&c, &mut o)
                        .map_err(|e| anyhow::anyhow!("oodle: {e:?}"))?;
                }
                "zstd" => o = zstd::bulk::decompress(&c, want)?,
                m => bail!("unsupported pak compression {m}"),
            }
            out.extend_from_slice(&o);
        }
        Ok(out)
    }
}

fn decode_entry(b: &[u8]) -> Result<PakEntry> {
    let mut r = Rd::new(b);
    let flags = r.u32()?;
    let off32 = flags & (1 << 31) != 0;
    let usz32 = flags & (1 << 30) != 0;
    let sz32 = flags & (1 << 29) != 0;
    let comp = (flags >> 23) & 0x3f;
    let nblocks = (flags >> 6) & 0xffff;
    let mut block_size = (flags & 0x3f) << 11;
    let offset = if off32 { r.u32()? as u64 } else { r.u64()? };
    let usize = if usz32 { r.u32()? as u64 } else { r.u64()? };
    let size = if comp != 0 {
        if sz32 { r.u32()? as u64 } else { r.u64()? }
    } else {
        usize
    };
    if flags & 0x3f == 0x3f {
        block_size = r.u32()?;
    }
    let mut blocks = Vec::new();
    if comp != 0 {
        let hdr = 8 + 8 + 8 + 4 + 20 + 4 + 16 * nblocks as u64 + 1 + 4;
        if nblocks == 1 && flags & (1 << 22) == 0 {
            blocks.push((hdr, hdr + size));
        } else {
            let mut cur = hdr;
            for _ in 0..nblocks {
                let s = r.u32()? as u64;
                blocks.push((cur, cur + s));
                cur += s;
            }
        }
        if block_size == 0 {
            block_size = usize as u32;
        }
    }
    Ok(PakEntry {
        path: String::new(),
        offset,
        size,
        usize,
        comp,
        blocks,
        block_size,
    })
}

pub enum PakSource {
    Bytes(Vec<u8>),
    File(PathBuf),
}

pub fn write_pak(out: &Path, files: &[(String, PakSource)]) -> Result<()> {
    let mut f = std::io::BufWriter::new(File::create(out)?);
    let mut pos = 0u64;
    let mut enc = Vec::new();
    let mut dirs: BTreeMap<String, BTreeMap<String, i32>> = BTreeMap::new();
    dirs.insert("/".into(), BTreeMap::new());
    for (path, src) in files {
        let data_len;
        let mut hasher = Sha1::new();
        match src {
            PakSource::Bytes(b) => {
                data_len = b.len() as u64;
                hasher.update(b);
            }
            PakSource::File(p) => {
                let mut rf = File::open(p)?;
                let mut buf = vec![0u8; 1 << 20];
                let mut n_total = 0u64;
                loop {
                    let n = rf.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    n_total += n as u64;
                }
                data_len = n_total;
            }
        }
        let hash: [u8; 20] = hasher.finalize().into();
        let entry_off = pos;
        let mut h = Vec::new();
        put_u64(&mut h, 0);
        put_u64(&mut h, data_len);
        put_u64(&mut h, data_len);
        put_u32(&mut h, 0);
        h.extend_from_slice(&hash);
        h.push(0);
        put_u32(&mut h, 0);
        f.write_all(&h)?;
        pos += h.len() as u64;
        match src {
            PakSource::Bytes(b) => f.write_all(b)?,
            PakSource::File(p) => {
                std::io::copy(&mut File::open(p)?, &mut f)?;
            }
        }
        pos += data_len;
        let eoff = enc.len() as i32;
        let mut flags = 0u32;
        let off32 = entry_off <= u32::MAX as u64;
        let sz32 = data_len <= u32::MAX as u64;
        if off32 {
            flags |= 1 << 31;
        }
        if sz32 {
            flags |= 1 << 30 | 1 << 29;
        }
        put_u32(&mut enc, flags);
        if off32 {
            put_u32(&mut enc, entry_off as u32)
        } else {
            put_u64(&mut enc, entry_off)
        }
        if sz32 {
            put_u32(&mut enc, data_len as u32)
        } else {
            put_u64(&mut enc, data_len)
        }
        let (dir, name) = match path.rfind('/') {
            Some(i) => ((&path[..=i]).to_string(), path[i + 1..].to_string()),
            None => ("/".to_string(), path.clone()),
        };
        let mut acc = String::new();
        for part in dir.trim_end_matches('/').split('/') {
            if part.is_empty() {
                continue;
            }
            acc.push_str(part);
            acc.push('/');
            dirs.entry(acc.clone()).or_default();
        }
        dirs.entry(dir).or_default().insert(name, eoff);
    }
    let mut fdi = Vec::new();
    put_u32(&mut fdi, dirs.len() as u32);
    for (d, fl) in &dirs {
        write_fstring(&mut fdi, d);
        put_u32(&mut fdi, fl.len() as u32);
        for (n, o) in fl {
            write_fstring(&mut fdi, n);
            put_i32(&mut fdi, *o);
        }
    }
    let mut idx = Vec::new();
    write_fstring(&mut idx, "../../../");
    put_u32(&mut idx, files.len() as u32);
    put_u64(&mut idx, 0);
    put_u32(&mut idx, 0);
    put_u32(&mut idx, 1);
    let index_off = pos;
    let fixed = idx.len() + 8 + 8 + 20 + 4 + enc.len() + 4;
    let fdi_off = index_off + fixed as u64;
    put_u64(&mut idx, fdi_off);
    put_u64(&mut idx, fdi.len() as u64);
    idx.extend_from_slice(&Sha1::digest(&fdi));
    put_u32(&mut idx, enc.len() as u32);
    idx.extend_from_slice(&enc);
    put_u32(&mut idx, 0);
    debug_assert_eq!(idx.len(), fixed);
    let idx_hash: [u8; 20] = Sha1::digest(&idx).into();
    f.write_all(&idx)?;
    f.write_all(&fdi)?;
    let mut ft = Vec::new();
    ft.extend_from_slice(&[0u8; 16]);
    ft.push(0);
    put_u32(&mut ft, PAK_MAGIC);
    put_u32(&mut ft, 11);
    put_u64(&mut ft, index_off);
    put_u64(&mut ft, idx.len() as u64);
    ft.extend_from_slice(&idx_hash);
    ft.extend_from_slice(&[0u8; 32 * 5]);
    f.write_all(&ft)?;
    f.flush()?;
    Ok(())
}
