//! Native hero decoding: a skin's hero model read straight from the .vpk (falling back to the game's packages
//! like Source 2 Viewer does) and written as the same .glb + PNG textures + meshes.json + constraints.json that
//! the Source 2 Viewer path leaves in the cache, so hero.rs loads either one.
//!
//! The formats and the export conventions follow ValveResourceFormat / Source 2 Viewer (MIT,
//! https://github.com/ValveResourceFormat/ValveResourceFormat); this is a port of the parts heroes need.

use crate::bkv3::KV;
use crate::gltfw::Writer;
use crate::vmdl::{self, Model};
use crate::vpkfs::Loader;
use crate::{vanim, vmat};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub struct Options {
    /// Decode the animation clips too (the slowest part).
    pub animations: bool,
}

/// Writes `<out>/<hero>.glb` (with its PNGs), `<hero>.meshes.json` and `<hero>.constraints.json` for the hero model
/// `vmdl` (a path inside the skin, like `models/heroes_wip/nurse/nurse.vmdl_c`). Returns the .glb's path.
pub fn load_hero(skin_vpk: &Path, citadel: &Path, vmdl: &str, out: &Path, hero: &str) -> Result<PathBuf, String> {
    export(skin_vpk, citadel, vmdl, out, hero, &Options { animations: true })
}

pub fn export(skin_vpk: &Path, citadel: &Path, vmdl: &str, out: &Path, hero: &str, opt: &Options) -> Result<PathBuf, String> {
    let loader = Loader::new(skin_vpk, citadel)?;
    let bytes = loader.read(vmdl).ok_or_else(|| format!("{vmdl} is not in the skin"))?;
    let model = Model::load(bytes, vmdl)?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;

    let mut w = Writer::default();
    let mut nodes: Vec<Value> = Vec::new();
    // skeleton: node 0 is the model, bone i is node i + 1
    let nb = model.bones.len();
    nodes.push(json!({ "name": model.name, "children": [] }));
    for b in &model.bones {
        let (t, r) = vmdl::bake(b.pos, b.rot, b.parent < 0);
        let mut n = json!({ "name": b.name });
        if t != glam::Vec3::ZERO {
            n["translation"] = json!(t.to_array());
        }
        if r != glam::Quat::IDENTITY {
            n["rotation"] = json!(r.to_array());
        }
        nodes.push(n);
    }
    for (i, b) in model.bones.iter().enumerate() {
        let p = if b.parent >= 0 && (b.parent as usize) < nb { b.parent as usize + 1 } else { 0 };
        let kids = nodes[p].as_object_mut().unwrap().entry("children").or_insert_with(|| json!([]));
        kids.as_array_mut().unwrap().push(json!(i + 1));
    }
    if nodes[0]["children"].as_array().is_some_and(|c| c.is_empty()) {
        nodes[0].as_object_mut().unwrap().remove("children");
    }

    // meshes and their materials
    let mut mats = vmat::Materials::new(&loader, out);
    let mut meshes = Vec::new();
    let mut scene_nodes = vec![0usize];
    for entry in model.top_lod_meshes()? {
        let name = format!("{}.{}", model.name, entry.at("m_Name").str());
        let mut matf = |d: &vmdl::DrawRef| mats.material(d);
        if let Some(m) = vmdl::mesh_json(&mut w, &model, &entry, &name, &mut matf)? {
            meshes.push(m);
            let mut n = json!({ "name": name, "mesh": meshes.len() - 1 });
            if nb > 0 {
                n["skin"] = json!(0);
            }
            nodes.push(n);
            scene_nodes.push(nodes.len() - 1);
        }
    }
    let (materials, textures, images) = mats.finish()?;

    let mut json = json!({
        "asset": { "version": "2.0", "generator": "Huss native (Source 2 formats after ValveResourceFormat)" },
        "scene": 0,
        "scenes": [{ "name": model.name, "nodes": scene_nodes }],
        "nodes": nodes,
        "meshes": meshes,
        "materials": materials,
        "textures": textures,
        "images": images,
        "samplers": [{ "magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497 }],
    });
    if nb > 0 {
        json["skins"] = json!([{ "skeleton": 0, "joints": (1..=nb).collect::<Vec<_>>() }]);
        if opt.animations {
            let anims = vanim::export(&loader, &model, &mut w)?;
            if !anims.is_empty() {
                json["animations"] = Value::Array(anims);
            }
        }
    }
    for k in ["materials", "textures", "images", "meshes"] {
        if json[k].as_array().is_some_and(|a| a.is_empty()) {
            json.as_object_mut().unwrap().remove(k);
        }
    }
    let glb = out.join(format!("{hero}.glb"));
    let tmp = out.join(format!("{hero}.glb.part"));
    std::fs::write(&tmp, w.finish(json)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &glb).map_err(|e| e.to_string())?;

    // the same side files the Source 2 Viewer path writes from its DATA dump
    let data = model.data.to_kv3();
    let flags = crate::skin::mesh_flags_of(&data);
    let _ = std::fs::write(out.join(format!("{hero}.meshes.json")), serde_json::to_string(&flags).unwrap());
    let cons = crate::skin::constraints_of_kv3(&data);
    let _ = std::fs::write(out.join(format!("{hero}.constraints.json")), serde_json::to_string(&Some(cons)).unwrap());
    Ok(glb)
}

/// A KV value as JSON for material extras.
pub(crate) fn kv_json(v: &KV) -> Value {
    v.to_json()
}
