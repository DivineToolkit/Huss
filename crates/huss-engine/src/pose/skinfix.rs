//! Clean skin deformation ("delta mush"), 1.2.7 skinfix.js.
//!
//! 1. skin the mesh the normal way, 2. smooth the result, 3. put the detail back: every vertex
//! remembers where it sat relative to the smoothed REST surface, and that offset is re-applied on
//! the smoothed POSED surface. Ribbons, open edges and small loose bits are not smoothed; they ride
//! along with the nearest solid surface instead. Storage is f32 like the JS Float32Arrays, the
//! arithmetic f64 like JS numbers.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use glam::Mat4;

use super::rig::SkinMesh;

const STEP: f64 = 0.5;
/// Smaller pieces follow the surface under them.
const SOLID_MIN_VERTS: usize = 300;
/// Pieces that are mostly edge (ribbons) follow too.
const SOLID_MAX_BORDER: f64 = 0.5;
/// A correction larger than this share of the height is discarded as a glitch.
const MAX_SHIFT: f64 = 0.06;

/// A quick hash for the build's integer keys (the default one is slow in wasm); the maps are only looked up, never
/// walked in an order that matters, so the result is the same.
#[derive(Default)]
struct Quick(u64);

impl Hasher for Quick {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write_u64(b as u64);
        }
    }
    fn write_u32(&mut self, x: u32) {
        self.write_u64(x as u64);
    }
    fn write_i64(&mut self, x: i64) {
        self.write_u64(x as u64);
    }
    fn write_u64(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

type QuickMap<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;

#[derive(Debug, Clone)]
pub struct SkinFix {
    /// Smoothing passes (tuning.iterations): more reshapes a wider area around each bend.
    pub iterations: usize,
    count: usize,
    weld: Vec<i32>,
    rep: Vec<u32>,
    solid: Vec<u8>,
    off: Vec<u32>,
    nbr: Vec<u32>,
    tris: Vec<u32>,
    reference: Vec<i32>,
    l: Vec<f32>,
    s: Vec<f32>,
    tmp: Vec<f32>,
    n: Vec<f32>,
    t: Vec<f32>,
    ok: Vec<u8>,
    delta: Vec<f32>,
    local_normal: Vec<f32>,
    follow: Vec<i32>,
    follow_weight: Vec<f32>,
    max_shift: f64,
    built: bool,
}

impl Default for SkinFix {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Buf {
    Src,
    Dst,
    Tmp,
}

fn smooth_step(off: &[u32], nbr: &[u32], a: &[f32], b: &mut [f32]) {
    let w_count = off.len() - 1;
    for w in 0..w_count {
        let (s, e, o) = (off[w] as usize, off[w + 1] as usize, w * 3);
        if e == s {
            b[o] = a[o];
            b[o + 1] = a[o + 1];
            b[o + 2] = a[o + 2];
            continue;
        }
        let (mut x, mut y, mut z) = (0f64, 0f64, 0f64);
        for &q in &nbr[s..e] {
            let q = q as usize * 3;
            x += a[q] as f64;
            y += a[q + 1] as f64;
            z += a[q + 2] as f64;
        }
        let inv = STEP / (e - s) as f64;
        b[o] = (a[o] as f64 * (1.0 - STEP) + x * inv) as f32;
        b[o + 1] = (a[o + 1] as f64 * (1.0 - STEP) + y * inv) as f32;
        b[o + 2] = (a[o + 2] as f64 * (1.0 - STEP) + z * inv) as f32;
    }
}

/// Laplacian smoothing of the solid surface: src -> dst (src untouched), ping-ponging through tmp.
fn smooth(off: &[u32], nbr: &[u32], iterations: usize, src: &[f32], dst: &mut [f32], tmp: &mut [f32]) {
    let (mut a, mut b) = (Buf::Src, Buf::Dst);
    for _ in 0..iterations {
        match (a, b) {
            (Buf::Src, Buf::Dst) => smooth_step(off, nbr, src, dst),
            (Buf::Src, Buf::Tmp) => smooth_step(off, nbr, src, tmp),
            (Buf::Dst, Buf::Tmp) => smooth_step(off, nbr, dst, tmp),
            (Buf::Tmp, Buf::Dst) => smooth_step(off, nbr, tmp, dst),
            _ => unreachable!(),
        }
        a = b;
        b = if a == Buf::Dst { Buf::Tmp } else { Buf::Dst };
    }
    match a {
        Buf::Dst => {}
        Buf::Tmp => dst.copy_from_slice(tmp),
        Buf::Src => dst.copy_from_slice(src),
    }
}

#[inline]
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[inline]
fn get3(v: &[f32], o: usize) -> [f64; 3] {
    [v[o] as f64, v[o + 1] as f64, v[o + 2] as f64]
}

/// A solid vertex in the followers' k-d tree: position, grid cell (side `reach`) and index.
struct Pt {
    at: [f64; 3],
    cell: (i64, i64, i64),
    w: u32,
}

/// A nearest-solid-vertex search: the best so far as (scan order, vertex) and its squared distance.
struct Query {
    at: [f64; 3],
    cell: (i64, i64, i64),
    best: Option<(u32, u32)>,
    best_d: f64,
}

const KD_LEAF: usize = 8;

/// Orders `pts` into an implicit k-d tree: each range's middle point splits it along the widest axis (kept in
/// `axes` at the middle's place); ranges of KD_LEAF or fewer are leaves.
fn kd_build(pts: &mut [Pt], axes: &mut [u8], depth: usize) {
    if pts.len() <= KD_LEAF {
        return;
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for q in pts.iter() {
        for k in 0..3 {
            lo[k] = lo[k].min(q.at[k]);
            hi[k] = hi[k].max(q.at[k]);
        }
    }
    let a = (0..3).max_by(|&x, &y| (hi[x] - lo[x]).total_cmp(&(hi[y] - lo[y]))).unwrap_or(depth % 3);
    let m = pts.len() / 2;
    pts.select_nth_unstable_by(m, |x, y| x.at[a].total_cmp(&y.at[a]));
    axes[m] = a as u8;
    let (l, r) = pts.split_at_mut(m);
    let (al, ar) = axes.split_at_mut(m);
    kd_build(l, al, depth + 1);
    kd_build(&mut r[1..], &mut ar[1..], depth + 1);
}

/// Offers one solid vertex to the search: it counts when it lies in one of the 27 cells around the query and
/// nearer than the best so far, or as near and earlier in the cell scan.
#[inline]
fn kd_offer(q: &mut Query, c: &Pt) {
    let (dx, dy, dz) = (c.cell.0 - q.cell.0, c.cell.1 - q.cell.1, c.cell.2 - q.cell.2);
    if dx.abs() > 1 || dy.abs() > 1 || dz.abs() > 1 {
        return;
    }
    let (ex, ey, ez) = (c.at[0] - q.at[0], c.at[1] - q.at[1], c.at[2] - q.at[2]);
    let d = ex * ex + ey * ey + ez * ez;
    let order = ((dx + 1) * 9 + (dy + 1) * 3 + (dz + 1)) as u32;
    let better = match q.best {
        None => d < q.best_d,
        Some(b) => d < q.best_d || (d == q.best_d && (order, c.w) < b),
    };
    if better {
        q.best = Some((order, c.w));
        q.best_d = d;
    }
}

/// The nearest-vertex search over a k-d tree range; a side is skipped only when its splitting plane is farther
/// than the best (so vertices exactly as near are all seen).
fn kd_near(pts: &[Pt], axes: &[u8], q: &mut Query) {
    if pts.len() <= KD_LEAF {
        for c in pts {
            kd_offer(q, c);
        }
        return;
    }
    let m = pts.len() / 2;
    let a = axes[m] as usize;
    kd_offer(q, &pts[m]);
    let diff = pts[m].at[a] - q.at[a];
    let (near, far) = if diff > 0.0 { ((&pts[..m], &axes[..m]), (&pts[m + 1..], &axes[m + 1..])) } else { ((&pts[m + 1..], &axes[m + 1..]), (&pts[..m], &axes[..m])) };
    kd_near(near.0, near.1, q);
    // (a NaN plane hides nothing)
    if !(diff * diff > q.best_d) {
        kd_near(far.0, far.1, q);
    }
}

/// The solid vertex each other welded vertex (`rep`: its mesh vertex) follows, and how strongly (see
/// `link_followers`).
fn followers(p: &[[f32; 3]], rep: &[u32], solid: &[u8], reach: f64) -> (Vec<i32>, Vec<f32>) {
    let wn = rep.len();
    let cell = reach;
    let key = |v: [f32; 3]| ((v[0] as f64 / cell).floor() as i64, (v[1] as f64 / cell).floor() as i64, (v[2] as f64 / cell).floor() as i64);
    let mut pts: Vec<Pt> = (0..wn)
        .filter(|&w| solid[w] != 0)
        .map(|w| {
            let v = p[rep[w] as usize];
            Pt { at: [v[0] as f64, v[1] as f64, v[2] as f64], cell: key(v), w: w as u32 }
        })
        .collect();
    let mut axes = vec![0u8; pts.len()];
    kd_build(&mut pts, &mut axes, 0);
    let mut follow = vec![-1i32; wn];
    let mut follow_weight = vec![0f32; wn];
    for w in 0..wn {
        if solid[w] != 0 {
            continue;
        }
        let v = p[rep[w] as usize];
        let mut q = Query { at: [v[0] as f64, v[1] as f64, v[2] as f64], cell: key(v), best: None, best_d: reach * reach };
        kd_near(&pts, &axes, &mut q);
        let Some((_, best)) = q.best else { continue };
        let best_d = q.best_d;
        follow[w] = best as i32;
        let t = ((best_d.sqrt() / reach - 0.5) * 2.0).clamp(0.0, 1.0); // full strength up to half the reach
        follow_weight[w] = (1.0 - t * t * (3.0 - 2.0 * t)) as f32;
    }
    (follow, follow_weight)
}

/// `followers` as it was first written: a scan of the 27 cells around each vertex (the reference).
#[cfg(test)]
fn followers_scan(p: &[[f32; 3]], rep: &[u32], solid: &[u8], reach: f64) -> (Vec<i32>, Vec<f32>) {
    let wn = rep.len();
    let cell = reach;
    let key = |v: [f32; 3]| ((v[0] as f64 / cell).floor() as i64, (v[1] as f64 / cell).floor() as i64, (v[2] as f64 / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64, i64), Vec<u32>> = HashMap::new();
    for w in 0..wn {
        if solid[w] != 0 {
            grid.entry(key(p[rep[w] as usize])).or_default().push(w as u32);
        }
    }
    let mut follow = vec![-1i32; wn];
    let mut follow_weight = vec![0f32; wn];
    for w in 0..wn {
        if solid[w] != 0 {
            continue;
        }
        let v = p[rep[w] as usize];
        let (x, y, z) = (v[0] as f64, v[1] as f64, v[2] as f64);
        let (cx, cy, cz) = key(v);
        let (mut best, mut best_d) = (-1i32, reach * reach);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(list) = grid.get(&(cx + dx, cy + dy, cz + dz)) else { continue };
                    for &o in list {
                        let q = p[rep[o as usize] as usize];
                        let (ex, ey, ez) = (q[0] as f64 - x, q[1] as f64 - y, q[2] as f64 - z);
                        let d = ex * ex + ey * ey + ez * ez;
                        if d < best_d {
                            best_d = d;
                            best = o as i32;
                        }
                    }
                }
            }
        }
        if best < 0 {
            continue;
        }
        follow[w] = best;
        let t = ((best_d.sqrt() / reach - 0.5) * 2.0).clamp(0.0, 1.0);
        follow_weight[w] = (1.0 - t * t * (3.0 - 2.0 * t)) as f32;
    }
    (follow, follow_weight)
}

/// Each welded vertex's neighbours over the triangles `tris` (as offsets into one list), in the order a walk
/// through the triangles first meets them, and which vertices sit on an open edge (`border`: an edge of one
/// triangle) or a ragged one (any edge not shared by exactly two triangles).
fn neighbours(tris: &[u32], wn: usize) -> (Vec<u32>, Vec<u32>, Vec<u8>, Vec<u8>) {
    let full = tris.len() / 3 * 3;
    let pairs = || {
        tris[..full].chunks_exact(3).flat_map(|t| (0..3).map(move |k| (t[k], t[(k + 1) % 3]))).filter(|(x, y)| x != y)
    };
    // every meeting, both ways, grouped by vertex in walk order
    let mut start = vec![0u32; wn + 1];
    for (x, y) in pairs() {
        start[x as usize + 1] += 1;
        start[y as usize + 1] += 1;
    }
    for w in 0..wn {
        start[w + 1] += start[w];
    }
    let mut met = vec![0u32; start[wn] as usize];
    let mut at: Vec<u32> = start[..wn].to_vec();
    for (x, y) in pairs() {
        met[at[x as usize] as usize] = y;
        at[x as usize] += 1;
        met[at[y as usize] as usize] = x;
        at[y as usize] += 1;
    }
    drop(at);
    // first meetings kept in order, with how often each edge was met
    let mut lo = vec![0u32; wn + 1];
    let mut la: Vec<u32> = Vec::with_capacity(met.len() / 2 + wn);
    let mut uses: Vec<u32> = Vec::new();
    let (mut border, mut ragged) = (vec![0u8; wn], vec![0u8; wn]);
    for w in 0..wn {
        let first = la.len();
        uses.clear();
        for &o in &met[start[w] as usize..start[w + 1] as usize] {
            match la[first..].iter().position(|&q| q == o) {
                Some(j) => uses[j] += 1,
                None => {
                    la.push(o);
                    uses.push(1);
                }
            }
        }
        for (j, &c) in uses.iter().enumerate() {
            if c != 2 {
                let o = la[first + j] as usize;
                ragged[w] = 1;
                ragged[o] = 1;
                if c == 1 {
                    border[w] = 1;
                    border[o] = 1;
                }
            }
        }
        lo[w + 1] = la.len() as u32;
    }
    (lo, la, border, ragged)
}

/// `neighbours` as it was first written (lists and an edge map), the reference.
#[cfg(test)]
fn neighbours_lists(all_tris: &[u32], wn: usize) -> (Vec<Vec<u32>>, Vec<u8>, Vec<u8>) {
    let mut lists: Vec<Vec<u32>> = vec![Vec::new(); wn];
    let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
    let mut i = 0;
    while i + 2 < all_tris.len() {
        for k in 0..3 {
            let (x, y) = (all_tris[i + k], all_tris[i + (k + 1) % 3]);
            if x == y {
                continue;
            }
            if !lists[x as usize].contains(&y) {
                lists[x as usize].push(y);
            }
            if !lists[y as usize].contains(&x) {
                lists[y as usize].push(x);
            }
            *edges.entry((x.min(y), x.max(y))).or_insert(0) += 1;
        }
        i += 3;
    }
    let mut border = vec![0u8; wn];
    let mut ragged = vec![0u8; wn];
    for (&(x, y), &c) in &edges {
        if c == 2 {
            continue;
        }
        ragged[x as usize] = 1;
        ragged[y as usize] = 1;
        if c == 1 {
            border[x as usize] = 1;
            border[y as usize] = 1;
        }
    }
    (lists, border, ragged)
}

impl SkinFix {
    pub fn new() -> Self {
        SkinFix {
            iterations: 10,
            count: 0,
            weld: Vec::new(),
            rep: Vec::new(),
            solid: Vec::new(),
            off: vec![0],
            nbr: Vec::new(),
            tris: Vec::new(),
            reference: Vec::new(),
            l: Vec::new(),
            s: Vec::new(),
            tmp: Vec::new(),
            n: Vec::new(),
            t: Vec::new(),
            ok: Vec::new(),
            delta: Vec::new(),
            local_normal: Vec::new(),
            follow: Vec::new(),
            follow_weight: Vec::new(),
            max_shift: 0.0,
            built: false,
        }
    }

    /// Welded vertex count (0 before build).
    pub fn count(&self) -> usize {
        self.count
    }

    /// (Re)build for the visible triangles: ranges = (start, count) in the index buffer.
    pub fn build(&mut self, mesh: &SkinMesh, ranges: &[(usize, usize)]) {
        let p = &mesh.positions;
        let idx = &mesh.indices;
        let n = p.len();

        // vertices are duplicated along texture seams: weld them by position so seams cannot open
        let mut weld = vec![-1i32; n];
        let mut seen: QuickMap<(i64, i64, i64), i32> = QuickMap::default();
        let mut rep: Vec<u32> = Vec::new();
        let mut all_tris: Vec<u32> = Vec::new();
        for &(start, count) in ranges {
            for i in start..(start + count).min(idx.len()) {
                let v = idx[i] as usize;
                if v >= n {
                    continue;
                }
                if weld[v] < 0 {
                    let r = |x: f32| (x as f64 * 1e3 + 0.5).floor() as i64;
                    let key = (r(p[v][0]), r(p[v][1]), r(p[v][2]));
                    let w = *seen.entry(key).or_insert_with(|| {
                        rep.push(v as u32);
                        rep.len() as i32 - 1
                    });
                    weld[v] = w;
                }
                all_tris.push(weld[v] as u32);
            }
        }
        let wn = rep.len();
        self.count = wn;

        // neighbours and edge use over the whole mesh: each vertex's neighbours in the order they are first met
        // going through the triangles; an edge's use is how often its other end is met
        let (lo, la, border, ragged) = neighbours(&all_tris, wn);
        let lists = |w: usize| &la[lo[w] as usize..lo[w + 1] as usize];
        // one ring around those is unreliable too
        let mut loose = ragged.clone();
        for w in 0..wn {
            if ragged[w] != 0 {
                for &o in lists(w) {
                    loose[o as usize] = 1;
                }
            }
        }

        // connected pieces: only sizeable ones that are real surfaces get smoothed
        let mut solid = vec![0u8; wn];
        let mut visited = vec![0u8; wn];
        for start in 0..wn {
            if visited[start] != 0 {
                continue;
            }
            let mut members = vec![start as u32];
            visited[start] = 1;
            let mut borders = 0usize;
            let mut h = 0;
            while h < members.len() {
                let w = members[h] as usize;
                borders += border[w] as usize;
                for &o in lists(w) {
                    if visited[o as usize] == 0 {
                        visited[o as usize] = 1;
                        members.push(o);
                    }
                }
                h += 1;
            }
            if members.len() >= SOLID_MIN_VERTS && (borders as f64 / members.len() as f64) < SOLID_MAX_BORDER {
                for &w in &members {
                    solid[w as usize] = if loose[w as usize] != 0 { 0 } else { 1 };
                }
            }
        }

        // smoothing graph and triangles: solid surface only
        let mut off = vec![0u32; wn + 1];
        let mut nbr = Vec::new();
        for w in 0..wn {
            if solid[w] != 0 {
                for &o in lists(w) {
                    if solid[o as usize] != 0 {
                        nbr.push(o);
                    }
                }
            }
            off[w + 1] = nbr.len() as u32;
        }
        let mut tris = Vec::new();
        let mut i = 0;
        while i + 2 < all_tris.len() {
            let (x, y, z) = (all_tris[i], all_tris[i + 1], all_tris[i + 2]);
            if solid[x as usize] != 0 && solid[y as usize] != 0 && solid[z as usize] != 0 && x != y && y != z && x != z {
                tris.extend([x, y, z]);
            }
            i += 3;
        }

        self.weld = weld;
        self.rep = rep;
        self.off = off;
        self.nbr = nbr;
        self.tris = tris;
        self.l = vec![0.0; wn * 3];
        self.s = vec![0.0; wn * 3];
        self.tmp = vec![0.0; wn * 3];
        self.n = vec![0.0; wn * 3];
        self.t = vec![0.0; wn * 3];
        self.ok = vec![0; wn];

        self.solid = solid;
        let height = self.rest_surface(mesh, true);
        self.link_followers(mesh, height * 0.05);
        self.built = true;
    }

    /// The rest surface as it is now: smooth it and remember each vertex's offset in the local surface frame
    /// (its detail), plus the authored shading normals in that frame. `demote` also drops the solid vertices
    /// whose smoothed frame cannot be trusted (the build); later calls keep the set as it is.
    /// Blend shapes move the rest surface, so the detail has to follow them: the posed surface is smoothed and
    /// the remembered detail put back, which for a rest that is not the current one would smooth the shapes away.
    /// Returns the rest height.
    fn rest_surface(&mut self, mesh: &SkinMesh, demote: bool) -> f64 {
        let p = &mesh.positions;
        let a = &mesh.normals;
        let n = p.len();
        let wn = self.count;
        let mut solid = std::mem::take(&mut self.solid);
        // rest surface: smooth it and remember each vertex's offset in the local surface frame
        let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
        for w in 0..wn {
            let v = p[self.rep[w] as usize];
            self.l[w * 3] = v[0];
            self.l[w * 3 + 1] = v[1];
            self.l[w * 3 + 2] = v[2];
            min_y = min_y.min(v[1] as f64);
            max_y = max_y.max(v[1] as f64);
        }
        let height = (max_y - min_y).max(1e-6);
        self.max_shift = height * MAX_SHIFT;
        smooth(&self.off, &self.nbr, self.iterations, &self.l, &mut self.s, &mut self.tmp);
        // tangent reference: the neighbour farthest away gives the most stable direction
        let s = &self.s;
        let mut reference = vec![-1i32; wn];
        for w in 0..wn {
            let (mut best, mut best_d) = (-1i32, 0f64);
            for k in self.off[w] as usize..self.off[w + 1] as usize {
                let o = self.nbr[k] as usize;
                let (dx, dy, dz) =
                    (s[o * 3] as f64 - s[w * 3] as f64, s[o * 3 + 1] as f64 - s[w * 3 + 1] as f64, s[o * 3 + 2] as f64 - s[w * 3 + 2] as f64);
                let d = dx * dx + dy * dy + dz * dz;
                if d > best_d {
                    best_d = d;
                    best = o as i32;
                }
            }
            reference[w] = best;
        }
        self.reference = reference;
        self.frames_of_s();
        // a surface whose smoothed normal no longer matches the modelled one cannot be trusted either
        for w in 0..wn {
            if solid[w] == 0 {
                continue;
            }
            let o = w * 3;
            let av = a.get(self.rep[w] as usize).copied().unwrap_or([0.0; 3]);
            let d = self.n[o] as f64 * av[0] as f64 + self.n[o + 1] as f64 * av[1] as f64 + self.n[o + 2] as f64 * av[2] as f64;
            if demote && (self.ok[w] == 0 || d < 0.3) {
                solid[w] = 0;
            }
        }
        let mut delta = vec![0f32; wn * 3];
        for w in 0..wn {
            if solid[w] == 0 {
                continue;
            }
            let o = w * 3;
            let (r, sm) = (get3(&self.l, o), get3(&self.s, o));
            let (nn, tt) = (get3(&self.n, o), get3(&self.t, o));
            let d = [r[0] - sm[0], r[1] - sm[1], r[2] - sm[2]];
            let b = cross(nn, tt);
            delta[o] = (d[0] * tt[0] + d[1] * tt[1] + d[2] * tt[2]) as f32;
            delta[o + 1] = (d[0] * b[0] + d[1] * b[1] + d[2] * b[2]) as f32;
            delta[o + 2] = (d[0] * nn[0] + d[1] * nn[1] + d[2] * nn[2]) as f32;
        }
        self.delta = delta;
        // the authored shading normal of every vertex, in the same local frame
        let mut local = vec![0f32; n * 3];
        for v in 0..n {
            let w = self.weld[v];
            if w < 0 || solid[w as usize] == 0 {
                continue;
            }
            let o = w as usize * 3;
            let av = a.get(v).copied().unwrap_or([0.0; 3]);
            let (x, y, z) = (av[0] as f64, av[1] as f64, av[2] as f64);
            let (nn, tt) = (get3(&self.n, o), get3(&self.t, o));
            let b = cross(nn, tt);
            local[v * 3] = (x * tt[0] + y * tt[1] + z * tt[2]) as f32;
            local[v * 3 + 1] = (x * b[0] + y * b[1] + z * b[2]) as f32;
            local[v * 3 + 2] = (x * nn[0] + y * nn[1] + z * nn[2]) as f32;
        }
        self.local_normal = local;
        self.solid = solid;
        height
    }

    /// The rest changed (blend shapes moved it): refresh the remembered detail against the surface as it is now.
    pub fn rest_changed(&mut self, mesh: &SkinMesh) {
        if self.built {
            self.rest_surface(mesh, false);
        }
    }

    /// Every vertex that is not smoothed follows the nearest solid vertex, fading out with distance.
    /// The nearest is the one a scan of the 27 grid cells (side `reach`) around the vertex finds first, cells in
    /// x, y, z order and vertices in index order within a cell; a k-d tree finds the same one, ties included.
    fn link_followers(&mut self, mesh: &SkinMesh, reach: f64) {
        (self.follow, self.follow_weight) = followers(&mesh.positions, &self.rep[..self.count], &self.solid, reach);
    }

    /// Surface normal + tangent at every solid vertex of `self.s` (into n / t / ok).
    fn frames_of_s(&mut self) {
        let wn = self.count;
        let (s, nb, tb, ok) = (&self.s, &mut self.n, &mut self.t, &mut self.ok);
        nb.fill(0.0);
        let tris = &self.tris;
        let mut i = 0;
        while i + 2 < tris.len() {
            let (a, b, c) = (tris[i] as usize * 3, tris[i + 1] as usize * 3, tris[i + 2] as usize * 3);
            let (pa, pb, pc) = (get3(s, a), get3(s, b), get3(s, c));
            let u = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
            let v = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
            let nn = cross(u, v);
            for o in [a, b, c] {
                for k in 0..3 {
                    nb[o + k] = (nb[o + k] as f64 + nn[k]) as f32;
                }
            }
            i += 3;
        }
        for w in 0..wn {
            let o = w * 3;
            let r = self.reference[w];
            let nv = get3(nb, o);
            let nl = (nv[0] * nv[0] + nv[1] * nv[1] + nv[2] * nv[2]).sqrt();
            if nl < 1e-12 || r < 0 {
                ok[w] = 0;
                continue;
            }
            let (nx, ny, nz) = (nv[0] / nl, nv[1] / nl, nv[2] / nl);
            nb[o] = nx as f32;
            nb[o + 1] = ny as f32;
            nb[o + 2] = nz as f32;
            let r = r as usize * 3;
            let (mut tx, mut ty, mut tz) = (s[r] as f64 - s[o] as f64, s[r + 1] as f64 - s[o + 1] as f64, s[r + 2] as f64 - s[o + 2] as f64);
            let d = tx * nx + ty * ny + tz * nz;
            tx -= nx * d;
            ty -= ny * d;
            tz -= nz * d;
            let tl = (tx * tx + ty * ty + tz * tz).sqrt();
            if tl < 1e-9 {
                ok[w] = 0;
                continue;
            }
            tb[o] = (tx / tl) as f32;
            tb[o + 1] = (ty / tl) as f32;
            tb[o + 2] = (tz / tl) as f32;
            ok[w] = 1;
        }
    }

    /// mats: skinning matrices (joint world x inverse bind). Writes every welded vertex of the built
    /// ranges into out_pos / out_nor (others are left as they are). strength 0 = plain skinning.
    pub fn compute(&mut self, mesh: &SkinMesh, mats: &[Mat4], out_pos: &mut [[f32; 3]], out_nor: &mut [[f32; 3]], strength: f64) {
        if !self.built {
            return;
        }
        let wn = self.count;
        let p = &mesh.positions;
        let (si, sw) = (&mesh.joints, &mesh.weights);
        let m: Vec<[f32; 16]> = mats.iter().map(|m| m.to_cols_array()).collect();
        let mat = |j: u16| -> &[f32; 16] { m.get(j as usize).unwrap_or(&IDENT) };
        for w in 0..wn {
            let v = self.rep[w] as usize;
            let (x, y, z) = (p[v][0] as f64, p[v][1] as f64, p[v][2] as f64);
            let (mut px, mut py, mut pz, mut total) = (0f64, 0f64, 0f64, 0f64);
            for k in 0..4 {
                let wt = sw[v][k] as f64;
                if wt <= 0.0 {
                    continue;
                }
                let mm = mat(si[v][k]);
                let f = |i: usize| mm[i] as f64;
                px += wt * (f(0) * x + f(4) * y + f(8) * z + f(12));
                py += wt * (f(1) * x + f(5) * y + f(9) * z + f(13));
                pz += wt * (f(2) * x + f(6) * y + f(10) * z + f(14));
                total += wt;
            }
            if total > 0.0 {
                px /= total;
                py /= total;
                pz /= total;
            } else {
                (px, py, pz) = (x, y, z);
            }
            self.l[w * 3] = px as f32;
            self.l[w * 3 + 1] = py as f32;
            self.l[w * 3 + 2] = pz as f32;
        }
        smooth(&self.off, &self.nbr, self.iterations, &self.l, &mut self.s, &mut self.tmp);
        self.frames_of_s();
        // solid surface: smoothed position + remembered detail (written back into s)
        let cap = self.max_shift * self.max_shift;
        let (l, s) = (&self.l, &mut self.s);
        for w in 0..wn {
            if self.solid[w] == 0 {
                continue;
            }
            let o = w * 3;
            if self.ok[w] != 0 {
                let (nn, tt) = (get3(&self.n, o), get3(&self.t, o));
                let b = cross(nn, tt);
                let d = get3(&self.delta, o);
                let sx = s[o] as f64 + tt[0] * d[0] + b[0] * d[1] + nn[0] * d[2] - l[o] as f64;
                let sy = s[o + 1] as f64 + tt[1] * d[0] + b[1] * d[1] + nn[1] * d[2] - l[o + 1] as f64;
                let sz = s[o + 2] as f64 + tt[2] * d[0] + b[2] * d[1] + nn[2] * d[2] - l[o + 2] as f64;
                if sx * sx + sy * sy + sz * sz <= cap {
                    s[o] = (l[o] as f64 + sx * strength) as f32;
                    s[o + 1] = (l[o + 1] as f64 + sy * strength) as f32;
                    s[o + 2] = (l[o + 2] as f64 + sz * strength) as f32;
                    continue;
                }
            }
            s[o] = l[o];
            s[o + 1] = l[o + 1];
            s[o + 2] = l[o + 2];
            self.ok[w] = 0;
        }
        // everything else: plain skinning plus the correction of the surface it sits on
        for w in 0..wn {
            if self.solid[w] != 0 {
                continue;
            }
            let o = w * 3;
            self.ok[w] = 0;
            let f = self.follow[w];
            if f < 0 {
                s[o] = l[o];
                s[o + 1] = l[o + 1];
                s[o + 2] = l[o + 2];
                continue;
            }
            let (f, k) = (f as usize * 3, self.follow_weight[w] as f64);
            for c in 0..3 {
                s[o + c] = (l[o + c] as f64 + (s[f + c] as f64 - l[f + c] as f64) * k) as f32;
            }
        }
        let a = &mesh.normals;
        for v in 0..self.weld.len() {
            let w = self.weld[v];
            if w < 0 || v >= out_pos.len() {
                continue;
            }
            let (o, pp) = (w as usize * 3, v * 3);
            out_pos[v] = [s[o], s[o + 1], s[o + 2]];
            let (x, y, z);
            if self.ok[w as usize] != 0 {
                let (nn, tt) = (get3(&self.n, o), get3(&self.t, o));
                let b = cross(nn, tt);
                let ln = get3(&self.local_normal, pp);
                x = tt[0] * ln[0] + b[0] * ln[1] + nn[0] * ln[2];
                y = tt[1] * ln[0] + b[1] * ln[1] + nn[1] * ln[2];
                z = tt[2] * ln[0] + b[2] * ln[1] + nn[2] * ln[2];
            } else {
                // no surface frame here: turn the authored normal with the joints, as plain skinning does
                let av = a.get(v).copied().unwrap_or([0.0; 3]);
                let (ax, ay, az) = (av[0] as f64, av[1] as f64, av[2] as f64);
                let (mut xx, mut yy, mut zz) = (0f64, 0f64, 0f64);
                for k in 0..4 {
                    let wt = sw[v][k] as f64;
                    if wt <= 0.0 {
                        continue;
                    }
                    let mm = mat(si[v][k]);
                    let f = |i: usize| mm[i] as f64;
                    xx += wt * (f(0) * ax + f(4) * ay + f(8) * az);
                    yy += wt * (f(1) * ax + f(5) * ay + f(9) * az);
                    zz += wt * (f(2) * ax + f(6) * ay + f(10) * az);
                }
                (x, y, z) = (xx, yy, zz);
            }
            let len = (x * x + y * y + z * z).sqrt();
            let len = if len == 0.0 || len.is_nan() { 1.0 } else { len };
            if v < out_nor.len() {
                out_nor[v] = [(x / len) as f32, (y / len) as f32, (z / len) as f32];
            }
        }
    }
}

const IDENT: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

#[cfg(test)]
mod tests {
    use super::*;

    /// The k-d tree picks the very vertex the cell scan picks, ties and cell edges included.
    #[test]
    fn followers_match_the_scan() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut checked = 0;
        for case in 0..60 {
            let n = [50, 400, 3000, 20000][case % 4];
            // a coarse lattice makes many vertices exactly as far as each other, and some sit on cell edges
            let lattice = case % 3 != 2;
            let reach = [0.05, 0.1, 0.25, 0.0625][case % 4];
            let mut p: Vec<[f32; 3]> = (0..n)
                .map(|_| {
                    let mut c = || if lattice { ((rnd() * 40.0).floor() / 40.0) as f32 } else { rnd() as f32 };
                    [c(), c() * 2.0, c() * 0.5]
                })
                .collect();
            if case % 5 == 0 {
                p[3] = [f32::NAN, 0.5, 0.5];
                p[7] = [0.5, f32::INFINITY, 0.5];
            }
            let rep: Vec<u32> = (0..n as u32).collect();
            let solid: Vec<u8> = (0..n).map(|_| (rnd() < [0.5, 0.9, 0.1][case % 3]) as u8).collect();
            let (a, aw) = followers(&p, &rep, &solid, reach);
            let (b, bw) = followers_scan(&p, &rep, &solid, reach);
            assert_eq!(a, b, "case {case}");
            assert_eq!(aw.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), bw.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), "case {case}");
            checked += a.iter().filter(|&&x| x >= 0).count();
        }
        assert!(checked > 10000, "only {checked} followers compared");
    }

    /// The neighbour lists and edge flags are the ones the lists and edge map gave, order included.
    #[test]
    fn neighbours_match_the_lists() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rnd = move |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as u32
        };
        for case in 0..40 {
            let wn = [5usize, 60, 900, 12000][case % 4];
            // a grid of quads (shared edges), plus random and degenerate triangles, fins and a stray index tail
            let side = (wn as f64).sqrt() as u32;
            let mut tris = Vec::new();
            for y in 0..side.saturating_sub(1) {
                for x in 0..side - 1 {
                    let v = y * side + x;
                    tris.extend([v, v + 1, v + side, v + 1, v + side + 1, v + side]);
                }
            }
            for _ in 0..wn / 3 + case {
                let a = rnd(wn as u32);
                let b = if rnd(7) == 0 { a } else { rnd(wn as u32) };
                tris.extend([a, b, rnd(wn as u32)]);
            }
            for _ in 0..case % 3 {
                tris.push(rnd(wn as u32));
            }
            let (lo, la, border, ragged) = neighbours(&tris, wn);
            let (lists, b2, r2) = neighbours_lists(&tris, wn);
            for w in 0..wn {
                assert_eq!(&la[lo[w] as usize..lo[w + 1] as usize], &lists[w][..], "case {case} vertex {w}");
            }
            assert_eq!(border, b2, "case {case}");
            assert_eq!(ragged, r2, "case {case}");
        }
    }
}
