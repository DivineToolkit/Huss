//! Unity's own shaders the game skins characters with, read from the user's install (never shipped): the GPU skinning
//! vertex shaders in `UnityPlayer.dll` (one per bones-per-vertex count; the game's stream-output skin pass) and the
//! blendshape compute shader (`Internal-BlendShape.compute`) in `ZenlessZoneZero_Data/Resources/unity default
//! resources`. Both files hold the DXBC raw; 3DMigoto names a shader by FNV-1 64 of its DXBC, so these are found by
//! that hash (research S4, gaps 2 and 5) and cached once in the replay's shader cache.
//!
//! Disassembly (S4): the skin VS reads `tbuffer texBones { float4x3 bones[1024] }` at t0, 3 float4 rows per bone
//! (`ld t0[3*idx + r]`), sums `w_i * bone_i` without normalising the weights, uses the same 3x3 for normal and
//! tangent and passes tangent.w through. The compute shader adds `delta * weight` to a structured buffer of the mesh's
//! position stream for `cb0 = {firstVertex, vertexCount, weight, 0}`, 64 threads a group.

use super::gamefiles::{fnv1_64, shader_file};
use std::path::{Path, PathBuf};

/// Skinning VS, 4 bones a vertex (BLENDWEIGHTS xyzw + BLENDINDICES xyzw), position + normal + tangent.
pub const SKIN4: u64 = 0xe8425f64cfb887cd;
/// 2 bones a vertex (weights xy, indices xy).
pub const SKIN2: u64 = 0xa0b21a8e787c5a98;
/// 1 bone a vertex (an index, no weights: rigid).
pub const SKIN1: u64 = 0x9684c4091fc9e35a;
/// The blendshape compute shader.
pub const BLENDSHAPE: u64 = 0x743108cc03f39cbf;

pub const ALL: [u64; 4] = [SKIN4, SKIN2, SKIN1, BLENDSHAPE];

/// The skin VS the game uses for a blend stream with `weights` weight components (none: one bone, rigid).
pub fn skin_vs(weights: u32) -> u64 {
    match weights {
        0 | 1 => SKIN1,
        2 => SKIN2,
        _ => SKIN4,
    }
}

pub fn file(h: u64) -> PathBuf {
    shader_file(&format!("{h:016x}"))
}

/// Every DXBC in `bytes` whose 3DMigoto hash is in `want`.
pub fn scan(bytes: &[u8], want: &[u64]) -> Vec<(u64, Vec<u8>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 32 <= bytes.len() {
        let Some(p) = bytes[i..].windows(4).position(|w| w == b"DXBC") else { break };
        let j = i + p;
        if j + 32 > bytes.len() {
            break;
        }
        let size = u32::from_le_bytes(bytes[j + 24..j + 28].try_into().unwrap()) as usize;
        if size > 32 && j + size <= bytes.len() {
            let h = fnv1_64(&bytes[j..j + size]);
            if want.contains(&h) && !out.iter().any(|(x, _)| *x == h) {
                out.push((h, bytes[j..j + size].to_vec()));
            }
        }
        i = j + 4;
    }
    out
}

/// The game folder holding `ZenlessZoneZero_Data` (from its Blocks folder).
fn game_dir(blocks: &Path) -> Option<PathBuf> {
    Some(blocks.parent()?.parent()?.parent()?.to_path_buf())
}

/// Makes sure the four shaders are in the shader cache (read once from the game). Returns those still missing.
pub fn ensure() -> Vec<u64> {
    let missing = || ALL.iter().copied().filter(|h| !file(*h).is_file()).collect::<Vec<_>>();
    let want = missing();
    if want.is_empty() {
        return want;
    }
    let Some(game) = crate::extract::game_blocks().and_then(|b| game_dir(&b)) else { return want };
    let sources = [game.join("UnityPlayer.dll"), game.join("ZenlessZoneZero_Data").join("Resources").join("unity default resources")];
    for src in sources {
        let Ok(bytes) = std::fs::read(&src) else { continue };
        for (h, bc) in scan(&bytes, &want) {
            let to = file(h);
            let _ = std::fs::create_dir_all(to.parent().unwrap());
            let tmp = to.with_extension("part");
            if std::fs::write(&tmp, &bc).and_then(|_| std::fs::rename(&tmp, &to)).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }
    let left = missing();
    if !left.is_empty() {
        super::note(&format!("Unity's skinning shaders not found in the game ({} missing): the replay skins with its own", left.len()));
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variants_by_weight_count() {
        assert_eq!(skin_vs(4), SKIN4);
        assert_eq!(skin_vs(2), SKIN2);
        assert_eq!(skin_vs(0), SKIN1);
    }

    #[test]
    fn scan_finds_by_hash() {
        let mut dxbc = b"DXBC".to_vec();
        dxbc.extend_from_slice(&[0u8; 20]);
        dxbc.extend_from_slice(&40u32.to_le_bytes());
        dxbc.extend_from_slice(&[7u8; 12]);
        let h = fnv1_64(&dxbc);
        let mut file = vec![1u8, 2, 3];
        file.extend_from_slice(&dxbc);
        file.extend_from_slice(b"DXB");
        let got = scan(&file, &[h]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, dxbc);
    }
}
