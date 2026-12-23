use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HRESULT, Interface, PCSTR, PCWSTR, s, w};

// ---------------------------------------------------------------- input hook
// Up to 8 synthetic keys held at once (a key plus its modifiers), one per byte.
static FAKE_KEYS: AtomicU64 = AtomicU64::new(0);

unsafe extern "system" fn fake_get_async_key_state(vk: i32) -> i16 {
    let k = FAKE_KEYS.load(Ordering::SeqCst);
    for i in 0..8 {
        let b = ((k >> (i * 8)) & 0xff) as i32;
        // a modifier held is also its left-hand key (and the reverse), however the binding asks for it
        let same = |x: i32, y: i32| x == y || matches!((x, y), (0x10, 0xA0) | (0xA0, 0x10) | (0x11, 0xA2) | (0xA2, 0x11) | (0x12, 0xA4) | (0xA4, 0x12));
        if b != 0 && same(b, vk) {
            return i16::MIN;
        }
    }
    0
}

unsafe fn patch_iat(module: HMODULE, dll: &str, func: &str, newf: usize) -> bool {
    unsafe {
        let base = module.0 as usize;
        let e_lfanew = *((base + 0x3c) as *const u32) as usize;
        let opt = base + e_lfanew + 24;
        let imp_rva = *((opt + 112 + 8) as *const u32) as usize;
        if imp_rva == 0 {
            return false;
        }
        let mut d = base + imp_rva;
        let mut patched = false;
        loop {
            let orig_first = *(d as *const u32) as usize;
            let name_rva = *((d + 12) as *const u32) as usize;
            let first = *((d + 16) as *const u32) as usize;
            if name_rva == 0 {
                break;
            }
            let name = CStr::from_ptr((base + name_rva) as *const i8).to_string_lossy();
            if name.eq_ignore_ascii_case(dll) {
                let names = if orig_first != 0 { orig_first } else { first };
                let mut i = 0usize;
                loop {
                    let t = *((base + names + i * 8) as *const u64);
                    if t == 0 {
                        break;
                    }
                    if t & (1u64 << 63) == 0 {
                        let fname = CStr::from_ptr((base + t as usize + 2) as *const i8).to_string_lossy();
                        if fname == func {
                            let slot = (base + first + i * 8) as *mut usize;
                            let mut old = PAGE_PROTECTION_FLAGS(0);
                            let _ = VirtualProtect(slot as _, 8, PAGE_READWRITE, &mut old);
                            *slot = newf;
                            let _ = VirtualProtect(slot as _, 8, old, &mut old);
                            patched = true;
                        }
                    }
                    i += 1;
                }
            }
            d += 20;
        }
        patched
    }
}

// ---------------------------------------------------------------- draw hook (under XXMI)
// The real immediate context's DrawIndexed and Draw: every draw that reaches the GPU passes here, the game's own
// (when XXMI lets it through) and those a mod's command lists issue. The vtable is shared by every immediate context
// of System32's d3d11, so it is patched once through a throwaway device made before XXMI is loaded.
// System32's d3d11 gives each immediate context its own vtable and swaps its entries as state changes, so patching
// it does not hold. Instead XXMI's pointer to the real context (`_orig` in its HackerContext, through which it passes
// every call on, its command lists' draws included) is pointed at a proxy: an object whose vtable is made of small
// thunks that put the real context back in `this` and jump to whatever the real vtable holds at that moment. Its
// DrawIndexed and Draw entries come here first.
type DrawIndexedFn = unsafe extern "system" fn(*mut c_void, u32, u32, i32);
type DrawFn = unsafe extern "system" fn(*mut c_void, u32, u32);
/// The real context behind the proxy.
static REAL_CTX: AtomicUsize = AtomicUsize::new(0);
static REAL_DRAWS: AtomicUsize = AtomicUsize::new(0);
const PROXY_SLOTS: usize = 160;

thread_local! {
    static CAP: RefCell<Option<Capture>> = const { RefCell::new(None) };
    /// The host's colour draw in progress (draw table index), -1 outside them, `SKIN_PASS` in the skinning pass.
    static CURRENT: std::cell::Cell<i32> = const { std::cell::Cell::new(-1) };
}

/// `CURRENT` while the skinning pass runs (its stream-output draws, the mod's own among them).
const SKIN_PASS: i32 = -2;

fn real_slot(slot: usize) -> (*mut c_void, usize) {
    let real = REAL_CTX.load(Ordering::SeqCst);
    let vt = unsafe { *(real as *const usize) };
    (real as *mut c_void, unsafe { *((vt as *const usize).add(slot)) })
}

unsafe extern "system" fn hook_draw_indexed(_proxy: *mut c_void, count: u32, start: u32, base: i32) {
    REAL_DRAWS.fetch_add(1, Ordering::Relaxed);
    let (real, f) = real_slot(12);
    record(real, true, count, start, base);
    let f: DrawIndexedFn = unsafe { std::mem::transmute(f) };
    unsafe { f(real, count, start, base) }
}

unsafe extern "system" fn hook_draw(_proxy: *mut c_void, count: u32, start: u32) {
    REAL_DRAWS.fetch_add(1, Ordering::Relaxed);
    let (real, f) = real_slot(13);
    record(real, false, count, start, 0);
    let f: DrawFn = unsafe { std::mem::transmute(f) };
    unsafe { f(real, count, start) }
}

fn readable(p: usize, len: usize) -> bool {
    if p < 0x10000 || p % 8 != 0 {
        return false;
    }
    let mut mbi = MEMORY_BASIC_INFORMATION::default();
    let n = unsafe { VirtualQuery(Some(p as *const c_void), &mut mbi, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) };
    if n == 0 || mbi.State != MEM_COMMIT {
        return false;
    }
    let prot = mbi.Protect.0;
    let ok = prot & (PAGE_READONLY.0 | PAGE_READWRITE.0 | PAGE_EXECUTE_READ.0 | PAGE_EXECUTE_READWRITE.0 | PAGE_WRITECOPY.0 | PAGE_EXECUTE_WRITECOPY.0) != 0 && prot & PAGE_GUARD.0 == 0;
    ok && p + len <= mbi.BaseAddress as usize + mbi.RegionSize
}

/// The image range of a loaded module.
unsafe fn module_range(m: HMODULE) -> (usize, usize) {
    let base = m.0 as usize;
    let e_lfanew = unsafe { *((base + 0x3c) as *const u32) } as usize;
    let size = unsafe { *((base + e_lfanew + 24 + 56) as *const u32) } as usize;
    (base, base + size)
}

/// A proxy for context `real`: [vtable, real], the vtable of thunks `mov rcx, real; mov rax, [rcx]; jmp [rax+8*i]`
/// except DrawIndexed (12) and Draw (13).
unsafe fn make_proxy(real: usize) -> Result<usize, String> {
    let code = unsafe { VirtualAlloc(None, PROXY_SLOTS * 32, MEM_COMMIT | MEM_RESERVE, PAGE_EXECUTE_READWRITE) } as *mut u8;
    if code.is_null() {
        return Err("VirtualAlloc failed".into());
    }
    let mut vtbl = vec![0usize; PROXY_SLOTS];
    for (i, e) in vtbl.iter_mut().enumerate() {
        let t = unsafe { code.add(i * 32) };
        let mut b = vec![0x48, 0xB9];
        b.extend_from_slice(&(real as u64).to_le_bytes());
        b.extend_from_slice(&[0x48, 0x8B, 0x01, 0xFF, 0xA0]);
        b.extend_from_slice(&((i * 8) as u32).to_le_bytes());
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), t, b.len()) };
        *e = t as usize;
    }
    vtbl[12] = hook_draw_indexed as *const () as usize;
    vtbl[13] = hook_draw as *const () as usize;
    let vtbl: &'static mut [usize] = Box::leak(vtbl.into_boxed_slice());
    let obj: &'static mut [usize; 2] = Box::leak(Box::new([vtbl.as_ptr() as usize, real]));
    Ok(obj.as_ptr() as usize)
}

/// Where 3DMigoto's HackerContext keeps the real immediate context (after its vtable and the real device).
const ORIG_CTX_OFFSET: usize = 0x10;

/// Points XXMI's pass-through context (a field of its context object that holds an object answering as an
/// ID3D11DeviceContext that is not XXMI's own: 3DMigoto's `mOrigContext1` at 0x10, else found by looking) at a proxy
/// that watches its draws. Returns the field's offset.
unsafe fn hook_real_context(hacker_ctx: *mut c_void, xxmi: HMODULE) -> Result<usize, String> {
    let (lo, hi) = unsafe { module_range(xxmi) };
    let order = std::iter::once(ORIG_CTX_OFFSET / 8).chain((1..32usize).filter(|i| *i != ORIG_CTX_OFFSET / 8));
    for i in order {
        let field = hacker_ctx as usize + i * 8;
        if !readable(field, 8) {
            continue;
        }
        let p = unsafe { *(field as *const usize) };
        if p == hacker_ctx as usize || !readable(p, 8) {
            continue;
        }
        let vt = unsafe { *(p as *const usize) };
        if (vt >= lo && vt < hi) || !readable(vt, 14 * 8) || !readable(unsafe { *(vt as *const usize) }, 8) {
            continue;
        }
        let pp = p as *mut c_void;
        let Some(unk) = (unsafe { windows::core::IUnknown::from_raw_borrowed(&pp) }) else { continue };
        let Ok(c) = unk.cast::<ID3D11DeviceContext>() else { continue };
        // the same object (not another interface of it)
        if c.as_raw() as usize != p {
            continue;
        }
        drop(c);
        REAL_CTX.store(p, Ordering::SeqCst);
        let proxy = unsafe { make_proxy(p)? };
        unsafe { *(field as *mut usize) = proxy };
        return Ok(i * 8);
    }
    Err("could not find the real context under XXMI".into())
}

/// The real immediate context (not the proxy): state set on it is not seen by XXMI.
fn real_context() -> Option<ID3D11DeviceContext> {
    let p = REAL_CTX.load(Ordering::SeqCst) as *mut c_void;
    if p.is_null() {
        return None;
    }
    unsafe { ID3D11DeviceContext::from_raw_borrowed(&p) }.cloned()
}

// ---------------------------------------------------------------- capture
#[derive(Serialize)]
struct CapDraw {
    /// The host colour draw (table draw index) it happened in.
    host_draw: i32,
    indexed: bool,
    count: u32,
    start: u32,
    base: i32,
    topology: i32,
    /// vb slot -> (buffer, stride, offset)
    vb: Vec<Option<(usize, u32, u32)>>,
    /// (buffer, DXGI format, offset)
    ib: Option<(usize, u32, u32)>,
    /// pixel shader slot -> texture
    ps: Vec<(u32, usize)>,
    /// Colour writes on (a draw with its blend state masking every channel draws nothing visible).
    color: bool,
    /// The blend stream (buffer, stride, offset) of the skinning draw that wrote this draw's vb0, when it is not the
    /// vb2 bound here: the weights that skinned these vertices (an older export binds the mod's blend buffer only in
    /// the skinning pass, on the position buffer's hash, so the colour draw still has the game's at vb2).
    #[serde(skip_serializing_if = "Option::is_none")]
    skin_blend: Option<(usize, u32, u32)>,
}

#[derive(Serialize)]
struct CapBuffer {
    file: String,
    /// One of the scene's own buffers (the game's mesh), not one the mod made.
    scene: bool,
    size: u32,
    bind: u32,
    usage: i32,
}

#[derive(Serialize)]
struct CapTexture {
    /// A texture of the draw table: its index there (the caller has its picture).
    table: Option<usize>,
    /// Else its top mip, as a .dds in the capture's texture folder (named by its content, so it is written once).
    file: Option<String>,
    width: u32,
    height: u32,
    format: u32,
}

struct Capture {
    out: std::path::PathBuf,
    draws: Vec<CapDraw>,
    buffers: Vec<CapBuffer>,
    buf_ix: HashMap<usize, usize>,
    textures: Vec<CapTexture>,
    tex_ix: HashMap<usize, usize>,
    table_tex: HashMap<usize, usize>,
    scene_bufs: std::collections::HashSet<usize>,
    /// The host's stand-in texture for empty slots (not the game's, not the mod's: left out).
    dummy: usize,
    /// Where texture files go, and those already read back since the scene opened (texture -> file).
    tex_dir: std::path::PathBuf,
    known: HashMap<usize, (String, D3D11_TEXTURE2D_DESC)>,
    pending_buf: Vec<(usize, ID3D11Buffer)>,
    pending_tex: Vec<(usize, ID3D11Texture2D, D3D11_TEXTURE2D_DESC, usize)>,
    errors: Vec<String>,
    /// The skinning pass's draws: stream-output target (by pointer) -> the blend stream it read (buffer, stride,
    /// offset of its first vertex). Not copied here: the colour draw that reads the target takes it.
    skinned: HashMap<usize, (ID3D11Buffer, u32, u32)>,
}

fn record(this: *mut c_void, indexed: bool, count: u32, start: u32, base: i32) {
    let host_draw = CURRENT.with(|c| c.get());
    if host_draw < 0 && host_draw != SKIN_PASS {
        return;
    }
    CAP.with(|cap| {
        let mut cap = cap.borrow_mut();
        let Some(cap) = cap.as_mut() else { return };
        unsafe {
            let Some(ctx) = ID3D11DeviceContext::from_raw_borrowed(&this) else { return };
            let topology = ctx.IAGetPrimitiveTopology().0;
            // the skinning pass (stream output, points) is not a draw of the picture: what it read is kept, for the
            // colour draws that read what it wrote
            if host_draw == SKIN_PASS {
                let mut so: [Option<ID3D11Buffer>; 1] = [None];
                ctx.SOGetTargets(Some(&mut so));
                let mut vbs: [Option<ID3D11Buffer>; 1] = [None];
                let (mut stride, mut offset) = (0u32, 0u32);
                ctx.IAGetVertexBuffers(2, 1, Some(vbs.as_mut_ptr()), Some(&mut stride), Some(&mut offset));
                if let ([Some(t)], [Some(b)]) = (so, vbs) {
                    cap.skinned.insert(t.as_raw() as usize, (b, stride, offset + start * stride));
                }
                return;
            }
            if host_draw < 0 || topology != D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST.0 {
                return;
            }
            let Ok(dev) = ctx.GetDevice() else { return };
            let mut vbs: [Option<ID3D11Buffer>; 4] = Default::default();
            let mut strides = [0u32; 4];
            let mut offsets = [0u32; 4];
            ctx.IAGetVertexBuffers(0, 4, Some(vbs.as_mut_ptr()), Some(strides.as_mut_ptr()), Some(offsets.as_mut_ptr()));
            let mut vb = Vec::new();
            for i in 0..4 {
                vb.push(vbs[i].as_ref().map(|b| (cap.buffer(&dev, ctx, b), strides[i], offsets[i])));
            }
            let skin_blend = match vbs[0].as_ref().and_then(|b| cap.skinned.get(&(b.as_raw() as usize))).cloned() {
                Some((b, s, o)) if vbs[2].as_ref().is_none_or(|v| v.as_raw() != b.as_raw()) => Some((cap.buffer(&dev, ctx, &b), s, o)),
                _ => None,
            };
            let ib = if indexed {
                let mut b: Option<ID3D11Buffer> = None;
                let mut f = DXGI_FORMAT(0);
                let mut o = 0u32;
                ctx.IAGetIndexBuffer(Some(&mut b), Some(&mut f), Some(&mut o));
                b.map(|b| (cap.buffer(&dev, ctx, &b), f.0 as u32, o))
            } else {
                None
            };
            // the material's slots: colour, normal, light and material map
            let mut srvs: [Option<ID3D11ShaderResourceView>; 4] = Default::default();
            ctx.PSGetShaderResources(3, Some(&mut srvs));
            let mut ps = Vec::new();
            for (k, v) in srvs.iter().enumerate() {
                if let Some(v) = v
                    && let Some(t) = cap.texture(&dev, ctx, v)
                {
                    ps.push((3 + k as u32, t));
                }
            }
            let mut bs: Option<ID3D11BlendState> = None;
            ctx.OMGetBlendState(Some(&mut bs), None, None);
            let color = bs.map(|b| {
                let mut d = D3D11_BLEND_DESC::default();
                b.GetDesc(&mut d);
                d.RenderTarget[0].RenderTargetWriteMask != 0
            }).unwrap_or(true);
            cap.draws.push(CapDraw { host_draw, indexed, count, start, base, topology, vb, ib, ps, color, skin_blend });
        }
    });
}

impl Capture {
    unsafe fn buffer(&mut self, dev: &ID3D11Device, ctx: &ID3D11DeviceContext, b: &ID3D11Buffer) -> usize {
        let key = b.as_raw() as usize;
        if let Some(&i) = self.buf_ix.get(&key) {
            return i;
        }
        let i = self.buffers.len();
        let mut d = D3D11_BUFFER_DESC::default();
        unsafe { b.GetDesc(&mut d) };
        self.buffers.push(CapBuffer { file: format!("b{i}.bin"), scene: self.scene_bufs.contains(&key), size: d.ByteWidth, bind: d.BindFlags, usage: d.Usage.0 });
        self.buf_ix.insert(key, i);
        // copied now: what the buffer holds at this draw
        let sd = D3D11_BUFFER_DESC { ByteWidth: d.ByteWidth, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, StructureByteStride: 0 };
        let mut st = None;
        match unsafe { dev.CreateBuffer(&sd, None, Some(&mut st)) } {
            Ok(()) => {
                let st = st.unwrap();
                unsafe { ctx.CopyResource(&st, b) };
                self.pending_buf.push((i, st));
            }
            Err(e) => self.errors.push(format!("staging buffer {i}: {e}")),
        }
        i
    }

    unsafe fn texture(&mut self, dev: &ID3D11Device, ctx: &ID3D11DeviceContext, v: &ID3D11ShaderResourceView) -> Option<usize> {
        let res = unsafe { v.GetResource() }.ok()?;
        let key = res.as_raw() as usize;
        if let Some(&i) = self.tex_ix.get(&key) {
            return Some(i);
        }
        if key == self.dummy {
            return None;
        }
        let t: ID3D11Texture2D = res.cast().ok()?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut d) };
        let i = self.textures.len();
        self.tex_ix.insert(key, i);
        if let Some(&ti) = self.table_tex.get(&key) {
            self.textures.push(CapTexture { table: Some(ti), file: None, width: d.Width, height: d.Height, format: d.Format.0 as u32 });
            return Some(i);
        }
        if let Some((f, _)) = self.known.get(&key) {
            self.textures.push(CapTexture { table: None, file: Some(f.clone()), width: d.Width, height: d.Height, format: d.Format.0 as u32 });
            return Some(i);
        }
        // a picture bigger than a render needs (an 8K map) is read back from its first mip that fits: a quarter of
        // the bytes to read, write and decode per halving
        let mut mip = 0;
        while mip + 1 < d.MipLevels && ((d.Width >> mip) > MAX_READ || (d.Height >> mip) > MAX_READ) {
            mip += 1;
        }
        let (w, h) = ((d.Width >> mip).max(1), (d.Height >> mip).max(1));
        self.textures.push(CapTexture { table: None, file: None, width: w, height: h, format: d.Format.0 as u32 });
        let sd = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..d };
        let mut st = None;
        match unsafe { dev.CreateTexture2D(&sd, None, Some(&mut st)) } {
            Ok(()) => {
                let st = st.unwrap();
                unsafe { ctx.CopySubresourceRegion(&st, 0, 0, 0, 0, &t, mip, None) };
                self.pending_tex.push((i, st, sd, key));
            }
            Err(e) => self.errors.push(format!("staging texture {i}: {e}")),
        }
        Some(i)
    }

    /// Reads the copies back and writes the capture.
    unsafe fn finish(&mut self, ctx: &ID3D11DeviceContext) -> Result<serde_json::Value, String> {
        std::fs::create_dir_all(&self.out).map_err(|e| format!("{}: {e}", self.out.display()))?;
        std::fs::create_dir_all(&self.tex_dir).map_err(|e| format!("{}: {e}", self.tex_dir.display()))?;
        for (i, st) in std::mem::take(&mut self.pending_buf) {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)) }.map_err(|e| format!("map buffer: {e}"))?;
            let bytes = unsafe { std::slice::from_raw_parts(m.pData as *const u8, self.buffers[i].size as usize) };
            let r = std::fs::write(self.out.join(&self.buffers[i].file), bytes);
            unsafe { ctx.Unmap(&st, 0) };
            r.map_err(|e| e.to_string())?;
        }
        for (i, st, d, key) in std::mem::take(&mut self.pending_tex) {
            let (bpb, blk) = fmt_info(d.Format.0 as u32);
            let (pitch, rows) = if blk == 4 { (d.Width.div_ceil(4) * bpb, d.Height.div_ceil(4)) } else { (d.Width * bpb, d.Height) };
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe { ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)) }.map_err(|e| format!("map texture: {e}"))?;
            let mut out = dds_header(d.Width, d.Height, d.Format.0 as u32, pitch * rows);
            for y in 0..rows {
                let row = unsafe { std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), pitch as usize) };
                out.extend_from_slice(row);
            }
            unsafe { ctx.Unmap(&st, 0) };
            let name = format!("{:016x}_{}x{}_{}.dds", content_hash(&out), d.Width, d.Height, d.Format.0);
            let path = self.tex_dir.join(&name);
            if !path.exists() {
                let tmp = self.tex_dir.join(format!("{name}.part"));
                std::fs::write(&tmp, out).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
            }
            self.known.insert(key, (name.clone(), d));
            self.textures[i].file = Some(name);
        }
        let doc = serde_json::json!({ "draws": self.draws, "buffers": self.buffers, "textures": self.textures, "tex_dir": self.tex_dir, "errors": self.errors });
        std::fs::write(self.out.join("capture.json"), serde_json::to_vec(&doc).unwrap()).map_err(|e| e.to_string())?;
        Ok(serde_json::json!({ "draws": doc["draws"].as_array().map_or(0, |a| a.len()), "buffers": doc["buffers"].as_array().map_or(0, |a| a.len()), "textures": doc["textures"].as_array().map_or(0, |a| a.len()) }))
    }
}

/// A 64-bit hash of a file's bytes (FNV-1a over 8-byte words): names a texture by what it holds.
/// The largest side of a mod's picture the capture reads back (bigger ones come from a smaller mip).
const MAX_READ: u32 = 4096;

fn content_hash(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut words = b.chunks_exact(8);
    for w in &mut words {
        h = (h ^ u64::from_le_bytes(w.try_into().unwrap())).wrapping_mul(0x100000001b3);
    }
    for &x in words.remainder() {
        h = (h ^ x as u64).wrapping_mul(0x100000001b3);
    }
    h ^ b.len() as u64
}

/// (bytes per block or pixel, block size) for the formats textures come in.
fn fmt_info(f: u32) -> (u32, u32) {
    match f {
        70..=72 | 79..=81 => (8, 4),            // BC1, BC4
        73..=78 | 82..=84 | 94..=99 => (16, 4), // BC2, BC3, BC5, BC6H, BC7
        1..=4 => (16, 1),
        5..=8 => (12, 1),
        9..=22 => (8, 1),
        48..=59 => (2, 1),
        60..=65 => (1, 1),
        85 | 86 | 115 => (2, 1),
        _ => (4, 1),
    }
}

/// A DDS header (DX10) for one 2D mip.
fn dds_header(w: u32, h: u32, fmt: u32, size: u32) -> Vec<u8> {
    let mut b = Vec::with_capacity(148 + size as usize);
    b.extend_from_slice(b"DDS ");
    let mut hd = [0u32; 31];
    hd[0] = 124;
    hd[1] = 0x1 | 0x2 | 0x4 | 0x1000 | 0x80000;
    hd[2] = h;
    hd[3] = w;
    hd[4] = size;
    hd[6] = 1;
    hd[18] = 32; // pixel format size
    hd[19] = 0x4; // FOURCC
    hd[20] = u32::from_le_bytes(*b"DX10");
    hd[26] = 0x1000;
    for v in hd {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [fmt, 3, 0, 1, 0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

// ---------------------------------------------------------------- scene
#[derive(Deserialize)]
struct SceneComp {
    name: String,
    pos: String,
    dynamic: bool,
    tex: String,
    tex_stride: u32,
    blend: String,
    blend_stride: u32,
    ib: String,
    ib32: bool,
    /// TEXCOORD0 of the game layout: (byte offset, half floats)
    uv0: (u32, bool),
    /// The game's own skin pass for it (Unity's skinning VS read from the user's game); none: the helper's own.
    #[serde(default)]
    skin: Option<SceneSkin>,
    /// The game's blendshape pass before it skins (a renderer that drives blendshapes).
    #[serde(default)]
    shapes: Option<SceneShapes>,
}

#[derive(Deserialize)]
struct SceneSkin {
    /// Unity's skinning VS bytecode (4, 2 or 1 bones a vertex).
    vs: String,
    /// The renderer's bone count: the palette buffer is 48 bytes (3 float4 rows) a bone.
    bones: u32,
    /// BLENDWEIGHTS in the blend stream (vb2): (byte offset, DXGI format); none for the one-bone shader.
    #[serde(default)]
    weights: Option<(u32, u32)>,
    /// BLENDINDICES in the blend stream: (byte offset, DXGI format).
    indices: (u32, u32),
    /// The palette (bones x 3 float4 rows); none: every bone identity (the bind pose).
    #[serde(default)]
    palette: Option<String>,
}

#[derive(Deserialize)]
struct SceneShapes {
    /// Unity's Internal-BlendShape compute shader bytecode.
    cs: String,
    /// The mesh's shape deltas (40 bytes each: vertex index, position, normal and tangent deltas).
    deltas: String,
    /// Per active shape frame: (first delta, delta count, weight).
    dispatch: Vec<(u32, u32, f32)>,
}

#[derive(Deserialize)]
struct SceneDraw {
    comp: usize,
    first: u32,
    count: u32,
    /// Drawn with colour writes (a material of a known shader family).
    color: bool,
    /// (pixel shader slot, scene texture index)
    slots: Vec<(u32, usize)>,
    /// The game's VS and PS bytecode for its material: bound through XXMI so it sees the game's shaders.
    #[serde(default)]
    vs: Option<String>,
    #[serde(default)]
    ps: Option<String>,
}

#[derive(Deserialize)]
struct SceneTex {
    name: String,
    width: u32,
    height: u32,
    mips: u32,
    dxgi: u32,
    /// The game's own texel bytes (full mip chain; `.z`: zlib), when known: the texture is created with them, so its
    /// hash is the game's. Without them it is created with its exact desc and no content.
    #[serde(default)]
    raw: Option<String>,
    /// The game creates it empty and fills it afterwards (RGB24): no data, its hash is the desc alone.
    #[serde(default)]
    empty: bool,
    /// The game's half texture quality: mip 0 dropped.
    #[serde(default)]
    half: bool,
}

#[derive(Deserialize)]
struct SceneFile {
    comps: Vec<SceneComp>,
    draws: Vec<SceneDraw>,
    textures: Vec<SceneTex>,
    /// Older scenes' palette hook: palettes now come per comp (`skin.palette`).
    #[serde(default)]
    #[allow(dead_code)]
    bones: Option<serde_json::Value>,
}

struct Comp {
    pos: ID3D11Buffer,
    tex: ID3D11Buffer,
    tex_stride: u32,
    blend: ID3D11Buffer,
    blend_stride: u32,
    ib: ID3D11Buffer,
    ib_fmt: DXGI_FORMAT,
    draw: ID3D11Buffer,
    draw_prev: ID3D11Buffer,
    vcount: u32,
    uv0: (u32, bool),
    skin: Option<SkinI>,
    shapes: Option<ShapesI>,
}
/// A comp's game skin pass: Unity's VS, its stream-output GS, the layout over vb0/vb2, and the bone palette buffer
/// (DYNAMIC, refilled before every skin draw as the game does).
struct SkinI {
    vs: ID3D11VertexShader,
    gs: ID3D11GeometryShader,
    layout: ID3D11InputLayout,
    bones: ID3D11Buffer,
    srv: ID3D11ShaderResourceView,
    palette: Vec<u8>,
}
/// A comp's blendshape pass: the bind-pose position stream, the work buffer the compute shader adds deltas into, the
/// deltas, and the frames to add.
struct ShapesI {
    cs: ID3D11ComputeShader,
    base: ID3D11Buffer,
    work: ID3D11Buffer,
    deltas: ID3D11Buffer,
    deltas_srv: ID3D11ShaderResourceView,
    work_uav: ID3D11UnorderedAccessView,
    dispatch: Vec<(u32, u32, f32)>,
}
struct DrawI {
    comp: usize,
    first: u32,
    count: u32,
    color: bool,
    srv: Vec<(u32, ID3D11ShaderResourceView)>,
    /// The game's VS and PS (made through XXMI's device), bound through XXMI before the host's own go on the real
    /// context.
    game: Option<(ID3D11VertexShader, ID3D11PixelShader)>,
}
struct Scene {
    comps: Vec<Comp>,
    draws: Vec<DrawI>,
    /// texture resource pointer -> scene texture index (a capture names these instead of reading them back)
    table_tex: HashMap<usize, usize>,
    /// The scene's own buffers (by pointer).
    own: std::collections::HashSet<usize>,
    framing: [f32; 16],
    /// Textures made with the game's texels, game shaders bound.
    texels: usize,
    game_shaders: usize,
    /// The blendshape pass's constants (one buffer for every comp, as in the game): {first, count, weight, 0}.
    shape_cb: Option<ID3D11Buffer>,
    /// Comps skinned with the game's shader, and with a blendshape pass.
    game_skins: usize,
    game_shapes: usize,
}

fn read(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

unsafe fn buffer(dev: &ID3D11Device, data: Option<&[u8]>, width: u32, bind: u32) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC { ByteWidth: width, Usage: D3D11_USAGE_DEFAULT, BindFlags: bind, CPUAccessFlags: 0, MiscFlags: 0, StructureByteStride: 0 };
    let init = data.map(|d| D3D11_SUBRESOURCE_DATA { pSysMem: d.as_ptr() as _, SysMemPitch: 0, SysMemSlicePitch: 0 });
    let mut b = None;
    unsafe { dev.CreateBuffer(&desc, init.as_ref().map(|i| i as *const _), Some(&mut b)) }.map_err(|e| format!("CreateBuffer: {e}"))?;
    Ok(b.unwrap())
}

/// Meshes with blendshapes: DYNAMIC + CPU write, created with no data (the game fills them per frame).
unsafe fn dyn_buffer(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, data: &[u8]) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC { ByteWidth: data.len() as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: 1, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, MiscFlags: 0, StructureByteStride: 0 };
    let mut b = None;
    unsafe {
        dev.CreateBuffer(&desc, None, Some(&mut b)).map_err(|e| format!("CreateBuffer dynamic: {e}"))?;
        let b = b.unwrap();
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        ctx.Map(&b, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).map_err(|e| format!("Map: {e}"))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), m.pData as *mut u8, data.len());
        ctx.Unmap(&b, 0);
        Ok(b)
    }
}

/// A buffer with the whole desc given (XXMI hashes all six fields).
unsafe fn buffer_desc(dev: &ID3D11Device, data: Option<&[u8]>, width: u32, usage: D3D11_USAGE, bind: u32, cpu: u32, misc: u32, stride: u32) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC { ByteWidth: width, Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: misc, StructureByteStride: stride };
    let init = data.map(|d| D3D11_SUBRESOURCE_DATA { pSysMem: d.as_ptr() as _, SysMemPitch: 0, SysMemSlicePitch: 0 });
    let mut b = None;
    unsafe { dev.CreateBuffer(&desc, init.as_ref().map(|i| i as *const _), Some(&mut b)) }.map_err(|e| format!("CreateBuffer: {e}"))?;
    b.ok_or_else(|| "CreateBuffer: none".into())
}

/// Writes `data` into a DYNAMIC buffer (Map WRITE_DISCARD), as the game refills its palettes and constants.
unsafe fn refill(ctx: &ID3D11DeviceContext, b: &ID3D11Buffer, data: &[u8]) {
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        if ctx.Map(b, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m)).is_ok() {
            std::ptr::copy_nonoverlapping(data.as_ptr(), m.pData as *mut u8, data.len());
            ctx.Unmap(b, 0);
        }
    }
}

/// Unity's UnityPerDraw constants as the game binds them at vs-cb1 of a character's colour draw (464 bytes, float4
/// rows): object-to-world (0-3), world-to-object (4-7), world transform params (9: w = 1), the previous frame's
/// matrices (20-23, 24-27) and row 28 as the game has it; light probe rows zero. Every matrix identity: the replay's
/// object space is its scene space.
fn unity_per_draw() -> Vec<u8> {
    let mut rows = [[0f32; 4]; 29];
    for m in [0, 4, 20, 24] {
        for i in 0..4 {
            rows[m + i][i] = 1.0;
        }
    }
    rows[9] = [0.0, 0.0, 0.0, 1.0];
    rows[28] = [0.0, 1.0, -0.001, 1.0];
    rows.iter().flatten().flat_map(|v| v.to_le_bytes()).collect()
}

/// The bind pose's palette: every bone identity (rows x, y, z of a float4x3).
fn identity_palette(bones: u32) -> Vec<u8> {
    let rows: [[f32; 4]; 3] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    let mut out = Vec::with_capacity(bones as usize * 48);
    for _ in 0..bones {
        for r in rows {
            for v in r {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

/// Unity's skinning and blendshape shaders of a scene, made through XXMI's device (so it hashes them as the game's)
/// once per file: the VS with the stream-output GS made from its bytecode, the compute shader.
#[derive(Default)]
struct BuiltinShaders {
    skin: HashMap<String, Option<(ID3D11VertexShader, ID3D11GeometryShader, std::rc::Rc<Vec<u8>>)>>,
    cs: HashMap<String, Option<ID3D11ComputeShader>>,
    layouts: HashMap<(String, Option<(u32, u32)>, (u32, u32)), Option<ID3D11InputLayout>>,
}

impl BuiltinShaders {
    unsafe fn skin(&mut self, dev: &ID3D11Device, path: &str, errors: &mut Vec<String>) -> Option<(ID3D11VertexShader, ID3D11GeometryShader, std::rc::Rc<Vec<u8>>)> {
        if !self.skin.contains_key(path) {
            let made = read(path).and_then(|bc| unsafe {
                let mut vs = None;
                dev.CreateVertexShader(&bc, None, Some(&mut vs)).map_err(|e| format!("{path}: {e}"))?;
                let so = [
                    D3D11_SO_DECLARATION_ENTRY { Stream: 0, SemanticName: s!("POSITION"), SemanticIndex: 0, StartComponent: 0, ComponentCount: 3, OutputSlot: 0 },
                    D3D11_SO_DECLARATION_ENTRY { Stream: 0, SemanticName: s!("NORMAL"), SemanticIndex: 0, StartComponent: 0, ComponentCount: 3, OutputSlot: 0 },
                    D3D11_SO_DECLARATION_ENTRY { Stream: 0, SemanticName: s!("TANGENT"), SemanticIndex: 0, StartComponent: 0, ComponentCount: 4, OutputSlot: 0 },
                ];
                let mut gs = None;
                dev.CreateGeometryShaderWithStreamOutput(&bc, Some(&so), Some(&[40]), D3D11_SO_NO_RASTERIZED_STREAM, None, Some(&mut gs)).map_err(|e| format!("{path} stream output: {e}"))?;
                Ok((vs.ok_or("no VS")?, gs.ok_or("no GS")?, std::rc::Rc::new(bc)))
            });
            if let Err(e) = &made {
                errors.push(e.clone());
            }
            self.skin.insert(path.to_string(), made.ok());
        }
        self.skin[path].clone()
    }

    unsafe fn layout(&mut self, dev: &ID3D11Device, path: &str, bc: &[u8], weights: Option<(u32, u32)>, indices: (u32, u32), errors: &mut Vec<String>) -> Option<ID3D11InputLayout> {
        let key = (path.to_string(), weights, indices);
        if !self.layouts.contains_key(&key) {
            let mut d = vec![
                elem(s!("POSITION"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0),
                elem(s!("NORMAL"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 12),
                elem(s!("TANGENT"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 24),
            ];
            if let Some((off, fmt)) = weights {
                d.push(elem(s!("BLENDWEIGHTS"), 0, DXGI_FORMAT(fmt as i32), 2, off));
            }
            d.push(elem(s!("BLENDINDICES"), 0, DXGI_FORMAT(indices.1 as i32), 2, indices.0));
            let mut l = None;
            let r = unsafe { dev.CreateInputLayout(&d, bc, Some(&mut l)) };
            if let Err(e) = &r {
                errors.push(format!("{path} input layout (weights {weights:?}, indices {indices:?}): {e}"));
            }
            self.layouts.insert(key.clone(), r.ok().and(l));
        }
        self.layouts[&key].clone()
    }

    unsafe fn cs(&mut self, dev: &ID3D11Device, path: &str, errors: &mut Vec<String>) -> Option<ID3D11ComputeShader> {
        if !self.cs.contains_key(path) {
            let made = read(path).and_then(|bc| {
                let mut s = None;
                unsafe { dev.CreateComputeShader(&bc, None, Some(&mut s)) }.map_err(|e| format!("{path}: {e}"))?;
                s.ok_or_else(|| format!("{path}: no shader"))
            });
            if let Err(e) = &made {
                errors.push(e.clone());
            }
            self.cs.insert(path.to_string(), made.ok());
        }
        self.cs[path].clone()
    }
}

/// A comp's game skin pass: Unity's VS for its blend layout, and its palette buffer exactly as the game makes it
/// (DYNAMIC, SRV, CPU write, 48 bytes a bone, no data; a float4 buffer view over it).
unsafe fn make_skin(dev: &ID3D11Device, sh: &mut BuiltinShaders, s: &SceneSkin, errors: &mut Vec<String>) -> Option<SkinI> {
    unsafe {
        let (vs, gs, bc) = sh.skin(dev, &s.vs, errors)?;
        let layout = sh.layout(dev, &s.vs, &bc, s.weights, s.indices, errors)?;
        let bones = s.bones.max(1);
        let palette = match &s.palette {
            Some(p) => match read(p) {
                Ok(b) if b.len() == bones as usize * 48 => b,
                Ok(b) => {
                    errors.push(format!("{p}: palette of {} bytes for {bones} bones; bind pose used", b.len()));
                    identity_palette(bones)
                }
                Err(e) => {
                    errors.push(e);
                    identity_palette(bones)
                }
            },
            None => identity_palette(bones),
        };
        let buf = match buffer_desc(dev, None, bones * 48, D3D11_USAGE_DYNAMIC, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_CPU_ACCESS_WRITE.0 as u32, 0, 0) {
            Ok(b) => b,
            Err(e) => {
                errors.push(format!("bone palette: {e}"));
                return None;
            }
        };
        let vd = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D11_BUFFER_SRV { Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 }, Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: bones * 3 } } },
        };
        let mut srv = None;
        if let Err(e) = dev.CreateShaderResourceView(&buf, Some(&vd), Some(&mut srv)) {
            errors.push(format!("bone palette view: {e}"));
            return None;
        }
        Some(SkinI { vs, gs, layout, bones: buf, srv: srv?, palette })
    }
}

/// A comp's blendshape pass, its buffers exactly as the game makes them: the bind-pose stream (DEFAULT VB|SRV|UAV with
/// data), the work buffer (DEFAULT SRV|UAV structured, stride 40, no data) and the deltas (the same, with data).
unsafe fn make_shapes(dev: &ID3D11Device, sh: &mut BuiltinShaders, s: &SceneShapes, pos: &[u8], errors: &mut Vec<String>) -> Option<ShapesI> {
    unsafe {
        let cs = sh.cs(dev, &s.cs, errors)?;
        let deltas = match read(&s.deltas) {
            Ok(d) if !d.is_empty() && d.len() % 40 == 0 => d,
            Ok(d) => {
                errors.push(format!("{}: {} bytes, not 40-byte deltas", s.deltas, d.len()));
                return None;
            }
            Err(e) => {
                errors.push(e);
                return None;
            }
        };
        let made = (|| -> Result<ShapesI, String> {
            let base = buffer_desc(dev, Some(pos), pos.len() as u32, D3D11_USAGE_DEFAULT, 0x89, 0, 0, 0)?;
            let work = buffer_desc(dev, None, pos.len() as u32, D3D11_USAGE_DEFAULT, 0x88, 0, 0x40, 40)?;
            let dbuf = buffer_desc(dev, Some(&deltas), deltas.len() as u32, D3D11_USAGE_DEFAULT, 0x88, 0, 0x40, 40)?;
            let vd = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D11_SRV_DIMENSION_BUFFER,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Buffer: D3D11_BUFFER_SRV { Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 }, Anonymous2: D3D11_BUFFER_SRV_1 { NumElements: (deltas.len() / 40) as u32 } } },
            };
            let mut srv = None;
            dev.CreateShaderResourceView(&dbuf, Some(&vd), Some(&mut srv)).map_err(|e| format!("deltas view: {e}"))?;
            let ud = D3D11_UNORDERED_ACCESS_VIEW_DESC {
                Format: DXGI_FORMAT_UNKNOWN,
                ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
                Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 { Buffer: D3D11_BUFFER_UAV { FirstElement: 0, NumElements: (pos.len() / 40) as u32, Flags: 0 } },
            };
            let mut uav = None;
            dev.CreateUnorderedAccessView(&work, Some(&ud), Some(&mut uav)).map_err(|e| format!("work view: {e}"))?;
            Ok(ShapesI { cs: cs.clone(), base, work, deltas: dbuf, deltas_srv: srv.ok_or("no view")?, work_uav: uav.ok_or("no view")?, dispatch: s.dispatch.clone() })
        })();
        match made {
            Ok(m) => Some(m),
            Err(e) => {
                errors.push(format!("blendshape pass: {e}"));
                None
            }
        }
    }
}

/// The game's texel files, read (and unpacked) once while the scenes that open use them.
type Texels = HashMap<String, std::sync::Arc<Vec<u8>>>;

fn read_texels(cache: &mut Texels, path: &str) -> Result<std::sync::Arc<Vec<u8>>, String> {
    if let Some(b) = cache.get(path) {
        return Ok(b.clone());
    }
    let bytes = read(path)?;
    let bytes = if path.ends_with(".z") {
        use std::io::Read;
        let mut out = Vec::with_capacity(bytes.len() * 3);
        flate2::read::ZlibDecoder::new(&bytes[..]).read_to_end(&mut out).map_err(|e| format!("{path}: {e}"))?;
        out
    } else {
        bytes
    };
    let b = std::sync::Arc::new(bytes);
    cache.insert(path.to_string(), b.clone());
    Ok(b)
}

/// A game texture with its exact desc, as the game creates it: with the game's bytes when the scene has them (from mip
/// 1 at half quality), else no content.
unsafe fn game_texture(dev: &ID3D11Device, t: &SceneTex, texels: &mut Texels) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView), String> {
    let skip = u32::from(t.half && t.mips > 1);
    let (bpb, blk) = fmt_info(t.dxgi);
    let size_of = |m: u32| -> (u32, usize) {
        let (mw, mh) = ((t.width >> m).max(1), (t.height >> m).max(1));
        let (pitch, rows) = if blk == 4 { (mw.div_ceil(4) * bpb, mh.div_ceil(4)) } else { (mw * bpb, mh) };
        (pitch, (pitch * rows) as usize)
    };
    let desc = D3D11_TEXTURE2D_DESC {
        Width: (t.width >> skip).max(1), Height: (t.height >> skip).max(1), MipLevels: t.mips.max(1) - skip, ArraySize: 1, Format: DXGI_FORMAT(t.dxgi as i32),
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: 0,
    };
    let raw = match &t.raw {
        Some(p) if !t.empty => Some(read_texels(texels, p)?),
        _ => None,
    };
    let mut subs = Vec::new();
    if let Some(r) = &raw {
        let mut off = if skip == 1 { size_of(0).1 } else { 0 };
        for m in skip..t.mips.max(1) {
            let (pitch, n) = size_of(m);
            if off + n > r.len() {
                return Err(format!("{}: raw texture cut short at mip {m}", t.name));
            }
            subs.push(D3D11_SUBRESOURCE_DATA { pSysMem: r[off..].as_ptr() as _, SysMemPitch: pitch, SysMemSlicePitch: 0 });
            off += n;
        }
    }
    let mut tex = None;
    unsafe { dev.CreateTexture2D(&desc, if subs.is_empty() { None } else { Some(subs.as_ptr()) }, Some(&mut tex)) }.map_err(|e| format!("CreateTexture2D {}: {e}", t.name))?;
    let tex = tex.unwrap();
    let mut v = None;
    unsafe { dev.CreateShaderResourceView(&tex, None, Some(&mut v)) }.map_err(|e| format!("SRV {}: {e}", t.name))?;
    Ok((tex, v.unwrap()))
}

unsafe fn plain_texture(dev: &ID3D11Device, size: u32) -> ID3D11ShaderResourceView {
    let px = vec![0x80u8; (size * size * 4) as usize];
    let sub = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: size * 4, SysMemSlicePitch: 0 };
    let desc = D3D11_TEXTURE2D_DESC { Width: size, Height: size, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: 0 };
    let mut t = None;
    unsafe {
        dev.CreateTexture2D(&desc, Some(&sub), Some(&mut t)).unwrap();
        let mut v = None;
        dev.CreateShaderResourceView(&t.unwrap(), None, Some(&mut v)).unwrap();
        v.unwrap()
    }
}

/// The game's VS/PS of the scene, made through XXMI's device (it hashes them and runs its ShaderRegex on them, as when
/// the game makes them), once per file.
#[derive(Default)]
struct GameShaders {
    vs: HashMap<String, Option<ID3D11VertexShader>>,
    ps: HashMap<String, Option<ID3D11PixelShader>>,
    errors: Vec<String>,
}

impl GameShaders {
    unsafe fn get(&mut self, dev: &ID3D11Device, vs: &str, ps: &str) -> Option<(ID3D11VertexShader, ID3D11PixelShader)> {
        if !self.vs.contains_key(vs) {
            let v = read(vs).and_then(|b| {
                let mut s = None;
                unsafe { dev.CreateVertexShader(&b, None, Some(&mut s)) }.map_err(|e| format!("{vs}: {e}"))?;
                s.ok_or_else(|| format!("{vs}: no shader"))
            });
            if let Err(e) = &v {
                self.errors.push(e.clone());
            }
            self.vs.insert(vs.to_string(), v.ok());
        }
        if !self.ps.contains_key(ps) {
            let v = read(ps).and_then(|b| {
                let mut s = None;
                unsafe { dev.CreatePixelShader(&b, None, Some(&mut s)) }.map_err(|e| format!("{ps}: {e}"))?;
                s.ok_or_else(|| format!("{ps}: no shader"))
            });
            if let Err(e) = &v {
                self.errors.push(e.clone());
            }
            self.ps.insert(ps.to_string(), v.ok());
        }
        Some((self.vs[vs].clone()?, self.ps[ps].clone()?))
    }
}

unsafe fn load_scene(dev: &ID3D11Device, ctx: &ID3D11DeviceContext, t: &SceneFile, texels: &mut Texels, game_shaders: bool) -> Result<(Scene, Vec<String>), String> {
    let mut comps = Vec::new();
    let mut positions: Vec<Vec<u8>> = Vec::new();
    let mut builtin = BuiltinShaders::default();
    let mut errors = Vec::new();
    for c in &t.comps {
        let pos = read(&c.pos)?;
        let tex = read(&c.tex)?;
        let blend = read(&c.blend)?;
        let ib = read(&c.ib)?;
        unsafe {
            comps.push(Comp {
                pos: if c.dynamic { dyn_buffer(dev, ctx, &pos)? } else { buffer(dev, Some(&pos), pos.len() as u32, 0x89)? },
                tex: buffer(dev, Some(&tex), tex.len() as u32, 0x1)?,
                tex_stride: c.tex_stride,
                blend: buffer(dev, Some(&blend), blend.len() as u32, 0x1)?,
                blend_stride: c.blend_stride,
                ib: buffer(dev, Some(&ib), ib.len() as u32, 0x2)?,
                ib_fmt: if c.ib32 { DXGI_FORMAT_R32_UINT } else { DXGI_FORMAT_R16_UINT },
                draw: buffer(dev, None, pos.len() as u32, 0x19)?,
                draw_prev: buffer(dev, None, pos.len() as u32, 0x19)?,
                vcount: (pos.len() / 40) as u32,
                uv0: c.uv0,
                skin: c.skin.as_ref().and_then(|x| make_skin(dev, &mut builtin, x, &mut errors)),
                // the pass writes the stream the skin pass reads: only for the DYNAMIC one
                shapes: if c.dynamic { c.shapes.as_ref().and_then(|x| make_shapes(dev, &mut builtin, x, &pos, &mut errors)) } else { None },
            });
        }
        let _ = &c.name;
        positions.push(pos);
    }
    let mut views = Vec::new();
    let mut table_tex = HashMap::new();
    // only the files this scene uses stay unpacked
    let mut used: Texels = HashMap::new();
    for (i, tx) in t.textures.iter().enumerate() {
        let (tex, v) = unsafe { game_texture(dev, tx, texels)? };
        if let Some(p) = &tx.raw
            && let Some(b) = texels.get(p)
        {
            used.insert(p.clone(), b.clone());
        }
        table_tex.insert(tex.as_raw() as usize, i);
        views.push(v);
    }
    *texels = used;
    let texel_count = t.textures.iter().filter(|x| x.raw.is_some() || x.empty).count();
    let mut gs = GameShaders::default();
    let draws: Vec<DrawI> = t
        .draws
        .iter()
        .map(|d| {
            let game = match (&d.vs, &d.ps) {
                (Some(vs), Some(ps)) if game_shaders && d.color => unsafe { gs.get(dev, vs, ps) },
                _ => None,
            };
            DrawI { comp: d.comp, first: d.first, count: d.count, color: d.color, srv: d.slots.iter().filter_map(|(s, ti)| views.get(*ti).map(|v| (*s, v.clone()))).collect(), game }
        })
        .collect();
    let game_count = draws.iter().filter(|d| d.game.is_some()).count();
    let shape_cb = if comps.iter().any(|c| c.shapes.is_some()) {
        match unsafe { buffer_desc(dev, None, 16, D3D11_USAGE_DYNAMIC, D3D11_BIND_CONSTANT_BUFFER.0 as u32, D3D11_CPU_ACCESS_WRITE.0 as u32, 0, 0) } {
            Ok(b) => Some(b),
            Err(e) => {
                errors.push(format!("blendshape constants: {e}"));
                None
            }
        }
    } else {
        None
    };
    if shape_cb.is_none() {
        for c in &mut comps {
            c.shapes = None;
        }
    }
    let game_skins = comps.iter().filter(|c| c.skin.is_some()).count();
    let game_shapes = comps.iter().filter(|c| c.shapes.is_some()).count();
    let mut own: std::collections::HashSet<usize> = comps.iter().flat_map(|c: &Comp| [&c.pos, &c.tex, &c.blend, &c.ib, &c.draw, &c.draw_prev]).map(|b| b.as_raw() as usize).collect();
    for c in &comps {
        if let Some(k) = &c.skin {
            own.insert(k.bones.as_raw() as usize);
        }
        if let Some(k) = &c.shapes {
            own.extend([&k.base, &k.work, &k.deltas].map(|b| b.as_raw() as usize));
        }
    }
    if let Some(b) = &shape_cb {
        own.insert(b.as_raw() as usize);
    }
    errors.extend(gs.errors);
    // framed on what is drawn with colour (helper and effect meshes can sit far off)
    let coloured: Vec<Vec<u8>> = positions.into_iter().enumerate().filter(|(i, _)| t.draws.iter().any(|d| d.comp == *i && d.color)).map(|(_, p)| p).collect();
    Ok((Scene { comps, draws, table_tex, own, framing: framing(&coloured), texels: texel_count, game_shaders: game_count, shape_cb, game_skins, game_shapes }, errors))
}

/// A camera for debug pictures, from the scene's own vertices: up = the longest robust extent.
fn framing(pos: &[Vec<u8>]) -> [f32; 16] {
    let mut axes: [Vec<f32>; 3] = [vec![], vec![], vec![]];
    for p in pos {
        for v in p.chunks_exact(40).step_by(3) {
            for (a, ax) in axes.iter_mut().enumerate() {
                ax.push(f32::from_le_bytes(v[a * 4..a * 4 + 4].try_into().unwrap()));
            }
        }
    }
    let (mut lo, mut hi) = ([0f32; 3], [1f32; 3]);
    for a in 0..3 {
        axes[a].sort_by(|x, y| x.total_cmp(y));
        let n = axes[a].len();
        if n > 0 {
            lo[a] = axes[a][n / 100];
            hi[a] = axes[a][(n * 99 / 100).min(n - 1)];
        }
    }
    let up_axis = (0..3).max_by(|&a, &b| (hi[a] - lo[a]).total_cmp(&(hi[b] - lo[b]))).unwrap();
    let mut up = [0f32; 3];
    up[up_axis] = 1.0;
    let mut front = [0f32; 3];
    front[(up_axis + 2) % 3] = -1.0;
    let right = [up[1] * front[2] - up[2] * front[1], up[2] * front[0] - up[0] * front[2], up[0] * front[1] - up[1] * front[0]];
    let center = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
    let ext = (0..3).map(|a| hi[a] - lo[a]).fold(0f32, f32::max).max(1e-3);
    let s = 1.9 / ext;
    [center[0], center[1], center[2], s, right[0], right[1], right[2], 0.0, up[0], up[1], up[2], 0.0, front[0], front[1], front[2], 0.0]
}

const HLSL: &str = r#"
cbuffer Frame : register(b13) { float4 c_center; float4 c_right; float4 c_up; float4 c_front; };
struct SkinIn { float3 pos:POSITION; float3 nrm:NORMAL; float4 tan:TANGENT; float4 bw:BLENDWEIGHTS; uint4 bi:BLENDINDICES; };
struct SkinOut { float3 pos:POSITION; float3 nrm:NORMAL; float4 tan:TANGENT; };
SkinOut vs_skin(SkinIn i) { SkinOut o; o.pos = i.pos + 0.0 * i.bw.xyz; o.nrm = i.nrm; o.tan = i.tan; return o; }
struct CIn { float3 pos:POSITION; float3 nrm:NORMAL; float2 uv:TEXCOORD0; };
struct V2P { float4 p:SV_Position; float2 uv:TEXCOORD0; float3 n:NORMAL; };
V2P vs_color(CIn i) {
  V2P o;
  float3 q = i.pos - c_center.xyz;
  float s = c_center.w;
  o.p = float4(dot(q, c_right.xyz) * s, dot(q, c_up.xyz) * s, 0.5 - dot(q, c_front.xyz) * s * 0.45, 1);
  o.uv = i.uv; o.n = i.nrm; return o;
}
Texture2D t0:register(t0); Texture2D t1:register(t1); Texture2D t2:register(t2); Texture2D t3:register(t3);
Texture2D t4:register(t4); Texture2D t5:register(t5); Texture2D t6:register(t6); Texture2D t7:register(t7); Texture2D t8:register(t8);
SamplerState s0:register(s0);
float4 ps_color(V2P i) : SV_Target {
  float4 d = t3.Sample(s0, i.uv);
  float4 k = t0.SampleLevel(s0, i.uv, 0) + t1.SampleLevel(s0, i.uv, 0) + t2.SampleLevel(s0, i.uv, 0) + t4.SampleLevel(s0, i.uv, 0)
           + t5.SampleLevel(s0, i.uv, 0) + t6.SampleLevel(s0, i.uv, 0) + t7.SampleLevel(s0, i.uv, 0) + t8.SampleLevel(s0, i.uv, 0);
  float l = 0.80 + 0.20 * saturate(dot(normalize(i.n), normalize(-c_front.xyz + 0.3 * c_up.xyz)));
  return float4(d.rgb * l + 0.15 + 1e-6 * k.rgb, 1);
}
"#;

unsafe fn compile(entry: PCSTR, target: PCSTR) -> Vec<u8> {
    let mut code = None;
    let mut err = None;
    let r = unsafe { D3DCompile(HLSL.as_ptr() as _, HLSL.len(), PCSTR::null(), None, None, entry, target, 0, 0, &mut code, Some(&mut err)) };
    if r.is_err() {
        let e = err.unwrap();
        let msg = unsafe { std::slice::from_raw_parts(e.GetBufferPointer() as *const u8, e.GetBufferSize()) };
        panic!("compile: {}", String::from_utf8_lossy(msg));
    }
    let c = code.unwrap();
    unsafe { std::slice::from_raw_parts(c.GetBufferPointer() as *const u8, c.GetBufferSize()).to_vec() }
}

/// The real context, checked (an immediate D3D11 context whose device is not XXMI's), and the host's display shaders
/// made on its device. Bound there they are invisible to XXMI, which keeps seeing the game's VS/PS bound through it.
/// (Never ShaderFixes: 3DMigoto leaves replaced shaders out of ShaderRegex, so ZZMI's and RabbitFX's patches would
/// not attach.)
unsafe fn real_shaders(xxmi_dev: &ID3D11Device, vs_bc: &[u8], ps_bc: &[u8]) -> Result<(ID3D11DeviceContext, ID3D11VertexShader, ID3D11PixelShader), String> {
    unsafe {
        let real = real_context().ok_or("no real context")?;
        if real.GetType() != D3D11_DEVICE_CONTEXT_IMMEDIATE {
            return Err("the real context is not an immediate context".into());
        }
        let rdev = real.GetDevice().map_err(|e| format!("real device: {e}"))?;
        if rdev.as_raw() == xxmi_dev.as_raw() {
            return Err("the context found answers with XXMI's device".into());
        }
        let mut vs = None;
        rdev.CreateVertexShader(vs_bc, None, Some(&mut vs)).map_err(|e| format!("display VS: {e}"))?;
        let mut ps = None;
        rdev.CreatePixelShader(ps_bc, None, Some(&mut ps)).map_err(|e| format!("display PS: {e}"))?;
        Ok((real, vs.ok_or("display VS")?, ps.ok_or("display PS")?))
    }
}

fn elem(name: PCSTR, idx: u32, fmt: DXGI_FORMAT, slot: u32, off: u32) -> D3D11_INPUT_ELEMENT_DESC {
    D3D11_INPUT_ELEMENT_DESC { SemanticName: name, SemanticIndex: idx, Format: fmt, InputSlot: slot, AlignedByteOffset: off, InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA, InstanceDataStepRate: 0 }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

type CreateFn = unsafe extern "system" fn(*mut c_void, D3D_DRIVER_TYPE, HMODULE, u32, *const D3D_FEATURE_LEVEL, u32, u32, *const DXGI_SWAP_CHAIN_DESC, *mut *mut c_void, *mut *mut c_void, *mut D3D_FEATURE_LEVEL, *mut *mut c_void) -> HRESULT;

struct Host {
    t0: Instant,
    sc: IDXGISwapChain,
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    vs_skin: ID3D11VertexShader,
    gs_so: ID3D11GeometryShader,
    vs_color: ID3D11VertexShader,
    vs_color_bc: Vec<u8>,
    ps_color: ID3D11PixelShader,
    skin_layout: ID3D11InputLayout,
    color_layouts: HashMap<(u32, bool), ID3D11InputLayout>,
    dummy: ID3D11ShaderResourceView,
    samp: ID3D11SamplerState,
    rt_tex: ID3D11Texture2D,
    rt_desc: D3D11_TEXTURE2D_DESC,
    rtv: ID3D11RenderTargetView,
    dsv: ID3D11DepthStencilView,
    dss: ID3D11DepthStencilState,
    /// depth test without depth writes, for colourless helper draws (a HairShadow must not hide the face behind it)
    dss_nowrite: ID3D11DepthStencilState,
    rs: ID3D11RasterizerState,
    bs_off: ID3D11BlendState,
    cb: ID3D11Buffer,
    /// Unity's per-draw constants (UnityPerDraw, 464 bytes) at vs-cb1 of every colour draw, for mods that read the
    /// object's matrices there: object space is the scene's (identity matrices), as the bind pose is.
    per_draw: Option<ID3D11Buffer>,
    vp: D3D11_VIEWPORT,
    scene: Option<Scene>,
    frames: u64,
    /// Mod textures read back since the scene opened (XXMI keeps them until its inis are read again).
    known_tex: HashMap<usize, (String, D3D11_TEXTURE2D_DESC)>,
    /// The game's texels of the open scene, unpacked (a reopen of the same agent reads none again).
    texels: Texels,
    /// The real context and the host's own shaders made on the real device: bound there after a draw's game VS/PS
    /// went through XXMI, so the GPU runs them while XXMI sees the game's (None: game shaders are not bound).
    real: Option<(ID3D11DeviceContext, ID3D11VertexShader, ID3D11PixelShader)>,
}

impl Host {
    fn log(&self, s: &str) {
        eprintln!("[{:>6} ms] {s}", self.t0.elapsed().as_millis());
    }

    unsafe fn new(size: u32) -> Result<Host, String> {
        let t0 = Instant::now();
        unsafe {
            let exe_dir = std::env::current_exe().map_err(|e| e.to_string())?.parent().unwrap().to_path_buf();
            // System32's d3d11, the one XXMI passes calls on to (its real context's draws are watched)
            let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let sys_dll: Vec<u16> = format!(r"{sys}\System32\d3d11.dll").encode_utf16().chain([0]).collect();
            let _sys_mod = LoadLibraryW(PCWSTR(sys_dll.as_ptr())).map_err(|e| format!("system d3d11: {e}"))?;
            // every mod starts as it first loads: no `persist` values left from earlier runs
            let _ = std::fs::remove_file(exe_dir.join("d3dx_user.ini"));
            let dll = exe_dir.join("d3d11.dll");
            let wdll: Vec<u16> = dll.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
            let module = LoadLibraryW(PCWSTR(wdll.as_ptr())).map_err(|e| format!("XXMI d3d11.dll ({}): {e}", dll.display()))?;
            if module == _sys_mod {
                return Err("XXMI's d3d11.dll did not load (the system one answered)".into());
            }
            let hooked = patch_iat(module, "USER32.dll", "GetAsyncKeyState", fake_get_async_key_state as *const () as usize);
            if !hooked {
                return Err("could not take XXMI's keyboard input".into());
            }
            let create: CreateFn = std::mem::transmute(GetProcAddress(module, s!("D3D11CreateDeviceAndSwapChain")).ok_or("XXMI has no D3D11CreateDeviceAndSwapChain")?);
            let hinst = GetModuleHandleW(None).map_err(|e| e.to_string())?;
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: w!("HussReplay"), ..Default::default() };
            RegisterClassW(&wc);
            // never shown. 1000 px, not a power of two: XXMI hashes textures sized like the window or depth buffer (or
            // twice or half that) another way, so the game's 256/512/1024/2048 textures must not match it
            let hwnd = CreateWindowExW(Default::default(), w!("HussReplay"), w!("Huss replay"), WS_OVERLAPPEDWINDOW, 0, 0, 1000, 1000, None, None, Some(hinst.into()), None).map_err(|e| e.to_string())?;
            let scd = DXGI_SWAP_CHAIN_DESC {
                BufferDesc: DXGI_MODE_DESC { Width: 1000, Height: 1000, Format: DXGI_FORMAT_R8G8B8A8_UNORM, ..Default::default() },
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2,
                OutputWindow: hwnd, Windowed: TRUE, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, Flags: 0,
            };
            let fl = [D3D_FEATURE_LEVEL_11_0];
            let (mut psc, mut pdev, mut pctx) = (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            let mut got = D3D_FEATURE_LEVEL_11_0;
            create(std::ptr::null_mut(), D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), 0, fl.as_ptr(), 1, D3D11_SDK_VERSION, &scd, &mut psc, &mut pdev, &mut got, &mut pctx).ok().map_err(|e| format!("device through XXMI: {e}"))?;
            let at = hook_real_context(pctx, module)?;
            let sc = IDXGISwapChain::from_raw(psc);
            let dev = ID3D11Device::from_raw(pdev);
            let ctx = ID3D11DeviceContext::from_raw(pctx);
            if at != ORIG_CTX_OFFSET {
                eprintln!("XXMI's real context is at +0x{at:x}, not +0x{ORIG_CTX_OFFSET:x} (its context layout changed): checking it before game shaders use it");
            }

            let vs_skin_bc = compile(s!("vs_skin"), s!("vs_5_0"));
            let vs_color_bc = compile(s!("vs_color"), s!("vs_5_0"));
            let ps_color_bc = compile(s!("ps_color"), s!("ps_5_0"));
            let mut vs_skin = None;
            dev.CreateVertexShader(&vs_skin_bc, None, Some(&mut vs_skin)).map_err(|e| e.to_string())?;
            let so = [
                D3D11_SO_DECLARATION_ENTRY { Stream: 0, SemanticName: s!("POSITION"), SemanticIndex: 0, StartComponent: 0, ComponentCount: 3, OutputSlot: 0 },
                D3D11_SO_DECLARATION_ENTRY { Stream: 0, SemanticName: s!("NORMAL"), SemanticIndex: 0, StartComponent: 0, ComponentCount: 3, OutputSlot: 0 },
                D3D11_SO_DECLARATION_ENTRY { Stream: 0, SemanticName: s!("TANGENT"), SemanticIndex: 0, StartComponent: 0, ComponentCount: 4, OutputSlot: 0 },
            ];
            let mut gs_so = None;
            dev.CreateGeometryShaderWithStreamOutput(&vs_skin_bc, Some(&so), Some(&[40]), D3D11_SO_NO_RASTERIZED_STREAM, None, Some(&mut gs_so)).map_err(|e| e.to_string())?;
            let mut vs_color = None;
            dev.CreateVertexShader(&vs_color_bc, None, Some(&mut vs_color)).map_err(|e| e.to_string())?;
            let mut ps_color = None;
            dev.CreatePixelShader(&ps_color_bc, None, Some(&mut ps_color)).map_err(|e| e.to_string())?;
            let skin_layout_desc = [
                elem(s!("POSITION"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0),
                elem(s!("NORMAL"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 12),
                elem(s!("TANGENT"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 24),
                elem(s!("BLENDWEIGHTS"), 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 2, 0),
                elem(s!("BLENDINDICES"), 0, DXGI_FORMAT_R32G32B32A32_UINT, 2, 16),
            ];
            let mut skin_layout = None;
            dev.CreateInputLayout(&skin_layout_desc, &vs_skin_bc, Some(&mut skin_layout)).map_err(|e| e.to_string())?;
            let dummy = plain_texture(&dev, 4);
            let mut samp = None;
            let sd = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_ANISOTROPIC, MaxAnisotropy: 8, AddressU: D3D11_TEXTURE_ADDRESS_WRAP, AddressV: D3D11_TEXTURE_ADDRESS_WRAP, AddressW: D3D11_TEXTURE_ADDRESS_WRAP, MaxLOD: f32::MAX, ..Default::default() };
            dev.CreateSamplerState(&sd, Some(&mut samp)).map_err(|e| e.to_string())?;
            let rt_desc = D3D11_TEXTURE2D_DESC { Width: size, Height: size, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, CPUAccessFlags: 0, MiscFlags: 0 };
            let mut rt_tex = None;
            dev.CreateTexture2D(&rt_desc, None, Some(&mut rt_tex)).map_err(|e| e.to_string())?;
            let rt_tex = rt_tex.unwrap();
            let mut rtv = None;
            dev.CreateRenderTargetView(&rt_tex, None, Some(&mut rtv)).map_err(|e| e.to_string())?;
            let ds_desc = D3D11_TEXTURE2D_DESC { Format: DXGI_FORMAT_D32_FLOAT, BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32, ..rt_desc };
            let mut ds_tex = None;
            dev.CreateTexture2D(&ds_desc, None, Some(&mut ds_tex)).map_err(|e| e.to_string())?;
            let mut dsv = None;
            dev.CreateDepthStencilView(&ds_tex.unwrap(), None, Some(&mut dsv)).map_err(|e| e.to_string())?;
            let mut dss = None;
            let dsd = D3D11_DEPTH_STENCIL_DESC { DepthEnable: TRUE, DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ALL, DepthFunc: D3D11_COMPARISON_LESS, ..Default::default() };
            dev.CreateDepthStencilState(&dsd, Some(&mut dss)).map_err(|e| e.to_string())?;
            let mut dss_nowrite = None;
            let dsd = D3D11_DEPTH_STENCIL_DESC { DepthWriteMask: D3D11_DEPTH_WRITE_MASK_ZERO, ..dsd };
            dev.CreateDepthStencilState(&dsd, Some(&mut dss_nowrite)).map_err(|e| e.to_string())?;
            let mut rs = None;
            let rsd = D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: TRUE, ..Default::default() };
            dev.CreateRasterizerState(&rsd, Some(&mut rs)).map_err(|e| e.to_string())?;
            // materials of no colour family (shadow helpers like HairShadow) draw without colour writes
            let mut bs_off = None;
            let mut bd = D3D11_BLEND_DESC::default();
            bd.RenderTarget[0].RenderTargetWriteMask = 0;
            dev.CreateBlendState(&bd, Some(&mut bs_off)).map_err(|e| e.to_string())?;
            let cbd = D3D11_BUFFER_DESC { ByteWidth: 64, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            let mut cb = None;
            dev.CreateBuffer(&cbd, None, Some(&mut cb)).map_err(|e| e.to_string())?;
            let per_draw = buffer_desc(&dev, Some(&unity_per_draw()), 464, D3D11_USAGE_DYNAMIC, D3D11_BIND_CONSTANT_BUFFER.0 as u32, D3D11_CPU_ACCESS_WRITE.0 as u32, 0, 0).ok();
            let vp = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: size as f32, Height: size as f32, MinDepth: 0.0, MaxDepth: 1.0 };
            let real = match real_shaders(&dev, &vs_color_bc, &ps_color_bc) {
                Ok(r) => Some(r),
                Err(e) => {
                    eprintln!("game shaders off: {e}");
                    None
                }
            };
            let h = Host {
                t0, sc, dev, ctx, vs_skin: vs_skin.unwrap(), gs_so: gs_so.unwrap(), vs_color: vs_color.unwrap(), vs_color_bc, ps_color: ps_color.unwrap(),
                skin_layout: skin_layout.unwrap(), color_layouts: HashMap::new(), dummy, samp: samp.unwrap(), rt_tex, rt_desc, rtv: rtv.unwrap(),
                dsv: dsv.unwrap(), dss: dss.unwrap(), dss_nowrite: dss_nowrite.unwrap(), rs: rs.unwrap(), bs_off: bs_off.unwrap(), cb: cb.unwrap(), per_draw, vp, scene: None, frames: 0, known_tex: HashMap::new(),
                texels: HashMap::new(), real,
            };
            h.log(&format!("XXMI loaded, device created through it; real context at +0x{at:x}, game shaders {}", if h.real.is_some() { "on" } else { "off" }));
            Ok(h)
        }
    }

    fn color_layout(&mut self, uv0: (u32, bool)) -> Result<ID3D11InputLayout, String> {
        if let Some(l) = self.color_layouts.get(&uv0) {
            return Ok(l.clone());
        }
        let d = [
            elem(s!("POSITION"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 0),
            elem(s!("NORMAL"), 0, DXGI_FORMAT_R32G32B32_FLOAT, 0, 12),
            elem(s!("TEXCOORD"), 0, if uv0.1 { DXGI_FORMAT_R16G16_FLOAT } else { DXGI_FORMAT_R32G32_FLOAT }, 1, uv0.0),
        ];
        let mut l = None;
        unsafe { self.dev.CreateInputLayout(&d, &self.vs_color_bc, Some(&mut l)) }.map_err(|e| e.to_string())?;
        let l = l.unwrap();
        self.color_layouts.insert(uv0, l.clone());
        Ok(l)
    }

    /// One frame: the scene's draws (the skinning pass, then the colour draws), then Present with `keys` held.
    unsafe fn frame(&mut self, keys: &[u8]) -> Result<(), String> {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let layouts: Vec<Option<ID3D11InputLayout>> = match &self.scene {
                Some(sc) => sc.draws.iter().map(|d| sc.comps.get(d.comp).map(|c| c.uv0)).collect::<Vec<_>>().into_iter().map(|u| u.and_then(|u| self.color_layout(u).ok())).collect(),
                None => Vec::new(),
            };
            if let Some(sc) = self.scene.as_ref() {
                let ctx = &self.ctx;
                ctx.UpdateSubresource(&self.cb, 0, None, sc.framing.as_ptr() as _, 0, 0);
                ctx.ClearRenderTargetView(&self.rtv, &[0.06, 0.06, 0.07, 1.0]);
                ctx.ClearDepthStencilView(&self.dsv, D3D11_CLEAR_DEPTH.0 as u32, 1.0, 0);
                // the skinning pass: one stream-output Draw per component, as the game does: its palette refilled,
                // its blendshapes added into the stream it reads, then Unity's skinning VS (or the helper's own)
                for c in &sc.comps {
                    if let Some(k) = &c.skin {
                        refill(ctx, &k.bones, &k.palette);
                    }
                    if let (Some(k), Some(cb)) = (&c.shapes, &sc.shape_cb) {
                        ctx.CopyResource(&k.work, &k.base);
                        for &(first, count, weight) in &k.dispatch {
                            let mut consts = [0u8; 16];
                            consts[0..4].copy_from_slice(&first.to_le_bytes());
                            consts[4..8].copy_from_slice(&count.to_le_bytes());
                            consts[8..12].copy_from_slice(&weight.to_le_bytes());
                            refill(ctx, cb, &consts);
                            ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
                            ctx.CSSetShaderResources(0, Some(&[Some(k.deltas_srv.clone())]));
                            ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(k.work_uav.clone())), None);
                            ctx.CSSetShader(&k.cs, None);
                            ctx.Dispatch(count.div_ceil(64), 1, 1);
                        }
                        let no_uav: Option<ID3D11UnorderedAccessView> = None;
                        ctx.CSSetUnorderedAccessViews(0, 1, Some(&no_uav), None);
                        ctx.CSSetShaderResources(0, Some(&[None]));
                        ctx.CSSetShader(None, None);
                        ctx.CopyResource(&c.pos, &k.work);
                    }
                    ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_POINTLIST);
                    let vbs = [Some(c.pos.clone()), Some(c.tex.clone()), Some(c.blend.clone())];
                    let strides = [40u32, c.tex_stride, c.blend_stride];
                    ctx.IASetVertexBuffers(0, 3, Some(vbs.as_ptr()), Some(strides.as_ptr()), Some([0u32; 3].as_ptr()));
                    match &c.skin {
                        Some(k) => {
                            ctx.IASetInputLayout(&k.layout);
                            ctx.VSSetShader(&k.vs, None);
                            ctx.VSSetShaderResources(0, Some(&[Some(k.srv.clone())]));
                            ctx.GSSetShader(&k.gs, None);
                        }
                        None => {
                            ctx.IASetInputLayout(&self.skin_layout);
                            ctx.VSSetShader(&self.vs_skin, None);
                            ctx.GSSetShader(&self.gs_so, None);
                        }
                    }
                    ctx.PSSetShader(None, None);
                    ctx.SOSetTargets(1, Some([Some(c.draw.clone())].as_ptr()), Some([0u32].as_ptr()));
                    CURRENT.with(|x| x.set(SKIN_PASS));
                    ctx.Draw(c.vcount, 0);
                    CURRENT.with(|x| x.set(-1));
                    let none: [Option<ID3D11Buffer>; 1] = [None];
                    ctx.SOSetTargets(1, Some(none.as_ptr()), Some([0u32].as_ptr()));
                    ctx.GSSetShader(None, None);
                    if c.skin.is_some() {
                        ctx.VSSetShaderResources(0, Some(&[None]));
                    }
                }
                // the colour draws, one per submesh, the material's textures in the family's slots
                for (di, d) in sc.draws.iter().enumerate() {
                    let Some(c) = sc.comps.get(d.comp) else { continue };
                    ctx.IASetInputLayout(layouts[di].as_ref());
                    ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                    let vbs = [Some(c.draw.clone()), Some(c.tex.clone()), Some(c.blend.clone()), Some(c.draw_prev.clone())];
                    let strides = [40u32, c.tex_stride, c.blend_stride, 40];
                    ctx.IASetVertexBuffers(0, 4, Some(vbs.as_ptr()), Some(strides.as_ptr()), Some([0u32; 4].as_ptr()));
                    ctx.IASetIndexBuffer(&c.ib, c.ib_fmt, 0);
                    match (&d.game, &self.real) {
                        // XXMI sees the game's VS/PS (its ShaderOverride, ShaderRegex and `ps ==` filters act on
                        // them); the GPU runs the host's, set on the real context behind XXMI
                        (Some((gvs, gps)), Some((rc, dvs, dps))) => {
                            ctx.VSSetShader(gvs, None);
                            ctx.PSSetShader(gps, None);
                            rc.VSSetShader(dvs, None);
                            rc.PSSetShader(dps, None);
                        }
                        _ => {
                            ctx.VSSetShader(&self.vs_color, None);
                            ctx.PSSetShader(&self.ps_color, None);
                        }
                    }
                    ctx.VSSetConstantBuffers(13, Some(&[Some(self.cb.clone())]));
                    ctx.PSSetConstantBuffers(13, Some(&[Some(self.cb.clone())]));
                    if let Some(pd) = &self.per_draw {
                        ctx.VSSetConstantBuffers(1, Some(&[Some(pd.clone())]));
                    }
                    ctx.PSSetSamplers(0, Some(&[Some(self.samp.clone())]));
                    ctx.RSSetState(&self.rs);
                    ctx.RSSetViewports(Some(&[self.vp]));
                    ctx.OMSetDepthStencilState(if d.color { &self.dss } else { &self.dss_nowrite }, 0);
                    ctx.OMSetBlendState(if d.color { None } else { Some(&self.bs_off) }, None, 0xffffffff);
                    ctx.OMSetRenderTargets(Some(&[Some(self.rtv.clone())]), &self.dsv);
                    let mut srvs: [Option<ID3D11ShaderResourceView>; 9] = [Some(self.dummy.clone()), None, Some(self.dummy.clone()), Some(self.dummy.clone()), Some(self.dummy.clone()), Some(self.dummy.clone()), Some(self.dummy.clone()), Some(self.dummy.clone()), Some(self.dummy.clone())];
                    for (slot, v) in &d.srv {
                        srvs[*slot as usize] = Some(v.clone());
                    }
                    ctx.PSSetShaderResources(0, Some(&srvs));
                    CURRENT.with(|x| x.set(di as i32));
                    ctx.DrawIndexed(d.count, d.first, 0);
                    CURRENT.with(|x| x.set(-1));
                    ctx.OMSetRenderTargets(None, None);
                }
                for c in &sc.comps {
                    ctx.CopyResource(&c.draw_prev, &c.draw);
                }
            }
            FAKE_KEYS.store(keys.iter().take(8).enumerate().fold(0u64, |a, (i, k)| a | ((*k as u64) << (i * 8))), Ordering::SeqCst);
            let r = self.sc.Present(0, DXGI_PRESENT(0));
            FAKE_KEYS.store(0, Ordering::SeqCst);
            self.frames += 1;
            if r.is_err() && r != DXGI_STATUS_OCCLUDED {
                return Err(format!("Present: {r:?}"));
            }
            Ok(())
        }
    }

    unsafe fn open(&mut self, scene: &str, reload: bool) -> Result<serde_json::Value, String> {
        let t = Instant::now();
        self.scene = None;
        self.known_tex.clear();
        let text = std::fs::read(scene).map_err(|e| format!("{scene}: {e}"))?;
        let sf: SceneFile = serde_json::from_slice(&text).map_err(|e| format!("scene: {e}"))?;
        let t_reload;
        unsafe {
            // XXMI reads its inis at the first Present, and again on its reload key: the game's buffers are made after
            // that, so overrides applied when a resource is created (VertexLimitRaise) see them, as in game
            if self.frames == 0 {
                self.frame(&[])?;
            } else if reload {
                // ctrl alt F10: wipe_user_config, a reload that first forgets the `persist` values the last mod's keys
                // saved (a plain F10 would save them and read them back)
                self.frame(&[0x11, 0x12, 0x79])?;
                self.frame(&[])?;
            }
            t_reload = t.elapsed().as_millis();
            let (scene, errors) = load_scene(&self.dev, &self.ctx, &sf, &mut self.texels, self.real.is_some())?;
            for e in &errors {
                self.log(&format!("game shader: {e}"));
            }
            self.scene = Some(scene);
            for _ in 0..2 {
                self.frame(&[])?;
            }
        }
        let notes: Vec<&str> = Vec::new();
        let (texels, game_shaders, game_skins, game_shapes) = self.scene.as_ref().map_or((0, 0, 0, 0), |s| (s.texels, s.game_shaders, s.game_skins, s.game_shapes));
        self.log(&format!(
            "opened {scene} ({} comps, {} draws, {} textures, {texels} with the game's texels, {game_shaders} draws with game shaders, {game_skins} comps with the game's skinning, {game_shapes} with blendshapes) in {} ms",
            sf.comps.len(),
            sf.draws.len(),
            sf.textures.len(),
            t.elapsed().as_millis()
        ));
        Ok(serde_json::json!({ "ms": t.elapsed().as_millis() as u64, "reload_ms": t_reload as u64, "notes": notes, "texels": texels, "game_shaders": game_shaders, "game_skins": game_skins, "game_shapes": game_shapes }))
    }

    unsafe fn keys(&mut self, presses: &[Vec<u8>]) -> Result<serde_json::Value, String> {
        let t = Instant::now();
        unsafe {
            for p in presses {
                self.frame(p)?;
                self.frame(&[])?;
            }
            self.frame(&[])?;
        }
        Ok(serde_json::json!({ "ms": t.elapsed().as_millis() as u64 }))
    }

    unsafe fn capture(&mut self, out: &str, tex_dir: &str) -> Result<serde_json::Value, String> {
        let t = Instant::now();
        let table_tex = self.scene.as_ref().ok_or("no scene open")?.table_tex.clone();
        let scene_bufs = self.scene.as_ref().map(|s| s.own.clone()).unwrap_or_default();
        let _ = std::fs::remove_dir_all(out);
        let before = REAL_DRAWS.load(Ordering::Relaxed);
        CAP.with(|c| {
            *c.borrow_mut() = Some(Capture {
                out: out.into(), draws: Vec::new(), buffers: Vec::new(), buf_ix: HashMap::new(), textures: Vec::new(), tex_ix: HashMap::new(), table_tex, scene_bufs, dummy: unsafe { self.dummy.GetResource() }.map(|r| r.as_raw() as usize).unwrap_or(0),
                tex_dir: if tex_dir.is_empty() { std::path::Path::new(out).join("tex") } else { tex_dir.into() }, known: std::mem::take(&mut self.known_tex),
                pending_buf: Vec::new(), pending_tex: Vec::new(), errors: Vec::new(), skinned: HashMap::new(),
            })
        });
        let r = unsafe { self.frame(&[]) };
        let mut cap = CAP.with(|c| c.borrow_mut().take()).unwrap();
        if let Err(e) = r {
            self.known_tex = cap.known;
            return Err(e);
        }
        if REAL_DRAWS.load(Ordering::Relaxed) == before {
            self.known_tex = cap.known;
            return Err("the draw hook saw no draws (the real context's vtable is not the one patched)".into());
        }
        let got = unsafe { cap.finish(&self.ctx) };
        self.known_tex = std::mem::take(&mut cap.known);
        let mut v = got?;
        v["ms"] = (t.elapsed().as_millis() as u64).into();
        Ok(v)
    }

    unsafe fn shot(&mut self, out: &str) -> Result<serde_json::Value, String> {
        unsafe {
            self.frame(&[])?;
            let mut sdesc = self.rt_desc;
            sdesc.Usage = D3D11_USAGE_STAGING;
            sdesc.BindFlags = 0;
            sdesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            let mut st = None;
            self.dev.CreateTexture2D(&sdesc, None, Some(&mut st)).map_err(|e| e.to_string())?;
            let st = st.unwrap();
            self.ctx.CopyResource(&st, &self.rt_tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).map_err(|e| e.to_string())?;
            let (w, h) = (self.rt_desc.Width, self.rt_desc.Height);
            let mut px = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                px.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize), (w * 4) as usize));
            }
            self.ctx.Unmap(&st, 0);
            let f = std::fs::File::create(out).map_err(|e| format!("{out}: {e}"))?;
            let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().and_then(|mut wr| wr.write_image_data(&px)).map_err(|e| e.to_string())?;
        }
        Ok(serde_json::json!({}))
    }
}

#[derive(Deserialize)]
struct Request {
    op: String,
    #[serde(default)]
    scene: String,
    #[serde(default)]
    reload: bool,
    #[serde(default)]
    presses: Vec<Vec<u8>>,
    #[serde(default)]
    out: String,
    #[serde(default)]
    tex_dir: String,
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    let size = args.iter().position(|a| a == "--size").and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(1000);
    let stdout = std::io::stdout();
    let reply = |v: serde_json::Value| {
        let mut o = stdout.lock();
        let _ = writeln!(o, "{v}");
        let _ = o.flush();
    };
    let mut host = match unsafe { Host::new(size) } {
        Ok(h) => h,
        Err(e) => {
            reply(serde_json::json!({ "ok": false, "error": e, "fatal": true }));
            std::process::exit(2);
        }
    };
    reply(serde_json::json!({ "ok": true, "ready": true, "ms": host.t0.elapsed().as_millis() as u64 }));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let req: Request = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                reply(serde_json::json!({ "ok": false, "error": format!("bad request: {e}") }));
                continue;
            }
        };
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            match req.op.as_str() {
                "open" => host.open(&req.scene, req.reload),
                "keys" => host.keys(&req.presses),
                "capture" => host.capture(&req.out, &req.tex_dir),
                "shot" => host.shot(&req.out),
                "quit" => std::process::exit(0),
                other => Err(format!("unknown op {other}")),
            }
        }));
        match r {
            Ok(Ok(mut v)) => {
                v["ok"] = true.into();
                reply(v)
            }
            Ok(Err(e)) => reply(serde_json::json!({ "ok": false, "error": e })),
            Err(_) => {
                reply(serde_json::json!({ "ok": false, "error": "the replay helper stopped unexpectedly", "fatal": true }));
                std::process::exit(3);
            }
        }
    }
}
