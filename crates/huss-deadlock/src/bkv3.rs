//! Binary KV3 (the DATA, CTRL, RED2, MDAT, ASEQ… blocks of compiled Source 2 resources): versions 1 to 5,
//! uncompressed, LZ4 (with chained binary-blob frames) and Zstandard. A port of VRF's BinaryKV3 reader
//! (ValveResourceFormat, MIT). Text KV3 blocks (`<!-- kv3 …`) go through the text parser in kv3.rs.

use crate::kv3;
use crate::lz4;

#[derive(Debug, Clone, PartialEq, Default)]
pub enum KV {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Double(f64),
    Str(String),
    Blob(Vec<u8>),
    /// A packed array of 8-bit integers (kept as bytes: animation and mesh data).
    Bytes(Vec<u8>),
    Arr(Vec<KV>),
    Obj(Vec<(String, KV)>),
}

static NULL: KV = KV::Null;

impl KV {
    pub fn get(&self, key: &str) -> Option<&KV> {
        match self {
            KV::Obj(o) => o.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    /// `self[key]`, or Null.
    pub fn at(&self, key: &str) -> &KV {
        self.get(key).unwrap_or(&NULL)
    }
    pub fn idx(&self, i: usize) -> &KV {
        match self {
            KV::Arr(a) => a.get(i).unwrap_or(&NULL),
            _ => &NULL,
        }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, KV::Null)
    }
    pub fn str(&self) -> &str {
        match self {
            KV::Str(s) => s,
            _ => "",
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            KV::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn i64(&self) -> Option<i64> {
        match *self {
            KV::Int(i) => Some(i),
            KV::UInt(u) => Some(u as i64),
            KV::Double(d) => Some(d as i64),
            KV::Bool(b) => Some(b as i64),
            _ => None,
        }
    }
    pub fn int(&self) -> i64 {
        self.i64().unwrap_or(0)
    }
    pub fn u64(&self) -> Option<u64> {
        match *self {
            KV::Int(i) => Some(i as u64),
            KV::UInt(u) => Some(u),
            KV::Double(d) => Some(d as i64 as u64),
            KV::Bool(b) => Some(b as u64),
            _ => None,
        }
    }
    pub fn f64(&self) -> Option<f64> {
        match *self {
            KV::Int(i) => Some(i as f64),
            KV::UInt(u) => Some(u as f64),
            KV::Double(d) => Some(d),
            KV::Bool(b) => Some(b as i64 as f64),
            _ => None,
        }
    }
    pub fn f32(&self) -> f32 {
        self.f64().unwrap_or(0.0) as f32
    }
    pub fn bool(&self) -> bool {
        match *self {
            KV::Bool(b) => b,
            KV::Int(i) => i != 0,
            KV::UInt(u) => u != 0,
            _ => false,
        }
    }
    pub fn arr(&self) -> &[KV] {
        match self {
            KV::Arr(a) => a,
            _ => &[],
        }
    }
    pub fn len(&self) -> usize {
        match self {
            KV::Arr(a) => a.len(),
            KV::Bytes(b) | KV::Blob(b) => b.len(),
            KV::Obj(o) => o.len(),
            _ => 0,
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn obj(&self) -> &[(String, KV)] {
        match self {
            KV::Obj(o) => o,
            _ => &[],
        }
    }
    /// Blob or packed byte array contents (or an array of small integers).
    pub fn bytes(&self) -> Option<std::borrow::Cow<'_, [u8]>> {
        match self {
            KV::Blob(b) | KV::Bytes(b) => Some(std::borrow::Cow::Borrowed(b)),
            KV::Arr(a) => Some(std::borrow::Cow::Owned(a.iter().map(|v| v.int() as u8).collect())),
            _ => None,
        }
    }
    pub fn floats(&self) -> Vec<f32> {
        match self {
            KV::Arr(a) => a.iter().map(|v| v.f32()).collect(),
            _ => Vec::new(),
        }
    }
    pub fn ints(&self) -> Vec<i64> {
        match self {
            KV::Arr(a) => a.iter().map(|v| v.int()).collect(),
            KV::Bytes(b) => b.iter().map(|&v| v as i64).collect(),
            _ => Vec::new(),
        }
    }
    pub fn strings(&self) -> Vec<String> {
        self.arr().iter().map(|v| v.str().to_string()).collect()
    }

    /// As the text-KV3 value type (blobs become arrays of numbers).
    pub fn to_kv3(&self) -> kv3::Value {
        use kv3::Value as V;
        match self {
            KV::Null => V::Null,
            KV::Bool(b) => V::Bool(*b),
            KV::Int(i) => V::Int(*i),
            KV::UInt(u) if *u <= i64::MAX as u64 => V::Int(*u as i64),
            KV::UInt(u) => V::UInt(*u),
            KV::Double(d) => V::Float(*d),
            KV::Str(s) => V::Str(s.clone()),
            KV::Blob(b) | KV::Bytes(b) => V::Arr(b.iter().map(|&x| V::Int(x as i64)).collect()),
            KV::Arr(a) => V::Arr(a.iter().map(|x| x.to_kv3()).collect()),
            KV::Obj(o) => V::Obj(o.iter().map(|(k, v)| (k.clone(), v.to_kv3())).collect()),
        }
    }

    /// From a text-KV3 value.
    pub fn from_kv3(v: &kv3::Value) -> KV {
        use kv3::Value as V;
        match v {
            V::Null => KV::Null,
            V::Bool(b) => KV::Bool(*b),
            V::Int(i) => KV::Int(*i),
            V::UInt(u) => KV::UInt(*u),
            V::Float(f) => KV::Double(*f),
            V::Str(s) => KV::Str(s.clone()),
            V::Arr(a) => KV::Arr(a.iter().map(KV::from_kv3).collect()),
            V::Obj(o) => KV::Obj(o.iter().map(|(k, v)| (k.clone(), KV::from_kv3(v))).collect()),
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as J;
        match self {
            KV::Null => J::Null,
            KV::Bool(b) => J::Bool(*b),
            KV::Int(i) => J::from(*i),
            KV::UInt(u) => J::from(*u),
            KV::Double(d) => serde_json::Number::from_f64(*d).map(J::Number).unwrap_or(J::Null),
            KV::Str(s) => J::String(s.clone()),
            KV::Blob(b) => J::String(format!("<blob {} bytes>", b.len())),
            KV::Bytes(b) => J::String(format!("<bytes {}>", b.len())),
            KV::Arr(a) => J::Array(a.iter().map(|x| x.to_json()).collect()),
            KV::Obj(o) => {
                let mut m = serde_json::Map::new();
                for (k, v) in o {
                    m.insert(k.clone(), v.to_json());
                }
                J::Object(m)
            }
        }
    }
}

struct Cur<'a> {
    b: &'a [u8],
    o: usize,
}

impl<'a> Cur<'a> {
    fn u32(&mut self) -> Result<u32, String> {
        let v = self.b.get(self.o..self.o + 4).ok_or("KV3 header is cut short")?;
        self.o += 4;
        Ok(u32::from_le_bytes(v.try_into().unwrap()))
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }
    fn u16(&mut self) -> Result<u16, String> {
        let v = self.b.get(self.o..self.o + 2).ok_or("KV3 header is cut short")?;
        self.o += 2;
        Ok(u16::from_le_bytes(v.try_into().unwrap()))
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let v = self.b.get(self.o..self.o + n).ok_or("KV3 data is cut short")?;
        self.o += n;
        Ok(v)
    }
}

/// A lane of fixed-size values, read front to back.
#[derive(Clone, Copy, Default)]
struct Lane<'a> {
    b: &'a [u8],
}

impl<'a> Lane<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.b.len() < n {
            return Err("KV3 value lane is cut short".into());
        }
        let (h, t) = self.b.split_at(n);
        self.b = t;
        Ok(h)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

#[derive(Clone, Copy, Default)]
struct Lanes<'a> {
    b1: Lane<'a>,
    b2: Lane<'a>,
    b4: Lane<'a>,
    b8: Lane<'a>,
}

struct Ctx<'a> {
    version: u32,
    types: Lane<'a>,
    object_lengths: Lane<'a>,
    blobs: Vec<Vec<u8>>,
    next_blob: usize,
    strings: Vec<String>,
    buf: Lanes<'a>,
    aux: Lanes<'a>,
}

fn align(o: usize, a: usize) -> usize {
    (o + a - 1) / a * a
}

fn decompress(method: u32, src: &[u8], size: usize) -> Result<Vec<u8>, String> {
    match method {
        0 => Ok(src.get(..size).ok_or("KV3 buffer is cut short")?.to_vec()),
        1 => lz4::decode(src, size),
        2 => {
            if size == 0 && src.is_empty() {
                return Ok(Vec::new());
            }
            let out = zstd::bulk::decompress(src, size).map_err(|e| format!("KV3 zstd: {e}"))?;
            if out.len() != size {
                return Err("KV3 zstd buffer has the wrong size".into());
            }
            Ok(out)
        }
        m => Err(format!("KV3 compression {m} is not supported")),
    }
}

fn read_strings(b: &[u8], count: usize) -> Result<(Vec<String>, usize), String> {
    let mut out = Vec::with_capacity(count);
    let mut o = 0;
    for _ in 0..count {
        let e = b[o..].iter().position(|&c| c == 0).ok_or("KV3 strings are cut short")? + o;
        out.push(String::from_utf8_lossy(&b[o..e]).into_owned());
        o = e + 1;
    }
    Ok((out, o))
}

/// Parses a binary KV3 block (or a text one).
pub fn parse(block: &[u8]) -> Result<KV, String> {
    let mut c = Cur { b: block, o: 0 };
    let magic = c.u32()?;
    if magic == 0x2D2D_213C {
        // "<!--": text KV3
        let end = block.iter().position(|&b| b == 0).unwrap_or(block.len());
        let text = String::from_utf8_lossy(&block[..end]);
        return kv3::parse(&text).map(|v| KV::from_kv3(&v)).map_err(|e| e.0);
    }
    if magic == 0x0356_4B56 {
        return Err("legacy VKV3 blocks are not supported".into());
    }
    if magic & 0xFFFF_FF00 != 0x4B56_3300 {
        return Err(format!("not a KV3 block ({magic:08x})"));
    }
    let version = magic & 0xFF;
    if !(1..=5).contains(&version) {
        return Err(format!("KV3 version {version} is not supported"));
    }
    c.take(16)?; // format guid
    let method = c.u32()?;
    let (mut frame_size, mut count_types, mut count_blocks, mut size_blobs) = (0u16, 0usize, 0usize, 0usize);
    let (count1, count4, count8, size_total, size_compressed_total);
    if version == 1 {
        count1 = c.i32()? as usize;
        count4 = c.i32()? as usize;
        count8 = c.i32()? as usize;
        size_total = c.i32()? as usize;
        size_compressed_total = block.len() - c.o;
    } else {
        let dict = c.u16()?;
        if dict != 0 {
            return Err("KV3 compression dictionaries are not supported".into());
        }
        frame_size = c.u16()?;
        count1 = c.i32()? as usize;
        count4 = c.i32()? as usize;
        count8 = c.i32()? as usize;
        count_types = c.i32()? as usize;
        c.u16()?;
        c.u16()?;
        size_total = c.i32()? as usize;
        size_compressed_total = c.i32()? as usize;
        count_blocks = c.i32()? as usize;
        size_blobs = c.i32()? as usize;
    }
    let (mut count2, mut _size_block_sizes) = (0usize, 0usize);
    if version >= 4 {
        count2 = c.i32()? as usize;
        _size_block_sizes = c.i32()? as usize;
    }
    let (size_buf1, size_cbuf1, size_buf2, size_cbuf2, c1b2, c2b2, c4b2, c8b2, objects_b2);
    if version >= 5 {
        size_buf1 = c.i32()? as usize;
        size_cbuf1 = c.i32()? as usize;
        size_buf2 = c.i32()? as usize;
        size_cbuf2 = c.i32()? as usize;
        c1b2 = c.i32()? as usize;
        c2b2 = c.i32()? as usize;
        c4b2 = c.i32()? as usize;
        c8b2 = c.i32()? as usize;
        c.i32()?;
        objects_b2 = c.i32()? as usize;
        c.i32()?;
        c.i32()?;
    } else {
        size_buf1 = size_total;
        size_cbuf1 = size_compressed_total;
        (size_buf2, size_cbuf2, c1b2, c2b2, c4b2, c8b2, objects_b2) = (0, 0, 0, 0, 0, 0, 0);
    }
    // before v5, zstd holds the buffer and the blobs as one stream
    let decomp1 = if version < 5 && method == 2 { size_buf1 + size_blobs } else { size_buf1 };
    let raw1 = if method == 0 {
        c.take(decomp1)?.to_vec()
    } else {
        let src = c.take(size_cbuf1)?;
        decompress(method, src, decomp1)?
    };
    let buf1 = &raw1[..size_buf1];

    let mut lanes1 = Lanes::default();
    let mut o = 0usize;
    if count1 > 0 {
        lanes1.b1 = Lane { b: &buf1[o..o + count1] };
        o += count1;
    }
    if count2 > 0 {
        o = align(o, 2);
        lanes1.b2 = Lane { b: &buf1[o..o + count2 * 2] };
        o += count2 * 2;
    }
    if count4 > 0 {
        o = align(o, 4);
        lanes1.b4 = Lane { b: &buf1[o..o + count4 * 4] };
        o += count4 * 4;
    }
    if count8 > 0 {
        o = align(o, 8);
        lanes1.b8 = Lane { b: buf1.get(o..o + count8 * 8).ok_or("KV3 8-byte lane is cut short")? };
        o += count8 * 8;
    } else if version < 5 {
        o = align(o, 8);
    }
    let count_strings = lanes1.b4.i32()? as usize;
    let strings;
    let types;
    let mut main = lanes1;
    let mut blob_sizes: &[u8] = &[];
    let raw2;
    let mut object_lengths = Lane::default();
    if version >= 5 {
        let (s, used) = read_strings(lanes1.b1.b, count_strings)?;
        strings = s;
        lanes1.b1.b = &lanes1.b1.b[used..];
        let src = c.take(if method == 0 { size_buf2 } else { size_cbuf2 })?;
        raw2 = decompress(method, src, size_buf2)?;
        let b2 = &raw2[..];
        let mut o2 = objects_b2 * 4;
        object_lengths = Lane { b: &b2[..o2] };
        let mut l2 = Lanes::default();
        if c1b2 > 0 {
            l2.b1 = Lane { b: &b2[o2..o2 + c1b2] };
            o2 += c1b2;
        }
        if c2b2 > 0 {
            o2 = align(o2, 2);
            l2.b2 = Lane { b: &b2[o2..o2 + c2b2 * 2] };
            o2 += c2b2 * 2;
        }
        if c4b2 > 0 {
            o2 = align(o2, 4);
            l2.b4 = Lane { b: &b2[o2..o2 + c4b2 * 4] };
            o2 += c4b2 * 4;
        }
        if c8b2 > 0 {
            o2 = align(o2, 8);
            l2.b8 = Lane { b: &b2[o2..o2 + c8b2 * 8] };
            o2 += c8b2 * 8;
        }
        types = Lane { b: b2.get(o2..o2 + count_types).ok_or("KV3 types are cut short")? };
        o2 += count_types;
        if count_blocks > 0 {
            blob_sizes = &b2[o2..];
        }
        main = l2;
    } else {
        let (s, used) = read_strings(&buf1[o..], count_strings)?;
        strings = s;
        let strings_start = o;
        o += used;
        let types_len = if version == 1 { size_total.checked_sub(o + 4) } else { (count_types + strings_start).checked_sub(o) }.ok_or("KV3 types are cut short")?;
        if o + types_len > buf1.len() {
            return Err("KV3 types are cut short".into());
        }
        types = Lane { b: &buf1[o..o + types_len] };
        o += types_len;
        if count_blocks > 0 {
            blob_sizes = &buf1[o..];
        }
    }
    let aux = lanes1;
    // binary blobs
    let mut blobs = Vec::new();
    if count_blocks > 0 {
        let lens: Vec<usize> = (0..count_blocks).map(|i| u32::from_le_bytes(blob_sizes[i * 4..i * 4 + 4].try_into().unwrap()) as usize).collect();
        let mut rest = &blob_sizes[count_blocks * 4 + 4..]; // lengths, then the 0xFFEEDD00 trailer
        match method {
            0 => {
                for &l in &lens {
                    blobs.push(c.take(l)?.to_vec());
                }
            }
            1 => {
                // frames of up to frame_size bytes, chained across blobs: decoded into one buffer
                let total: usize = lens.iter().sum();
                let mut all = Vec::with_capacity(total);
                for &l in &lens {
                    let end = all.len() + l;
                    while all.len() < end {
                        let csize = u16::from_le_bytes([rest[0], rest[1]]) as usize;
                        rest = &rest[2..];
                        let src = c.take(csize)?;
                        let want = (end - all.len()).min(frame_size.max(1) as usize);
                        let got = lz4::decode_append(src, &mut all, want)?;
                        if got == 0 {
                            return Err("empty LZ4 blob frame".into());
                        }
                    }
                }
                let mut at = 0;
                for &l in &lens {
                    blobs.push(all[at..at + l].to_vec());
                    at += l;
                }
            }
            2 => {
                if version >= 5 {
                    let csize = size_compressed_total - size_cbuf1 - size_cbuf2;
                    let src = c.take(csize)?;
                    let total: usize = lens.iter().sum();
                    let all = zstd::stream::decode_all(src).map_err(|e| format!("KV3 zstd blobs: {e}"))?;
                    if all.len() < total {
                        return Err("KV3 zstd blobs are cut short".into());
                    }
                    let mut at = 0;
                    for &l in &lens {
                        blobs.push(all[at..at + l].to_vec());
                        at += l;
                    }
                } else {
                    let mut at = size_buf1;
                    for &l in &lens {
                        blobs.push(raw1[at..at + l].to_vec());
                        at += l;
                    }
                }
            }
            _ => return Err("unsupported KV3 compression".into()),
        }
    }
    let mut ctx = Ctx { version, types, object_lengths, blobs, next_blob: 0, strings, buf: main, aux };
    let (t, _) = read_type(&mut ctx)?;
    read_value(&mut ctx, t, false)
}

fn read_type(ctx: &mut Ctx) -> Result<(u8, u8), String> {
    let mut t = ctx.types.u8()?;
    let mut flag = 0;
    if ctx.version >= 3 {
        if t & 0x80 != 0 {
            flag = ctx.types.u8()?;
        }
        if t & 0x40 != 0 {
            ctx.types.u8()?;
        }
        t &= 0x3F;
    } else {
        if t & 0x80 != 0 {
            flag = ctx.types.u8()?;
        }
        t &= 0x7F;
    }
    Ok((t, flag))
}

fn string(ctx: &Ctx, id: i32) -> String {
    if id >= 0 && (id as usize) < ctx.strings.len() { ctx.strings[id as usize].clone() } else { String::new() }
}

/// Reads one value. Primitives come from the main or the auxiliary lanes (`aux`, for elements of
/// ARRAY_TYPE_AUXILIARY_BUFFER arrays); strings, blobs and container lengths always come from the main buffer.
fn read_value(ctx: &mut Ctx, t: u8, aux: bool) -> Result<KV, String> {
    macro_rules! lane {
        () => {
            if aux { &mut ctx.aux } else { &mut ctx.buf }
        };
    }
    Ok(match t {
        1 => KV::Null,
        13 => KV::Bool(true),
        14 => KV::Bool(false),
        15 => KV::Int(0),
        16 => KV::Int(1),
        17 => KV::Double(0.0),
        18 => KV::Double(1.0),
        26 => KV::UInt(0),
        27 => KV::UInt(1),
        2 => KV::Bool(lane!().b1.u8()? != 0),
        22 => KV::Int(lane!().b1.u8()? as i8 as i64),
        23 => KV::UInt(lane!().b1.u8()? as u64),
        20 => KV::Int(i16::from_le_bytes(lane!().b2.take(2)?.try_into().unwrap()) as i64),
        21 => KV::UInt(u16::from_le_bytes(lane!().b2.take(2)?.try_into().unwrap()) as u64),
        11 => KV::Int(lane!().b4.i32()? as i64),
        12 => KV::UInt(u32::from_le_bytes(lane!().b4.take(4)?.try_into().unwrap()) as u64),
        19 => KV::Double(f32::from_le_bytes(lane!().b4.take(4)?.try_into().unwrap()) as f64),
        3 => KV::Int(i64::from_le_bytes(lane!().b8.take(8)?.try_into().unwrap())),
        4 => KV::UInt(u64::from_le_bytes(lane!().b8.take(8)?.try_into().unwrap())),
        5 => KV::Double(f64::from_le_bytes(lane!().b8.take(8)?.try_into().unwrap())),
        6 => {
            let id = ctx.buf.b4.i32()?;
            KV::Str(string(ctx, id))
        }
        7 if ctx.version < 2 => {
            let n = ctx.buf.b4.i32()?;
            if n > 0 { KV::Blob(ctx.buf.b1.take(n as usize)?.to_vec()) } else { KV::Blob(Vec::new()) }
        }
        7 => {
            let i = ctx.next_blob;
            ctx.next_blob += 1;
            KV::Blob(std::mem::take(ctx.blobs.get_mut(i).ok_or("KV3 blob index out of range")?))
        }
        8 => {
            let n = ctx.buf.b4.i32()? as usize;
            let mut a = Vec::with_capacity(n.min(1 << 20));
            for _ in 0..n {
                let (st, _) = read_type(ctx)?;
                a.push(read_value(ctx, st, false)?);
            }
            KV::Arr(a)
        }
        10 | 24 | 25 => {
            let n = if t == 10 { ctx.buf.b4.i32()? as usize } else { ctx.buf.b1.u8()? as usize };
            let (st, _) = read_type(ctx)?;
            let el_aux = t == 25;
            let lanes = if el_aux { &mut ctx.aux } else { &mut ctx.buf };
            if let Some(v) = packed(st, n, lanes)? {
                v
            } else {
                let mut a = Vec::with_capacity(n.min(1 << 20));
                for _ in 0..n {
                    a.push(read_value(ctx, st, el_aux)?);
                }
                KV::Arr(a)
            }
        }
        9 => {
            let n = if ctx.version >= 5 { ctx.object_lengths.i32()? as usize } else { ctx.buf.b4.i32()? as usize };
            let mut o = Vec::with_capacity(n.min(1 << 16));
            for _ in 0..n {
                let (st, _) = read_type(ctx)?;
                let id = ctx.buf.b4.i32()?;
                let name = string(ctx, id);
                let v = read_value(ctx, st, false)?;
                o.push((name, v));
            }
            KV::Obj(o)
        }
        other => return Err(format!("unknown KV3 type {other}")),
    })
}

fn packed(st: u8, n: usize, lane: &mut Lanes) -> Result<Option<KV>, String> {
    Ok(Some(match st {
        2 => KV::Arr(lane.b1.take(n)?.iter().map(|&b| KV::Bool(b != 0)).collect()),
        22 => KV::Arr(lane.b1.take(n)?.iter().map(|&b| KV::Int(b as i8 as i64)).collect()),
        23 => KV::Bytes(lane.b1.take(n)?.to_vec()),
        20 => KV::Arr(lane.b2.take(n * 2)?.chunks_exact(2).map(|c| KV::Int(i16::from_le_bytes([c[0], c[1]]) as i64)).collect()),
        21 => KV::Arr(lane.b2.take(n * 2)?.chunks_exact(2).map(|c| KV::UInt(u16::from_le_bytes([c[0], c[1]]) as u64)).collect()),
        11 => KV::Arr(lane.b4.take(n * 4)?.chunks_exact(4).map(|c| KV::Int(i32::from_le_bytes(c.try_into().unwrap()) as i64)).collect()),
        12 => KV::Arr(lane.b4.take(n * 4)?.chunks_exact(4).map(|c| KV::UInt(u32::from_le_bytes(c.try_into().unwrap()) as u64)).collect()),
        19 => KV::Arr(lane.b4.take(n * 4)?.chunks_exact(4).map(|c| KV::Double(f32::from_le_bytes(c.try_into().unwrap()) as f64)).collect()),
        3 => KV::Arr(lane.b8.take(n * 8)?.chunks_exact(8).map(|c| KV::Int(i64::from_le_bytes(c.try_into().unwrap()))).collect()),
        4 => KV::Arr(lane.b8.take(n * 8)?.chunks_exact(8).map(|c| KV::UInt(u64::from_le_bytes(c.try_into().unwrap()))).collect()),
        5 => KV::Arr(lane.b8.take(n * 8)?.chunks_exact(8).map(|c| KV::Double(f64::from_le_bytes(c.try_into().unwrap()))).collect()),
        _ => return Ok(None),
    }))
}
