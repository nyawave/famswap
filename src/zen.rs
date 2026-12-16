use crate::util::*;
use anyhow::{Context, Result, bail};

#[derive(Debug, Clone)]
pub struct BulkEntry {
    pub pos: usize,
    pub serial_offset: i64,
    pub serial_size: i64,
    pub flags: u32,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ExportEntry {
    pub entry_pos: usize,
    pub cooked_serial_offset: u64,
    pub cooked_serial_size: u64,
    pub object_name: String,
}

#[derive(Debug)]
pub struct ZenPackage {
    pub header_size: usize,
    pub names: Vec<String>,
    pub bulk: Vec<BulkEntry>,
    pub exports: Vec<ExportEntry>,
}

impl ZenPackage {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let mut r = Rd::new(d);
        let has_versioning = r.u32()?;
        if has_versioning != 0 {
            bail!("versioned zen packages are not supported");
        }
        let header_size = r.u32()? as usize;
        r.u64()?;
        r.u32()?;
        r.u32()?;
        let _imported_public_export_hashes = r.i32()?;
        let import_map = r.i32()? as usize;
        let export_map = r.i32()? as usize;
        let export_bundle_entries = r.i32()? as usize;
        let _dep_headers = r.i32()?;
        let _dep_entries = r.i32()?;
        let _imported_names = r.i32()?;
        let cell_import = r.i32()? as usize;
        let cell_export = r.i32()? as usize;
        if !(import_map <= export_map
            && export_map <= export_bundle_entries
            && header_size <= d.len())
            || cell_import < export_map
            || cell_export < cell_import
        {
            bail!("unexpected zen header layout (engine version mismatch?)");
        }
        let count = r.u32()? as usize;
        let mut names = Vec::with_capacity(count);
        if count > 0 {
            let _bufsz = r.u32()?;
            let _hash_ver = r.u64()?;
            r.bytes(8 * count)?;
            let mut lens = Vec::with_capacity(count);
            for _ in 0..count {
                let b = r.bytes(2)?;
                lens.push(i16::from_be_bytes([b[0], b[1]]));
            }
            for l in lens {
                if l < 0 {
                    let n = (l as i32).unsigned_abs() as usize;
                    let b = r.bytes(n * 2)?;
                    let w: Vec<u16> = b
                        .chunks(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    names.push(String::from_utf16_lossy(&w));
                } else {
                    names.push(String::from_utf8_lossy(r.bytes(l as usize)?).into_owned());
                }
            }
        }
        let pad = r.u64()? as usize;
        r.bytes(pad)?;
        let bulk_size = r.u64()? as usize;
        let mut bulk = Vec::new();
        let bulk_start = r.pos;
        let mut br = Rd::new(r.bytes(bulk_size)?);
        while br.pos + 32 <= br.buf.len() {
            let pos = bulk_start + br.pos;
            let serial_offset = br.i64()?;
            let _dup = br.i64()?;
            let serial_size = br.i64()?;
            let flags = br.u32()?;
            br.u32()?;
            bulk.push(BulkEntry {
                pos,
                serial_offset,
                serial_size,
                flags,
            });
        }
        if r.pos > import_map {
            bail!("bulk data map overlaps import map");
        }
        let n_exports = (cell_import - export_map) / 72;
        let mut exports = Vec::with_capacity(n_exports);
        for i in 0..n_exports {
            let pos = export_map + i * 72;
            let mut e = Rd::at(d, pos);
            let off = e.u64()?;
            let size = e.u64()?;
            let name_idx = e.u32()? as usize;
            exports.push(ExportEntry {
                entry_pos: pos,
                cooked_serial_offset: off,
                cooked_serial_size: size,
                object_name: names.get(name_idx).cloned().unwrap_or_default(),
            });
        }
        Ok(Self {
            header_size,
            names,
            bulk,
            exports,
        })
    }

    pub fn export_range(&self, idx: usize) -> (usize, usize) {
        let mut start = self.header_size;
        for e in &self.exports[..idx] {
            start += e.cooked_serial_size as usize;
        }
        (start, start + self.exports[idx].cooked_serial_size as usize)
    }
}

pub const BULKDATA_PAYLOAD_IN_SEPARATE_FILE: u32 = 0x100;
pub const BULKDATA_OPTIONAL_PAYLOAD: u32 = 0x800;
pub const BULKDATA_MEMORY_MAPPED_PAYLOAD: u32 = 0x1000;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq)]
pub enum PayloadLoc {
    Inline(usize),
    BulkChunk(usize),
}

#[derive(Debug, Clone)]
pub struct MipInfo {
    pub width: u32,
    pub height: u32,
    pub size: usize,
    pub loc: PayloadLoc,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TextureInfo {
    pub pixel_format: String,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<MipInfo>,
}

pub fn parse_texture(d: &[u8], pkg: &ZenPackage) -> Result<TextureInfo> {
    let (es, ee) = pkg.export_range(0);
    let ex = &d[es..ee.min(d.len())];
    let mut pos = None;
    for name in pkg.names.iter().filter(|n| n.starts_with("PF_")) {
        let mut pat = Vec::new();
        write_fstring(&mut pat, name);
        if let Some(p) = find(ex, &pat)
            && p >= 12
        {
            pos = Some((p, name.clone()));
            break;
        }
    }
    let (p, pf) = pos.context("pixel format string not found in texture export")?;
    let mut r = Rd::at(ex, p - 12);
    let width = r.i32()? as u32;
    let height = r.i32()? as u32;
    let packed = r.u32()?;
    let _pf = r.fstring()?;
    if packed & (1 << 30) != 0 {
        r.bytes(8)?;
    }
    if packed & (1 << 29) != 0 {
        bail!("textures with CPU copies are not supported");
    }
    let _first_mip = r.i32()?;
    let num_mips = r.i32()?;
    if !(1..=16).contains(&num_mips) {
        bail!("implausible mip count {num_mips}");
    }
    let mut mips = Vec::new();
    for _ in 0..num_mips {
        let bi = r.i32()? as usize;
        let b = pkg.bulk.get(bi).context("bulk index out of range")?;
        let loc = if b.flags
            & (BULKDATA_PAYLOAD_IN_SEPARATE_FILE
                | BULKDATA_OPTIONAL_PAYLOAD
                | BULKDATA_MEMORY_MAPPED_PAYLOAD)
            != 0
        {
            if b.flags & (BULKDATA_OPTIONAL_PAYLOAD | BULKDATA_MEMORY_MAPPED_PAYLOAD) != 0 {
                bail!("optional / memory-mapped mip payloads are not supported");
            }
            PayloadLoc::BulkChunk(b.serial_offset as usize)
        } else {
            let at = es + r.pos;
            if b.serial_offset as usize != r.pos {
                bail!(
                    "inline payload offset mismatch ({} vs {})",
                    b.serial_offset,
                    r.pos
                );
            }
            r.bytes(b.serial_size as usize)?;
            PayloadLoc::Inline(at)
        };
        let mw = r.i32()? as u32;
        let mh = r.i32()? as u32;
        let _md = r.i32()?;
        mips.push(MipInfo {
            width: mw,
            height: mh,
            size: b.serial_size as usize,
            loc,
        });
    }
    Ok(TextureInfo {
        pixel_format: pf,
        width,
        height,
        mips,
    })
}

pub fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len()).position(|w| w == n)
}
