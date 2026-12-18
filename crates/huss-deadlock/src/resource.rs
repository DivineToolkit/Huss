//! The Source 2 compiled resource container (`*_c` files): header, block table, and the edit-info special
//! dependencies textures need to know how they were compiled. Layout follows VRF's Resource.cs and
//! ResourceEditInfo (ValveResourceFormat, MIT).

use crate::bkv3::{self, KV};

pub struct Block {
    pub kind: [u8; 4],
    pub offset: usize,
    pub size: usize,
}

pub struct Resource {
    pub data: Vec<u8>,
    pub version: u16,
    pub blocks: Vec<Block>,
}

fn u32_at(b: &[u8], o: usize) -> Result<u32, String> {
    b.get(o..o + 4).map(|v| u32::from_le_bytes(v.try_into().unwrap())).ok_or_else(|| "resource is cut short".to_string())
}

fn cstr_at(b: &[u8], o: usize) -> String {
    let s = b.get(o..).unwrap_or(&[]);
    let e = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..e]).into_owned()
}

impl Resource {
    pub fn parse(data: Vec<u8>) -> Result<Resource, String> {
        if data.len() < 16 {
            return Err("resource is too small".into());
        }
        let header_version = u16::from_le_bytes([data[4], data[5]]);
        if header_version != 12 {
            return Err(format!("unknown resource header version {header_version}"));
        }
        let version = u16::from_le_bytes([data[6], data[7]]);
        let block_offset = u32_at(&data, 8)? as usize;
        let count = u32_at(&data, 12)? as usize;
        let mut pos = 8 + block_offset;
        let mut blocks = Vec::with_capacity(count);
        for _ in 0..count {
            let kind: [u8; 4] = data.get(pos..pos + 4).ok_or("block table is cut short")?.try_into().unwrap();
            let offset = pos + 4 + u32_at(&data, pos + 4)? as usize;
            let size = u32_at(&data, pos + 8)? as usize;
            if offset + size > data.len() {
                return Err(format!("block {} runs past the end of the file", String::from_utf8_lossy(&kind)));
            }
            blocks.push(Block { kind, offset, size });
            pos += 12;
        }
        Ok(Resource { data, version, blocks })
    }

    pub fn block(&self, kind: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| &b.kind == kind.as_bytes())
    }

    pub fn block_bytes(&self, kind: &str) -> Option<&[u8]> {
        self.block(kind).map(|b| &self.data[b.offset..b.offset + b.size])
    }

    pub fn bytes_of(&self, b: &Block) -> &[u8] {
        &self.data[b.offset..b.offset + b.size]
    }

    /// A KV3 block (DATA, CTRL, MDAT, ASEQ, AGRP…).
    pub fn kv(&self, kind: &str) -> Result<KV, String> {
        let b = self.block_bytes(kind).ok_or_else(|| format!("no {kind} block"))?;
        bkv3::parse(b).map_err(|e| format!("{kind}: {e}"))
    }

    /// Special dependencies `(string, compiler identifier)` from REDI or RED2.
    pub fn special_deps(&self) -> Vec<(String, String)> {
        if let Some(b) = self.block("RED2") {
            if let Ok(kv) = bkv3::parse(self.bytes_of(b)) {
                return kv
                    .at("m_SpecialDependencies")
                    .arr()
                    .iter()
                    .map(|d| (d.at("m_String").str().to_string(), d.at("m_CompilerIdentifier").str().to_string()))
                    .collect();
            }
            return Vec::new();
        }
        let Some(b) = self.block("REDI") else { return Vec::new() };
        let d = &self.data;
        // sub-block 3: special dependencies; each sub-block header is (relative offset, count)
        let at = b.offset + 3 * 8;
        let (Ok(rel), Ok(count)) = (u32_at(d, at), u32_at(d, at + 4)) else { return Vec::new() };
        let start = at + rel as usize;
        let mut out = Vec::new();
        for i in 0..count as usize {
            let e = start + i * 16;
            let (Ok(s), Ok(c)) = (u32_at(d, e), u32_at(d, e + 4)) else { break };
            out.push((cstr_at(d, e + s as usize), cstr_at(d, e + 4 + c as usize)));
        }
        out
    }

    /// External references (RERL): id → name.
    pub fn ext_refs(&self) -> Vec<(u64, String)> {
        let Some(b) = self.block("RERL") else { return Vec::new() };
        let d = &self.data;
        let (Ok(rel), Ok(count)) = (u32_at(d, b.offset), u32_at(d, b.offset + 4)) else { return Vec::new() };
        let start = b.offset + rel as usize;
        let mut out = Vec::new();
        for i in 0..count as usize {
            let e = start + i * 16;
            let Some(id) = d.get(e..e + 8) else { break };
            let id = u64::from_le_bytes(id.try_into().unwrap());
            let Ok(s) = u32_at(d, e + 8) else { break };
            out.push((id, cstr_at(d, e + 8 + s as usize)));
        }
        out
    }
}
