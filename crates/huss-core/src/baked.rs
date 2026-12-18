//! A Deadlock map's own baked light, ready for the renderer (1.2.7 bakedlight.js loadBakedLight / loadReflections /
//! loadSky, decoded in the backend). Every matrix is column-major. Game units are inches in the game's axes; the map
//! file's axes are (game y, game z, game x) in metres; the scene is the map file scaled by 75 (Deadlock heroes' units).

/// Texel format of a [`BakedTex`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum BakedFormat {
    /// RGBA half floats.
    #[default]
    Rgba16F = 0,
    /// RGBA8 data (not colour).
    Rgba8 = 1,
    /// Shared-exponent RGB (non-negative HDR, 4 bytes).
    Rgb9e5 = 2,
}

impl BakedFormat {
    pub fn bytes(self) -> usize {
        match self {
            BakedFormat::Rgba16F => 8,
            _ => 4,
        }
    }
}

/// A 2D (depth 1) or 3D texture; `levels` mip levels of a 2D texture follow each other in `data`.
#[derive(Debug, Clone, Default)]
pub struct BakedTex {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub levels: u32,
    pub format: BakedFormat,
    pub data: Vec<u8>,
}

/// A probe volume's sampling data (SceneLightProbe.CalculateGpuProbeData), in game units.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProbeVolume {
    /// Game point -> 0..1 across the volume's box.
    pub to_local: [f32; 16],
    pub scale: [f32; 4],
    pub offset: [f32; 4],
    pub border_min: [f32; 4],
    pub border_max: [f32; 4],
    pub inv_edge: [f32; 4],
    pub extend: [f32; 4],
}

/// The map's sky light (the moon): toward it in game axes, its colour (linear, scaled) and its shadow channel.
#[derive(Debug, Clone, Copy, Default)]
pub struct Moon {
    pub to_light: [f32; 3],
    pub color: [f32; 3],
    pub channel: [f32; 4],
}

/// A live light (not in the lightmaps): game position, range, linear colour.
#[derive(Debug, Clone, Copy, Default)]
pub struct PointLight {
    pub pos: [f32; 3],
    pub range: f32,
    pub color: [f32; 3],
}

/// Box-projected reflections from the cubemap of the volume around the shot (as a panorama in `Baked::env`).
#[derive(Debug, Clone, Copy, Default)]
pub struct Reflection {
    pub to_local: [f32; 16],
    pub to_world: [f32; 16],
    pub box_min: [f32; 3],
    pub box_max: [f32; 3],
    /// The cubemap's irradiance as a linear function of the normal (L1 xyz, L0 w).
    pub sh: [f32; 4],
    pub last_mip: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Baked {
    /// Lightmaps: irradiance L0 (dc), its direction (lum), the stationary lights' shadows.
    pub dc: Option<BakedTex>,
    pub lum: Option<BakedTex>,
    pub shadows: Option<BakedTex>,
    /// dc's rows run bottom-up compared with lum (EXR vs PNG): flip its V.
    pub flip_dc: bool,
    /// The probe grid (RGBA half, W x H x 6*layers) and its shadows (RGBA8, W x H x layers).
    pub probes: Option<BakedTex>,
    pub probe_shadows: Option<BakedTex>,
    pub volumes: Vec<ProbeVolume>,
    pub gain: f32,
    pub moon: Option<Moon>,
    pub lights: Vec<PointLight>,
    pub reflection: Option<Reflection>,
    /// Reflection panorama (RGBA half with mips).
    pub env: Option<BakedTex>,
    /// The map's sky panorama (RGBA half) and its tint * brightness (linear).
    pub sky: Option<BakedTex>,
    pub sky_scale: [f32; 3],
    /// Scene units per map file unit (75).
    pub scale: f32,
    /// The spot (game x, y) the reflections, lamps and pickups were picked around (format 2).
    pub near: [f32; 2],
}

const MAGIC: &[u8; 4] = b"HUSB";
/// 2 adds `near` at the end (version 1 data still reads).
pub const VERSION: u32 = 2;

fn put_u32(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_le_bytes());
}
fn put_fs(b: &mut Vec<u8>, v: &[f32]) {
    for x in v {
        b.extend_from_slice(&x.to_le_bytes());
    }
}
fn put_tex(b: &mut Vec<u8>, t: &Option<BakedTex>) {
    match t {
        None => b.push(0),
        Some(t) => {
            b.push(1);
            for v in [t.width, t.height, t.depth, t.levels] {
                put_u32(b, v);
            }
            b.push(t.format as u8);
            put_u32(b, t.data.len() as u32);
            b.extend_from_slice(&t.data);
        }
    }
}

/// Packs the baked light into one buffer ("HUSB", little-endian).
pub fn pack_baked(k: &Baked) -> Vec<u8> {
    let size: usize = [&k.dc, &k.lum, &k.shadows, &k.probes, &k.probe_shadows, &k.env, &k.sky].iter().map(|t| t.as_ref().map_or(0, |t| t.data.len())).sum();
    let mut b = Vec::with_capacity(size + 16384);
    b.extend_from_slice(MAGIC);
    put_u32(&mut b, VERSION);
    for t in [&k.dc, &k.lum, &k.shadows, &k.probes, &k.probe_shadows, &k.env, &k.sky] {
        put_tex(&mut b, t);
    }
    b.push(k.flip_dc as u8);
    put_fs(&mut b, &[k.gain, k.scale]);
    put_fs(&mut b, &k.sky_scale);
    put_u32(&mut b, k.volumes.len() as u32);
    for v in &k.volumes {
        put_fs(&mut b, &v.to_local);
        for a in [v.scale, v.offset, v.border_min, v.border_max, v.inv_edge, v.extend] {
            put_fs(&mut b, &a);
        }
    }
    match &k.moon {
        None => b.push(0),
        Some(m) => {
            b.push(1);
            put_fs(&mut b, &m.to_light);
            put_fs(&mut b, &m.color);
            put_fs(&mut b, &m.channel);
        }
    }
    put_u32(&mut b, k.lights.len() as u32);
    for l in &k.lights {
        put_fs(&mut b, &l.pos);
        put_fs(&mut b, &[l.range]);
        put_fs(&mut b, &l.color);
    }
    match &k.reflection {
        None => b.push(0),
        Some(r) => {
            b.push(1);
            put_fs(&mut b, &r.to_local);
            put_fs(&mut b, &r.to_world);
            put_fs(&mut b, &r.box_min);
            put_fs(&mut b, &r.box_max);
            put_fs(&mut b, &r.sh);
            put_fs(&mut b, &[r.last_mip]);
        }
    }
    put_fs(&mut b, &k.near);
    b
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let s = self.b.get(self.p..self.p.checked_add(n).ok_or("bad length")?).ok_or("baked light data is cut short")?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f<const N: usize>(&mut self) -> Result<[f32; N], String> {
        let mut out = [0.0; N];
        for o in &mut out {
            *o = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
        }
        Ok(out)
    }
    fn tex(&mut self) -> Result<Option<BakedTex>, String> {
        if self.u8()? == 0 {
            return Ok(None);
        }
        let (width, height, depth, levels) = (self.u32()?, self.u32()?, self.u32()?, self.u32()?);
        let format = match self.u8()? {
            1 => BakedFormat::Rgba8,
            2 => BakedFormat::Rgb9e5,
            _ => BakedFormat::Rgba16F,
        };
        let n = self.u32()? as usize;
        Ok(Some(BakedTex { width, height, depth, levels, format, data: self.take(n)?.to_vec() }))
    }
}

pub fn unpack_baked(b: &[u8]) -> Result<Baked, String> {
    let mut r = R { b, p: 0 };
    if r.take(4)? != MAGIC {
        return Err("not Huss baked light data".into());
    }
    let v = r.u32()?;
    if v != 1 && v != VERSION {
        return Err(format!("baked light data version {v}, expected {VERSION}"));
    }
    let mut k = Baked { dc: r.tex()?, lum: r.tex()?, shadows: r.tex()?, probes: r.tex()?, probe_shadows: r.tex()?, env: r.tex()?, sky: r.tex()?, ..Default::default() };
    k.flip_dc = r.u8()? != 0;
    [k.gain, k.scale] = r.f()?;
    k.sky_scale = r.f()?;
    for _ in 0..r.u32()? {
        k.volumes.push(ProbeVolume { to_local: r.f()?, scale: r.f()?, offset: r.f()?, border_min: r.f()?, border_max: r.f()?, inv_edge: r.f()?, extend: r.f()? });
    }
    if r.u8()? != 0 {
        k.moon = Some(Moon { to_light: r.f()?, color: r.f()?, channel: r.f()? });
    }
    for _ in 0..r.u32()? {
        let pos = r.f()?;
        let [range] = r.f()?;
        k.lights.push(PointLight { pos, range, color: r.f()? });
    }
    if r.u8()? != 0 {
        let to_local = r.f()?;
        let to_world = r.f()?;
        let box_min = r.f()?;
        let box_max = r.f()?;
        let sh = r.f()?;
        let [last_mip] = r.f()?;
        k.reflection = Some(Reflection { to_local, to_world, box_min, box_max, sh, last_mip });
    }
    if v >= 2 {
        k.near = r.f()?;
    }
    Ok(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let k = Baked {
            dc: Some(BakedTex { width: 2, height: 1, depth: 1, levels: 1, format: BakedFormat::Rgb9e5, data: vec![1; 8] }),
            flip_dc: true,
            gain: std::f32::consts::PI,
            scale: 75.0,
            volumes: vec![ProbeVolume { scale: [1.0, 2.0, 3.0, 0.0], ..Default::default() }],
            moon: Some(Moon { to_light: [0.0, 0.0, 1.0], color: [1.0, 2.0, 3.0], channel: [0.0, 1.0, 0.0, 0.0] }),
            lights: vec![PointLight { pos: [1.0, 2.0, 3.0], range: 256.0, color: [1.0; 3] }],
            ..Default::default()
        };
        let back = unpack_baked(&pack_baked(&k)).unwrap();
        assert_eq!(back.dc.unwrap().format, BakedFormat::Rgb9e5);
        assert!(back.flip_dc && back.lum.is_none());
        assert_eq!(back.volumes[0].scale, [1.0, 2.0, 3.0, 0.0]);
        assert_eq!(back.moon.unwrap().color, [1.0, 2.0, 3.0]);
        assert_eq!(back.lights[0].range, 256.0);
        assert_eq!(back.scale, 75.0);
    }
}
