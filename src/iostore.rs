use crate::util::*;
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const TOC_MAGIC: &[u8; 16] = b"-==--==--==--==-";

pub mod chunk_type {
    pub const EXPORT_BUNDLE_DATA: u8 = 1;
    pub const BULK_DATA: u8 = 2;
    pub const CONTAINER_HEADER: u8 = 6;
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChunkId(pub [u8; 12]);

impl ChunkId {
    pub fn new(id: u64, index: u16, ty: u8) -> Self {
        let mut b = [0u8; 12];
        b[..8].copy_from_slice(&id.to_le_bytes());
        b[8..10].copy_from_slice(&index.to_be_bytes());
        b[11] = ty;
        ChunkId(b)
    }
    pub fn id(&self) -> u64 {
        u64::from_le_bytes(self.0[..8].try_into().unwrap())
    }
    pub fn ty(&self) -> u8 {
        self.0[11]
    }
}

#[derive(Clone, Copy, Debug)]
struct Block {
    offset: u64,
    csize: u32,
    usize: u32,
    method: u8,
}

pub struct TocEntryInfo {
    pub id: ChunkId,
    pub offset: u64,
    pub len: u64,
}

#[allow(dead_code)]
pub struct IoStoreReader {
    pub ucas_path: PathBuf,
    pub container_id: u64,
    pub block_size: u64,
    pub entries: Vec<TocEntryInfo>,
    blocks: Vec<Block>,
    methods: Vec<String>,
    pub by_id: HashMap<ChunkId, usize>,
    pub files: Vec<(String, usize)>,
    pub mount_point: String,
    pub seeds: Vec<i32>,
    pub no_perfect_hash: Vec<u32>,
}

impl IoStoreReader {
    pub fn open(utoc: &Path) -> Result<Self> {
        let data = std::fs::read(utoc).with_context(|| format!("read {}", utoc.display()))?;
        let mut r = Rd::new(&data);
        if r.bytes(16)? != TOC_MAGIC {
            bail!("not a utoc file");
        }
        let version = r.u8()?;
        r.bytes(3)?;
        let header_size = r.u32()? as usize;
        let entry_count = r.u32()? as usize;
        let block_count = r.u32()? as usize;
        let _block_entry_size = r.u32()?;
        let method_count = r.u32()? as usize;
        let method_len = r.u32()? as usize;
        let block_size = r.u32()? as u64;
        let dir_index_size = r.u32()? as usize;
        let _partition_count = r.u32()?;
        let container_id = r.u64()?;
        r.bytes(16)?;
        let flags = r.u8()?;
        r.bytes(3)?;
        let seeds = r.u32()? as usize;
        let _partition_size = r.u64()?;
        let no_ph = r.u32()? as usize;
        if version < 5 {
            bail!("unsupported utoc version {version}");
        }
        if flags & 2 != 0 {
            bail!("encrypted containers are not supported");
        }
        let mut r = Rd::at(&data, header_size);
        let mut ids = Vec::with_capacity(entry_count);
        for _ in 0..entry_count {
            ids.push(ChunkId(r.bytes(12)?.try_into()?));
        }
        let mut entries = Vec::with_capacity(entry_count);
        for id in ids {
            let b = r.bytes(10)?;
            let be40 = |s: &[u8]| s.iter().fold(0u64, |a, &x| (a << 8) | x as u64);
            entries.push(TocEntryInfo {
                id,
                offset: be40(&b[..5]),
                len: be40(&b[5..]),
            });
        }
        let mut seed_vals = Vec::with_capacity(seeds);
        for _ in 0..seeds {
            seed_vals.push(r.i32()?);
        }
        let mut no_perfect_hash = Vec::with_capacity(no_ph);
        for _ in 0..no_ph {
            no_perfect_hash.push(r.u32()?);
        }
        let mut blocks = Vec::with_capacity(block_count);
        for _ in 0..block_count {
            let b = r.bytes(12)?;
            let le = |s: &[u8]| s.iter().rev().fold(0u64, |a, &x| (a << 8) | x as u64);
            blocks.push(Block {
                offset: le(&b[..5]),
                csize: le(&b[5..8]) as u32,
                usize: le(&b[8..11]) as u32,
                method: b[11],
            });
        }
        let mut methods = vec!["None".to_string()];
        for _ in 0..method_count {
            let b = r.bytes(method_len)?;
            methods.push(
                String::from_utf8_lossy(b)
                    .trim_end_matches('\0')
                    .to_string(),
            );
        }
        if flags & 4 != 0 {
            let hs = r.i32()? as usize;
            r.bytes(hs * 2)?;
            r.bytes(20 * block_count)?;
        }
        let mut files = Vec::new();
        let mut mount_point = String::new();
        if dir_index_size > 0 {
            let di = r.bytes(dir_index_size)?;
            let (m, f) = parse_dir_index(di)?;
            mount_point = m;
            files = f;
        }
        let by_id = entries.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
        Ok(Self {
            ucas_path: utoc.with_extension("ucas"),
            container_id,
            block_size,
            entries,
            blocks,
            methods,
            by_id,
            files,
            mount_point,
            seeds: seed_vals,
            no_perfect_hash,
        })
    }

    pub fn read_entry(&self, idx: usize) -> Result<Vec<u8>> {
        let e = &self.entries[idx];
        let mut f = File::open(&self.ucas_path)?;
        let mut out = Vec::with_capacity(e.len as usize);
        let first = (e.offset / self.block_size) as usize;
        let last = ((e.offset + e.len).saturating_sub(1) / self.block_size) as usize;
        let mut skip = (e.offset % self.block_size) as usize;
        let mut remaining = e.len as usize;
        let mut cbuf = Vec::new();
        for bi in first..=last {
            let b = self.blocks[bi];
            cbuf.resize(b.csize as usize, 0);
            f.seek(SeekFrom::Start(b.offset))?;
            f.read_exact(&mut cbuf)?;
            let dec: Vec<u8> = match self.methods.get(b.method as usize).map(|s| s.as_str()) {
                Some("None") => cbuf[..b.usize as usize].to_vec(),
                Some(m) if m.eq_ignore_ascii_case("oodle") => {
                    let mut o = vec![0u8; b.usize as usize];
                    oozextract::Extractor::new()
                        .read_from_slice(&cbuf, &mut o)
                        .map_err(|e| anyhow::anyhow!("oodle: {e:?}"))?;
                    o
                }
                Some(m) if m.eq_ignore_ascii_case("zstd") => {
                    zstd::bulk::decompress(&cbuf, b.usize as usize)?
                }
                m => bail!("unsupported compression method {m:?}"),
            };
            let take = (dec.len() - skip).min(remaining);
            out.extend_from_slice(&dec[skip..skip + take]);
            remaining -= take;
            skip = 0;
        }
        Ok(out)
    }

    pub fn perfect_lookup(&self, id: &ChunkId) -> Option<usize> {
        if self.seeds.is_empty() {
            return self.by_id.get(id).copied();
        }
        let n = self.entries.len() as u64;
        let si = (hash_chunk_id(0, id) % self.seeds.len() as u64) as usize;
        let seed = self.seeds[si];
        let slot = if seed == 0 {
            return self
                .no_perfect_hash
                .iter()
                .map(|&i| i as usize)
                .find(|&i| self.entries[i].id == *id);
        } else if seed < 0 {
            (-(seed as i64) - 1) as usize
        } else {
            (hash_chunk_id(seed, id) % n) as usize
        };
        (self.entries.get(slot)?.id == *id).then_some(slot)
    }

    pub fn read_chunk(&self, id: &ChunkId) -> Result<Vec<u8>> {
        let idx = *self.by_id.get(id).context("chunk not found")?;
        self.read_entry(idx)
    }

    pub fn find_file(&self, suffix: &str) -> Option<usize> {
        self.files
            .iter()
            .find(|(p, _)| p.ends_with(suffix))
            .map(|(_, i)| *i)
    }
}

fn parse_dir_index(di: &[u8]) -> Result<(String, Vec<(String, usize)>)> {
    let mut r = Rd::new(di);
    let mount = r.fstring()?;
    let nd = r.u32()? as usize;
    let mut dirs = Vec::with_capacity(nd);
    for _ in 0..nd {
        dirs.push((r.u32()?, r.u32()?, r.u32()?, r.u32()?));
    }
    let nf = r.u32()? as usize;
    let mut fents = Vec::with_capacity(nf);
    for _ in 0..nf {
        fents.push((r.u32()?, r.u32()?, r.u32()?));
    }
    let ns = r.u32()? as usize;
    let mut st = Vec::with_capacity(ns);
    for _ in 0..ns {
        st.push(r.fstring()?);
    }
    let mut out = Vec::new();
    let mut stack = vec![(0u32, String::new())];
    while let Some((d, path)) = stack.pop() {
        if d == u32::MAX || d as usize >= dirs.len() {
            continue;
        }
        let (name, child, sib, ff) = dirs[d as usize];
        stack.push((sib, path.clone()));
        let p = if name == u32::MAX {
            path
        } else {
            format!("{path}{}/", st[name as usize])
        };
        let mut f = ff;
        while f != u32::MAX {
            let (n, nx, ud) = fents[f as usize];
            out.push((format!("{p}{}", st[n as usize]), ud as usize));
            f = nx;
        }
        stack.push((child, p));
    }
    let mount = mount.trim_start_matches("../../../").to_string();
    Ok((mount, out))
}

pub fn hash_chunk_id(seed: i32, id: &ChunkId) -> u64 {
    let mut h: u64 = if seed != 0 {
        seed as i64 as u64
    } else {
        0xcbf29ce484222325
    };
    for &b in &id.0 {
        h = h.wrapping_mul(0x00000100000001B3) ^ b as u64;
    }
    h
}

pub fn build_perfect_hash(ids: &[ChunkId]) -> Option<(Vec<i32>, Vec<usize>)> {
    let n = ids.len();
    if n == 0 {
        return None;
    }
    let seed_count = n.div_ceil(2).max(1);
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); seed_count];
    for (i, id) in ids.iter().enumerate() {
        buckets[(hash_chunk_id(0, id) % seed_count as u64) as usize].push(i);
    }
    let mut order_b: Vec<usize> = (0..seed_count).collect();
    order_b.sort_by_key(|&b| std::cmp::Reverse(buckets[b].len()));
    let mut seeds = vec![0i32; seed_count];
    let mut slot_of: Vec<Option<usize>> = vec![None; n];
    let mut taken = vec![false; n];
    for &b in &order_b {
        let items = &buckets[b];
        if items.len() <= 1 {
            continue;
        }
        let mut found = false;
        'seed: for seed in 1..=(1i32 << 22) {
            let mut slots = Vec::with_capacity(items.len());
            for &i in items {
                let s = (hash_chunk_id(seed, &ids[i]) % n as u64) as usize;
                if taken[s] || slots.contains(&s) {
                    continue 'seed;
                }
                slots.push(s);
            }
            for (k, &i) in items.iter().enumerate() {
                taken[slots[k]] = true;
                slot_of[i] = Some(slots[k]);
            }
            seeds[b] = seed;
            found = true;
            break;
        }
        if !found {
            return None;
        }
    }
    let mut free: Vec<usize> = (0..n).filter(|&s| !taken[s]).collect();
    free.reverse();
    for &b in &order_b {
        if buckets[b].len() == 1 {
            let s = free.pop()?;
            taken[s] = true;
            slot_of[buckets[b][0]] = Some(s);
            seeds[b] = -(s as i32) - 1;
        }
    }
    let mut order = vec![usize::MAX; n];
    for (i, s) in slot_of.iter().enumerate() {
        order[(*s)?] = i;
    }
    Some((seeds, order))
}

pub struct WriteChunk {
    pub id: ChunkId,
    pub data: Vec<u8>,
    pub path: Option<String>,
}

pub fn write_container(utoc: &Path, container_id: u64, chunks_in: &[WriteChunk]) -> Result<()> {
    const BLOCK: u64 = 0x10000;
    let ids: Vec<ChunkId> = chunks_in.iter().map(|c| c.id).collect();
    let (seeds, order) =
        build_perfect_hash(&ids).unwrap_or_else(|| (Vec::new(), (0..ids.len()).collect()));
    let chunks: Vec<&WriteChunk> = order.iter().map(|&i| &chunks_in[i]).collect();
    let ucas = utoc.with_extension("ucas");
    let mut cas = std::io::BufWriter::new(File::create(&ucas)?);
    let mut offlens = Vec::new();
    let mut blocks: Vec<u8> = Vec::new();
    let mut nblocks = 0u32;
    let mut cas_pos = 0u64;
    let mut virt = 0u64;
    let mut metas = Vec::new();
    for c in chunks.iter() {
        virt = align_up(virt, BLOCK);
        offlens.push((virt, c.data.len() as u64));
        for piece in c.data.chunks(BLOCK as usize) {
            cas.write_all(piece)?;
            let le = |v: u64, n: usize| v.to_le_bytes()[..n].to_vec();
            blocks.extend(le(cas_pos, 5));
            blocks.extend(le(piece.len() as u64, 3));
            blocks.extend(le(piece.len() as u64, 3));
            blocks.push(0);
            nblocks += 1;
            cas_pos += piece.len() as u64;
        }
        virt += c.data.len() as u64;
        let h = blake3::hash(&c.data);
        let mut m = [0u8; 24];
        m[..20].copy_from_slice(&h.as_bytes()[..20]);
        metas.push(m);
    }
    cas.flush()?;

    let dir_index = build_dir_index(&chunks)?;

    let mut out = Vec::new();
    out.extend_from_slice(TOC_MAGIC);
    out.push(8);
    out.extend_from_slice(&[0, 0, 0]);
    put_u32(&mut out, 144);
    put_u32(&mut out, chunks.len() as u32);
    put_u32(&mut out, nblocks);
    put_u32(&mut out, 12);
    put_u32(&mut out, 0);
    put_u32(&mut out, 32);
    put_u32(&mut out, BLOCK as u32);
    put_u32(&mut out, dir_index.len() as u32);
    put_u32(&mut out, 1);
    put_u64(&mut out, container_id);
    out.extend_from_slice(&[0u8; 16]);
    out.push(8);
    out.extend_from_slice(&[0, 0, 0]);
    put_u32(&mut out, seeds.len() as u32);
    put_u64(&mut out, u64::MAX);
    put_u32(&mut out, 0);
    put_u32(&mut out, 0);
    out.extend_from_slice(&[0u8; 40]);
    debug_assert_eq!(out.len(), 144);
    for c in chunks.iter() {
        out.extend_from_slice(&c.id.0);
    }
    for (o, l) in &offlens {
        out.extend_from_slice(&o.to_be_bytes()[3..]);
        out.extend_from_slice(&l.to_be_bytes()[3..]);
    }
    for sd in &seeds {
        put_i32(&mut out, *sd);
    }
    out.extend_from_slice(&blocks);
    out.extend_from_slice(&dir_index);
    for m in &metas {
        out.extend_from_slice(m);
    }
    std::fs::write(utoc, out)?;
    Ok(())
}

fn build_dir_index(chunks: &[&WriteChunk]) -> Result<Vec<u8>> {
    #[derive(Default)]
    struct Dir {
        name: u32,
        children: Vec<usize>,
        files: Vec<(u32, u32)>,
    }
    let mut strings: Vec<String> = Vec::new();
    let mut str_idx: HashMap<String, u32> = HashMap::new();
    let mut intern = |s: &str, strings: &mut Vec<String>| -> u32 {
        if let Some(&i) = str_idx.get(s) {
            return i;
        }
        let i = strings.len() as u32;
        strings.push(s.to_string());
        str_idx.insert(s.to_string(), i);
        i
    };
    let mut dirs = vec![Dir {
        name: u32::MAX,
        ..Default::default()
    }];
    for (ci, c) in chunks.iter().enumerate() {
        let Some(p) = &c.path else { continue };
        let parts: Vec<&str> = p.split('/').collect();
        let mut cur = 0usize;
        for d in &parts[..parts.len() - 1] {
            let ni = intern(d, &mut strings);
            let found = dirs[cur]
                .children
                .iter()
                .copied()
                .find(|&k| dirs[k].name == ni);
            cur = match found {
                Some(k) => k,
                None => {
                    dirs.push(Dir {
                        name: ni,
                        ..Default::default()
                    });
                    let k = dirs.len() - 1;
                    dirs[cur].children.push(k);
                    k
                }
            };
        }
        let fi = intern(parts[parts.len() - 1], &mut strings);
        dirs[cur].files.push((fi, ci as u32));
    }
    let mut dir_entries = Vec::new();
    let mut file_entries: Vec<(u32, u32, u32)> = Vec::new();
    for d in &dirs {
        let first_file = if d.files.is_empty() {
            u32::MAX
        } else {
            file_entries.len() as u32
        };
        for (k, (n, ud)) in d.files.iter().enumerate() {
            let next = if k + 1 < d.files.len() {
                file_entries.len() as u32 + 1
            } else {
                u32::MAX
            };
            file_entries.push((*n, next, *ud));
        }
        dir_entries.push((d.name, first_file));
    }
    let mut out = Vec::new();
    write_fstring(&mut out, "../../../");
    put_u32(&mut out, dirs.len() as u32);
    for (i, d) in dirs.iter().enumerate() {
        let first_child = d.children.first().map(|&c| c as u32).unwrap_or(u32::MAX);
        let mut next_sib = u32::MAX;
        for p in &dirs {
            if let Some(pos) = p.children.iter().position(|&c| c == i) {
                next_sib = p
                    .children
                    .get(pos + 1)
                    .map(|&c| c as u32)
                    .unwrap_or(u32::MAX);
            }
        }
        put_u32(&mut out, dir_entries[i].0);
        put_u32(&mut out, first_child);
        put_u32(&mut out, next_sib);
        put_u32(&mut out, dir_entries[i].1);
    }
    put_u32(&mut out, file_entries.len() as u32);
    for (n, nx, ud) in &file_entries {
        put_u32(&mut out, *n);
        put_u32(&mut out, *nx);
        put_u32(&mut out, *ud);
    }
    put_u32(&mut out, strings.len() as u32);
    for s in &strings {
        write_fstring(&mut out, s);
    }
    Ok(out)
}

pub const CONTAINER_HEADER_SIGNATURE: u32 = 0x496f436e;

#[derive(Clone, Debug)]
pub struct StoreEntry {
    pub imported_packages: Vec<u64>,
    pub shader_map_hashes: Vec<[u8; 20]>,
}

pub struct ContainerHeader {
    pub version: u32,
    pub entries: HashMap<u64, StoreEntry>,
}

impl ContainerHeader {
    pub fn parse(d: &[u8]) -> Result<Self> {
        let mut r = Rd::new(d);
        if r.u32()? != CONTAINER_HEADER_SIGNATURE {
            bail!("bad container header signature");
        }
        let version = r.u32()?;
        if version < 3 {
            bail!("container header version {version} not supported");
        }
        r.u64()?;
        let n = r.u32()? as usize;
        let mut ids = Vec::with_capacity(n);
        for _ in 0..n {
            ids.push(r.u64()?);
        }
        let se_len = r.u32()? as usize;
        let se_start = r.pos;
        r.bytes(se_len)?;
        let mut entries = HashMap::new();
        for (i, id) in ids.iter().enumerate() {
            let base = se_start + i * 16;
            let mut e = Rd::at(d, base);
            let (n_imp, off_imp) = (e.u32()? as usize, e.u32()? as usize);
            let (n_sh, off_sh) = (e.u32()? as usize, e.u32()? as usize);
            let mut imported_packages = Vec::with_capacity(n_imp);
            let mut a = Rd::at(d, base + off_imp);
            for _ in 0..n_imp {
                imported_packages.push(a.u64()?);
            }
            let mut shader_map_hashes = Vec::with_capacity(n_sh);
            let mut a = Rd::at(d, base + 8 + off_sh);
            for _ in 0..n_sh {
                shader_map_hashes.push(a.bytes(20)?.try_into()?);
            }
            entries.insert(
                *id,
                StoreEntry {
                    imported_packages,
                    shader_map_hashes,
                },
            );
        }
        Ok(Self { version, entries })
    }

    pub fn write(version: u32, container_id: u64, pkgs: &[(u64, StoreEntry)]) -> Vec<u8> {
        let mut o = Vec::new();
        put_u32(&mut o, CONTAINER_HEADER_SIGNATURE);
        put_u32(&mut o, version);
        put_u64(&mut o, container_id);
        put_u32(&mut o, pkgs.len() as u32);
        for (id, _) in pkgs {
            put_u64(&mut o, *id);
        }
        let fixed = pkgs.len() * 16;
        let mut tail: Vec<u8> = Vec::new();
        let mut se = Vec::new();
        for (i, (_, e)) in pkgs.iter().enumerate() {
            let view_imp = i * 16;
            let view_sh = i * 16 + 8;
            if e.imported_packages.is_empty() {
                put_u32(&mut se, 0);
                put_u32(&mut se, 0);
            } else {
                put_u32(&mut se, e.imported_packages.len() as u32);
                put_u32(&mut se, (fixed + tail.len() - view_imp) as u32);
                for p in &e.imported_packages {
                    put_u64(&mut tail, *p);
                }
            }
            if e.shader_map_hashes.is_empty() {
                put_u32(&mut se, 0);
                put_u32(&mut se, 0);
            } else {
                put_u32(&mut se, e.shader_map_hashes.len() as u32);
                put_u32(&mut se, (fixed + tail.len() - view_sh) as u32);
                for h in &e.shader_map_hashes {
                    tail.extend_from_slice(h);
                }
            }
        }
        se.extend_from_slice(&tail);
        put_u32(&mut o, se.len() as u32);
        o.extend_from_slice(&se);
        put_u32(&mut o, 0);
        put_u32(&mut o, 0);
        put_u32(&mut o, 0);
        put_u32(&mut o, 0);
        put_u32(&mut o, 0);
        if version >= 4 {
            let off = o.len() as u64 + 16;
            put_u64(&mut o, off);
            put_u64(&mut o, 4);
            put_u32(&mut o, 0);
        }
        o
    }
}
