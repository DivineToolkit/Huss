//! Where the character stands on a map: vertical rays through the map's own triangles (env.js hitsAt,
//! probeGround, findSpot), the map's usual floor height and its top view.

/// One range of a mesh's triangles and whether it looks walkable.
#[derive(Debug, Clone)]
pub struct GroundSub {
    pub start: u32,
    pub end: u32,
    pub walkable: bool,
}

/// A mesh's triangles at their place in the map (world space before the character's placement).
#[derive(Debug, Clone, Default)]
pub struct GroundMesh {
    pub pos: Vec<[f32; 3]>,
    pub idx: Vec<u32>,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub subs: Vec<GroundSub>,
}

/// env.js mapView: the busy middle of the map seen from above.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapView {
    pub cx: f32,
    pub cz: f32,
    pub span: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub y: f32,
    pub walkable: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Ground {
    pub meshes: Vec<GroundMesh>,
    pub typical_y: f32,
    pub view: Option<MapView>,
    /// minX, maxX, minZ, maxZ
    pub bounds: Option<[f32; 4]>,
    /// What the minimap shows, once it is drawn (topview.rs); `view` until then.
    pub top: Option<MapView>,
}

/// Is a material name a surface to stand on (env.js / game.rs)?
pub fn walkable_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["ground", "terrain", "floor", "lane", "road", "path", "river", "bridge", "platform"]
        .iter()
        .any(|w| n.contains(w))
}

impl Ground {
    pub fn bounds_of(meshes: &[GroundMesh]) -> Option<[f32; 4]> {
        if meshes.is_empty() {
            return None;
        }
        let mut b = [f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY];
        for m in meshes {
            b[0] = b[0].min(m.min[0]);
            b[1] = b[1].max(m.max[0]);
            b[2] = b[2].min(m.min[2]);
            b[3] = b[3].max(m.max[2]);
        }
        Some(b)
    }

    /// Every surface straight above or below a spot (env.js hitsAt).
    pub fn hits_at(&self, x: f32, z: f32) -> Vec<Hit> {
        let mut out = Vec::new();
        for m in &self.meshes {
            if x < m.min[0] || x > m.max[0] || z < m.min[2] || z > m.max[2] {
                continue;
            }
            let p = &m.pos;
            for sub in &m.subs {
                let mut i = sub.start as usize;
                while i + 2 < sub.end as usize {
                    let (a, b, c) = (p[m.idx[i] as usize], p[m.idx[i + 1] as usize], p[m.idx[i + 2] as usize]);
                    i += 3;
                    let (ax, az, bx, bz, cx, cz) = (a[0], a[2], b[0], b[2], c[0], c[2]);
                    if (x < ax && x < bx && x < cx) || (x > ax && x > bx && x > cx) || (z < az && z < bz && z < cz) || (z > az && z > bz && z > cz) {
                        continue;
                    }
                    // in f64 like the JS (the map spans ~15000 units)
                    let (ax, az, bx, bz, cx, cz, xx, zz) = (ax as f64, az as f64, bx as f64, bz as f64, cx as f64, cz as f64, x as f64, z as f64);
                    let d = (bz - cz) * (ax - cx) + (cx - bx) * (az - cz);
                    if d.abs() < 1e-9 {
                        continue;
                    }
                    let u = ((bz - cz) * (xx - cx) + (cx - bx) * (zz - cz)) / d;
                    let w = ((cz - az) * (xx - cx) + (ax - cx) * (zz - cz)) / d;
                    if u < 0.0 || w < 0.0 || u + w > 1.0 {
                        continue;
                    }
                    let y = u * a[1] as f64 + w * b[1] as f64 + (1.0 - u - w) * c[1] as f64;
                    out.push(Hit { y: y as f32, walkable: sub.walkable });
                }
            }
        }
        out
    }

    /// What to stand on: the highest floor, or else the surface nearest the map's usual height.
    pub fn probe(&self, x: f32, z: f32) -> Option<Hit> {
        let hits = self.hits_at(x, z);
        if hits.is_empty() {
            return None;
        }
        let floors: Vec<&Hit> = hits.iter().filter(|h| h.walkable).collect();
        if let Some(first) = floors.first() {
            return Some(**floors.iter().fold(first, |best, h| if h.y > best.y { h } else { best }));
        }
        let t = self.typical_y;
        let mut best = hits[0];
        for h in &hits[1..] {
            if (h.y - t).abs() < (best.y - t).abs() {
                best = *h;
            }
        }
        Some(best)
    }

    pub fn ground_at(&self, x: f32, z: f32) -> Option<f32> {
        self.probe(x, z).map(|h| h.y)
    }

    /// A floor near the middle of the map (env.js findSpot).
    pub fn find_spot(&self) -> (f32, f32) {
        let Some(m) = self.view else { return (0.0, 0.0) };
        let mut fallback: Option<(f32, f32, f32)> = None;
        for ring in 0..=7 {
            let steps = if ring == 0 { 1 } else { 8 };
            for i in 0..steps {
                let a = (i as f64 / steps as f64) * 2.0 * std::f64::consts::PI;
                let r = ring as f64 * m.span as f64 * 0.07;
                let x = (m.cx as f64 + a.cos() * r) as f32;
                let z = (m.cz as f64 + a.sin() * r) as f32;
                let Some(hit) = self.probe(x, z) else { continue };
                let off = (hit.y - self.typical_y).abs();
                if hit.walkable && off < m.span * 0.05 {
                    return (x, z);
                }
                if fallback.is_none_or(|f| off < f.2) {
                    fallback = Some((x, z, off));
                }
            }
        }
        fallback.map_or((m.cx, m.cz), |f| (f.0, f.1))
    }

    /// The Deadlock way to find the floor height and view (env.js loadDeadlock): the height most spots in the middle
    /// stand at, sampled on a 13x13 grid over the middle 60%.
    pub fn layout_by_rays(&mut self) {
        let Some(b) = Ground::bounds_of(&self.meshes) else { return };
        self.bounds = Some(b);
        let cx = (b[0] + b[1]) / 2.0;
        let cz = (b[2] + b[3]) / 2.0;
        let span = (b[1] - b[0]).max(b[3] - b[2]) / 2.0;
        let mut counts: Vec<(i64, u32)> = Vec::new();
        for i in -6..=6 {
            for k in -6..=6 {
                let x = cx + (i as f32 / 6.0) * span * 0.6;
                let z = cz + (k as f32 / 6.0) * span * 0.6;
                for h in self.hits_at(x, z) {
                    let key = ((h.y / 20.0) as f64 + 0.5).floor() as i64 * 20; // Math.round
                    match counts.iter_mut().find(|c| c.0 == key) {
                        Some(c) => c.1 += 1,
                        None => counts.push((key, 1)),
                    }
                }
            }
        }
        // JS sort is stable: the first height to reach the top count wins
        let mut best: Option<(i64, u32)> = None;
        for c in &counts {
            if best.is_none_or(|b| c.1 > b.1) {
                best = Some(*c);
            }
        }
        self.typical_y = best.map_or(0.0, |b| b.0 as f32);
        self.view = Some(MapView { cx, cz, span: span * 1.05 });
    }

    /// Minimap position (0..1 from the top-left) -> map spot.
    pub fn spot_from_minimap(&self, u: f32, v: f32) -> Option<(f32, f32)> {
        let m = self.top.or(self.view)?;
        Some((m.cx + m.span - u * 2.0 * m.span, m.cz + m.span - v * 2.0 * m.span))
    }

    pub fn minimap_from_spot(&self, x: f32, z: f32) -> Option<(f32, f32)> {
        let m = self.top.or(self.view)?;
        Some(((m.cx + m.span - x) / (2.0 * m.span), (m.cz + m.span - z) / (2.0 * m.span)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad(y: f32, walkable: bool) -> GroundMesh {
        GroundMesh {
            pos: vec![[-10.0, y, -10.0], [10.0, y, -10.0], [10.0, y, 10.0], [-10.0, y, 10.0]],
            idx: vec![0, 1, 2, 0, 2, 3],
            min: [-10.0, y, -10.0],
            max: [10.0, y, 10.0],
            subs: vec![GroundSub { start: 0, end: 6, walkable }],
        }
    }

    #[test]
    fn minimap_round_trip() {
        let mut g = Ground { view: Some(MapView { cx: -7277.3, cz: 7549.2, span: 8644.3 }), ..Default::default() };
        for top in [None, Some(MapView { cx: 1290.1, cz: 366.8, span: 5600.4 })] {
            g.top = top;
            let m = top.or(g.view).unwrap();
            // the corners: x runs right to left, z bottom to top
            assert_eq!(g.spot_from_minimap(0.0, 0.0), Some((m.cx + m.span, m.cz + m.span)));
            for i in 0..=20 {
                for k in 0..=20 {
                    let (u, v) = (i as f32 / 20.0, k as f32 / 20.0);
                    let (x, z) = g.spot_from_minimap(u, v).unwrap();
                    let (u2, v2) = g.minimap_from_spot(x, z).unwrap();
                    assert!((u - u2).abs() < 1e-5 && (v - v2).abs() < 1e-5, "{u} {v} -> {x} {z} -> {u2} {v2}");
                }
            }
        }
    }

    #[test]
    fn highest_floor_wins() {
        let g = Ground { meshes: vec![quad(0.0, true), quad(5.0, true), quad(50.0, false)], typical_y: 0.0, ..Default::default() };
        assert_eq!(g.ground_at(1.0, 2.0), Some(5.0));
        assert_eq!(g.ground_at(20.0, 2.0), None);
        let g = Ground { meshes: vec![quad(0.0, false), quad(50.0, false)], typical_y: 40.0, ..Default::default() };
        assert_eq!(g.ground_at(1.0, 2.0), Some(50.0));
    }
}
