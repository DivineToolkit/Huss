//! Binary FBX (7.x), as AnimeStudio writes a ZZZ character: the node tree, then the parts Huss needs from it
//! (models with their local transforms, mesh geometry, skin clusters, connections).

use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::io::Read;

#[derive(Debug, Clone)]
pub enum Prop {
    I(i64),
    F(f64),
    S(String),
    Bytes(Vec<u8>),
    Ints(Vec<i64>),
    Floats(Vec<f64>),
}

impl Prop {
    pub fn int(&self) -> Option<i64> {
        match self {
            Prop::I(v) => Some(*v),
            Prop::F(v) => Some(*v as i64),
            _ => None,
        }
    }
    pub fn float(&self) -> Option<f64> {
        match self {
            Prop::F(v) => Some(*v),
            Prop::I(v) => Some(*v as f64),
            _ => None,
        }
    }
    pub fn str(&self) -> &str {
        match self {
            Prop::S(s) => s,
            _ => "",
        }
    }
    pub fn floats(&self) -> &[f64] {
        match self {
            Prop::Floats(v) => v,
            _ => &[],
        }
    }
    pub fn ints(&self) -> &[i64] {
        match self {
            Prop::Ints(v) => v,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub name: String,
    pub props: Vec<Prop>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|c| c.name == name)
    }
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }
    /// The first property of child `name` (an array, usually).
    pub fn arr(&self, name: &str) -> Option<&Prop> {
        self.child(name).and_then(|c| c.props.first())
    }
}

struct Reader<'a> {
    b: &'a [u8],
    o: usize,
    wide: bool,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        let s = self.b.get(self.o..self.o + n).ok_or("The FBX file is cut short")?;
        self.o += n;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn off(&mut self) -> Result<u64, String> {
        if self.wide { Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap())) } else { Ok(self.u32()? as u64) }
    }

    fn array(&mut self, size: usize) -> Result<Vec<u8>, String> {
        let n = self.u32()? as usize;
        let enc = self.u32()?;
        let clen = self.u32()? as usize;
        let raw = self.take(clen)?;
        if enc == 1 {
            let mut out = Vec::with_capacity(n * size);
            ZlibDecoder::new(raw).read_to_end(&mut out).map_err(|e| format!("A packed FBX array is damaged: {e}"))?;
            Ok(out)
        } else {
            Ok(raw.to_vec())
        }
    }

    fn prop(&mut self) -> Result<Prop, String> {
        let t = self.u8()?;
        Ok(match t {
            b'Y' => Prop::I(i16::from_le_bytes(self.take(2)?.try_into().unwrap()) as i64),
            b'C' => Prop::I(self.u8()? as i64),
            b'I' => Prop::I(i32::from_le_bytes(self.take(4)?.try_into().unwrap()) as i64),
            b'L' => Prop::I(i64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            b'F' => Prop::F(f32::from_le_bytes(self.take(4)?.try_into().unwrap()) as f64),
            b'D' => Prop::F(f64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            b'S' | b'R' => {
                let n = self.u32()? as usize;
                let s = self.take(n)?;
                if t == b'S' { Prop::S(String::from_utf8_lossy(s).into_owned()) } else { Prop::Bytes(s.to_vec()) }
            }
            b'f' => Prop::Floats(self.array(4)?.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap()) as f64).collect()),
            b'd' => Prop::Floats(self.array(8)?.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().unwrap())).collect()),
            b'i' => Prop::Ints(self.array(4)?.chunks_exact(4).map(|c| i32::from_le_bytes(c.try_into().unwrap()) as i64).collect()),
            b'l' => Prop::Ints(self.array(8)?.chunks_exact(8).map(|c| i64::from_le_bytes(c.try_into().unwrap())).collect()),
            b'b' => Prop::Ints(self.array(1)?.into_iter().map(|c| c as i64).collect()),
            _ => return Err(format!("Unknown FBX property type {t}")),
        })
    }

    /// One node, or None at a list's closing null record.
    fn node(&mut self) -> Result<Option<Node>, String> {
        let end = self.off()? as usize;
        let nprops = self.off()?;
        let _plen = self.off()?;
        let nlen = self.u8()? as usize;
        if end == 0 {
            return Ok(None);
        }
        let name = String::from_utf8_lossy(self.take(nlen)?).into_owned();
        let mut props = Vec::with_capacity(nprops as usize);
        for _ in 0..nprops {
            props.push(self.prop()?);
        }
        let mut children = Vec::new();
        while self.o < end {
            match self.node()? {
                Some(c) => children.push(c),
                None => break,
            }
        }
        self.o = end;
        Ok(Some(Node { name, props, children }))
    }
}

/// The FBX's top-level nodes.
pub fn parse(b: &[u8]) -> Result<Node, String> {
    if b.len() < 27 || !b.starts_with(b"Kaydara FBX Binary") {
        return Err("Not a binary FBX file".into());
    }
    let version = u32::from_le_bytes(b[23..27].try_into().unwrap());
    let mut r = Reader { b, o: 27, wide: version >= 7500 };
    let mut root = Node { name: "root".into(), ..Default::default() };
    while r.o + 13 <= b.len() {
        match r.node()? {
            Some(n) => root.children.push(n),
            None => break,
        }
    }
    Ok(root)
}

/// A node in the scene: a bone, mesh holder or empty.
#[derive(Debug, Clone)]
pub struct Model {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub t: [f64; 3],
    /// Euler degrees, applied X then Y then Z (FBX's default order).
    pub r: [f64; 3],
    pub pre: [f64; 3],
    pub s: [f64; 3],
    pub parent: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Cluster {
    /// The bone (Model id) it binds to.
    pub bone: i64,
    pub indexes: Vec<i64>,
    pub weights: Vec<f64>,
    /// The bone's world matrix at bind time (column-major 4x4).
    pub link: Vec<f64>,
}

/// A mesh with one vertex per polygon corner unrolled into control points + corners.
#[derive(Debug, Clone, Default)]
pub struct Geometry {
    pub id: i64,
    /// The Model it hangs under.
    pub model: Option<i64>,
    pub points: Vec<[f64; 3]>,
    /// Polygons as control point indices.
    pub polys: Vec<Vec<usize>>,
    /// Per corner (in polygon order): normal and uv.
    pub normals: Vec<[f64; 3]>,
    pub uvs: Vec<[f64; 2]>,
    /// Per corner: vertex colour (RGBA 0..1); empty when the mesh has none.
    pub colors: Vec<[f64; 4]>,
    /// Per polygon: its material slot (0 when the mesh has one).
    pub materials: Vec<i64>,
    pub clusters: Vec<Cluster>,
    /// Blend shapes, in the file's channel order.
    pub shapes: Vec<Shape>,
}

/// A blend shape on a mesh: control point offsets at full weight.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    /// The channel's name (what animation curves bind to).
    pub name: String,
    pub indexes: Vec<usize>,
    pub deltas: Vec<[f64; 3]>,
}

pub struct Scene {
    pub models: Vec<Model>,
    pub geometries: Vec<Geometry>,
    /// UnitScaleFactor: centimetres per unit.
    pub unit: f64,
}

fn name_of(p: &Prop) -> String {
    p.str().split('\0').next().unwrap_or("").to_string()
}

/// A per-corner layer value, following the layer's mapping and reference modes.
fn layer<const N: usize>(n: &Node, values: &str, index: &str, poly_index: &[i64], corner: usize, point: usize) -> Option<[f64; N]> {
    let v = n.arr(values)?.floats();
    let mapping = n.arr("MappingInformationType").map(|p| p.str().to_string()).unwrap_or_default();
    let reference = n.arr("ReferenceInformationType").map(|p| p.str().to_string()).unwrap_or_default();
    let mut i = if mapping.starts_with("ByPolygonVertex") { corner } else { point };
    if reference.starts_with("IndexToDirect") || reference == "Index" {
        i = *n.arr(index)?.ints().get(i)? as usize;
    }
    let _ = poly_index;
    let s = v.get(i * N..i * N + N)?;
    let mut o = [0.0; N];
    o.copy_from_slice(s);
    Some(o)
}

pub fn scene(root: &Node) -> Result<Scene, String> {
    let objects = root.child("Objects").ok_or("The FBX has no objects")?;
    let unit = root
        .child("GlobalSettings")
        .and_then(|g| g.child("Properties70"))
        .and_then(|p| p.all("P").find(|p| p.props.first().map(|x| x.str()) == Some("UnitScaleFactor")))
        .and_then(|p| p.props.get(4).and_then(|x| x.float()))
        .unwrap_or(1.0);

    // connections: child -> parents
    let mut parents: HashMap<i64, Vec<i64>> = HashMap::new();
    if let Some(c) = root.child("Connections") {
        for n in c.all("C") {
            if n.props.first().map(|p| p.str()) == Some("OO")
                && let (Some(a), Some(b)) = (n.props.get(1).and_then(|p| p.int()), n.props.get(2).and_then(|p| p.int()))
            {
                parents.entry(a).or_default().push(b);
            }
        }
    }

    let mut models = Vec::new();
    for m in objects.all("Model") {
        let id = m.props.first().and_then(|p| p.int()).unwrap_or(0);
        let mut t = [0.0; 3];
        let mut r = [0.0; 3];
        let mut pre = [0.0; 3];
        let mut s = [1.0; 3];
        if let Some(p70) = m.child("Properties70") {
            for p in p70.all("P") {
                let v = |k: usize| p.props.get(k).and_then(|x| x.float()).unwrap_or(0.0);
                let xyz = [v(4), v(5), v(6)];
                match p.props.first().map(|x| x.str()).unwrap_or("") {
                    "Lcl Translation" => t = xyz,
                    "Lcl Rotation" => r = xyz,
                    "PreRotation" => pre = xyz,
                    "Lcl Scaling" => s = xyz,
                    _ => {}
                }
            }
        }
        models.push(Model { id, name: name_of(&m.props[1]), kind: m.props.get(2).map(|p| p.str().to_string()).unwrap_or_default(), t, r, pre, s, parent: None });
    }
    let model_ids: std::collections::HashSet<i64> = models.iter().map(|m| m.id).collect();
    for m in &mut models {
        m.parent = parents.get(&m.id).and_then(|ps| ps.iter().find(|p| model_ids.contains(p)).copied());
    }

    // deformers: skin -> geometry, cluster -> skin, bone -> cluster
    let mut clusters: HashMap<i64, Cluster> = HashMap::new();
    let mut skin_of_cluster: HashMap<i64, i64> = HashMap::new();
    let mut geom_of_skin: HashMap<i64, i64> = HashMap::new();
    for d in objects.all("Deformer") {
        let id = d.props.first().and_then(|p| p.int()).unwrap_or(0);
        match d.props.get(2).map(|p| p.str()).unwrap_or("") {
            "Cluster" => {
                let c = Cluster {
                    bone: 0,
                    indexes: d.arr("Indexes").map(|p| p.ints().to_vec()).unwrap_or_default(),
                    weights: d.arr("Weights").map(|p| p.floats().to_vec()).unwrap_or_default(),
                    link: d.arr("TransformLink").map(|p| p.floats().to_vec()).unwrap_or_default(),
                };
                clusters.insert(id, c);
                if let Some(ps) = parents.get(&id) {
                    if let Some(&s) = ps.first() {
                        skin_of_cluster.insert(id, s);
                    }
                }
            }
            "Skin" => {
                if let Some(&g) = parents.get(&id).and_then(|ps| ps.first()) {
                    geom_of_skin.insert(id, g);
                }
            }
            _ => {}
        }
    }
    // the bone a cluster binds to is the Model connected to it as a child
    for (child, ps) in &parents {
        if model_ids.contains(child) {
            for p in ps {
                if let Some(c) = clusters.get_mut(p) {
                    c.bone = *child;
                }
            }
        }
    }

    // blend shapes: shape geometry -> channel -> blend shape deformer -> mesh geometry
    let mut channels: HashMap<i64, String> = HashMap::new();
    for d in objects.all("Deformer") {
        if d.props.get(2).map(|p| p.str()) == Some("BlendShapeChannel") {
            let name = name_of(&d.props[1]);
            let name = name.rsplit('.').next().unwrap_or(&name).to_string();
            channels.insert(d.props.first().and_then(|p| p.int()).unwrap_or(0), name);
        }
    }
    let mut shapes: HashMap<i64, Vec<Shape>> = HashMap::new();
    for g in objects.all("Geometry") {
        if g.props.get(2).map(|p| p.str()) != Some("Shape") {
            continue;
        }
        let id = g.props.first().and_then(|p| p.int()).unwrap_or(0);
        let Some(&ch) = parents.get(&id).and_then(|ps| ps.iter().find(|p| channels.contains_key(p))) else { continue };
        let Some(&mesh) = parents.get(&ch).and_then(|ps| ps.first()).and_then(|bs| parents.get(bs)).and_then(|ps| ps.first()) else { continue };
        let indexes = g.arr("Indexes").map(|p| p.ints().iter().map(|&i| i as usize).collect()).unwrap_or_default();
        let deltas = g.arr("Vertices").map(|p| p.floats().chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()).unwrap_or_default();
        shapes.entry(mesh).or_default().push(Shape { name: channels[&ch].clone(), indexes, deltas });
    }

    let mut geometries = Vec::new();
    for g in objects.all("Geometry") {
        if g.props.get(2).map(|p| p.str()) != Some("Mesh") {
            continue;
        }
        let id = g.props.first().and_then(|p| p.int()).unwrap_or(0);
        let pts = g.arr("Vertices").map(|p| p.floats().to_vec()).unwrap_or_default();
        let points: Vec<[f64; 3]> = pts.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        let pvi = g.arr("PolygonVertexIndex").map(|p| p.ints().to_vec()).unwrap_or_default();
        let mut polys = Vec::new();
        let mut cur = Vec::new();
        let mut normals = Vec::new();
        let mut uvs = Vec::new();
        let ln = g.child("LayerElementNormal");
        let lu = g.child("LayerElementUV");
        let lc = g.child("LayerElementColor");
        let mut colors = Vec::new();
        for (corner, &i) in pvi.iter().enumerate() {
            let p = if i < 0 { (-i - 1) as usize } else { i as usize };
            cur.push(p);
            normals.push(ln.and_then(|n| layer::<3>(n, "Normals", "NormalsIndex", &pvi, corner, p)).unwrap_or([0.0, 1.0, 0.0]));
            uvs.push(lu.and_then(|n| layer::<2>(n, "UV", "UVIndex", &pvi, corner, p)).unwrap_or([0.0, 0.0]));
            if let Some(c) = lc.and_then(|n| layer::<4>(n, "Colors", "ColorIndex", &pvi, corner, p)) {
                colors.push(c);
            }
            if i < 0 {
                polys.push(std::mem::take(&mut cur));
            }
        }
        let model = parents.get(&id).and_then(|ps| ps.iter().find(|p| model_ids.contains(p)).copied());
        let mut cl: Vec<Cluster> = Vec::new();
        for (cid, sid) in &skin_of_cluster {
            if geom_of_skin.get(sid) == Some(&id) {
                cl.push(clusters[cid].clone());
            }
        }
        cl.sort_by_key(|c| c.bone);
        let lm = g.child("LayerElementMaterial");
        let all_same = lm.and_then(|n| n.arr("MappingInformationType")).is_some_and(|p| p.str() == "AllSame");
        let mats = lm.and_then(|n| n.arr("Materials")).map(|p| p.ints().to_vec()).unwrap_or_default();
        let materials = (0..polys.len()).map(|i| if all_same { mats.first().copied().unwrap_or(0) } else { mats.get(i).copied().unwrap_or(0) }).collect();
        let shapes = shapes.remove(&id).unwrap_or_default();
        geometries.push(Geometry { id, model, points, polys, normals, uvs, colors, materials, clusters: cl, shapes });
    }
    Ok(Scene { models, geometries, unit })
}
