//! Shared libraries a mod calls into (RabbitFX's glow, TTLib, ...): another mod's ini with a `namespace =` whose
//! command lists, variables and resources mods name as `CommandList\RabbitFX\Run`, `$\RabbitFX\brightness`,
//! `Resource\RabbitFX\Glowmap`. In the game they sit in XXMI's Mods folder next to the mods. Huss never ships them:
//! the replay links the player's own copy from their XXMI Mods folder into the sandbox, or uses the one in the mod.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

/// The first part of a namespace, lower case (`RabbitFX`, `mods\huss\x` -> `mods`).
fn head(ns: &str) -> String {
    ns.trim().trim_start_matches('\\').split('\\').next().unwrap_or("").to_lowercase()
}

/// The namespaces `texts` name outside themselves, by their first part.
pub fn referenced(texts: &[(String, String)]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (_, t) in texts {
        for line in t.lines().map(str::trim).filter(|l| !l.starts_with(';')) {
            let low = line.to_lowercase();
            for pre in ["commandlist\\", "resource\\", "customshader\\", "$\\"] {
                let mut rest = low.as_str();
                while let Some(at) = rest.find(pre) {
                    let tail = &rest[at + pre.len()..];
                    // `CommandList\RabbitFX\Run`: a namespace and then a name
                    if let Some(end) = tail.find('\\') {
                        let ns = &tail[..end];
                        if !ns.is_empty() && ns.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '.' || c == ' ') {
                            out.insert(ns.trim().to_string());
                        }
                    }
                    rest = tail;
                }
            }
        }
    }
    out
}

/// The namespaces `texts` declare themselves, by their first part.
pub fn provided(texts: &[(String, String)]) -> HashSet<String> {
    texts.iter().filter_map(|(_, t)| crate::mesh::ini_namespace(t)).map(|n| head(&n)).collect()
}

/// The inis under `dir` (to `depth` folders down, switched-off ones left out) with their namespace's first part.
fn namespaces_under(dir: &Path, depth: u32, out: &mut Vec<(String, PathBuf)>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("disabled") {
            continue;
        }
        if p.is_dir() {
            if depth > 0 {
                namespaces_under(&p, depth - 1, out);
            }
        } else if name.ends_with(".ini") && e.metadata().is_ok_and(|m| m.len() < 4 << 20)
            && let Ok(text) = std::fs::read(&p)
            && let Some(ns) = crate::mesh::ini_namespace(&String::from_utf8_lossy(&text))
        {
            out.push((head(&ns), p));
        }
    }
}

/// The namespaces XXMI's own files declare (Core\ZZMI), which every install has.
pub fn core(xxmi: &Path) -> HashSet<String> {
    let mut v = Vec::new();
    namespaces_under(&xxmi.join("Core"), 4, &mut v);
    v.into_iter().map(|x| x.0).collect()
}

/// The folder of the player's own copy of library `ns` in their XXMI Mods folder.
pub fn installed(xxmi: &Path, ns: &str) -> Option<PathBuf> {
    let mods = xxmi.join("Mods");
    let mut v = Vec::new();
    namespaces_under(&mods, 5, &mut v);
    // its own folder, never the Mods folder itself (that would bring every mod in)
    v.into_iter().filter(|(n, _)| n == ns).filter_map(|(_, p)| p.parent().map(Path::to_path_buf)).find(|d| d != &mods)
}

/// A library's name as its mods write it, for notes ("rabbitfx" -> "RabbitFX" when the mod writes it so).
pub fn written(texts: &[(String, String)], ns: &str) -> String {
    for (_, t) in texts {
        if let Some(at) = t.to_lowercase().find(&format!("\\{ns}\\")) {
            if let Some(s) = t.get(at + 1..at + 1 + ns.len()) {
                return s.to_string();
            }
        }
    }
    ns.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_libraries_a_mod_calls() {
        let texts = vec![(
            "Glow/Glow.ini".to_string(),
            "[TextureOverrideKnife]\nhash = 602c545a\n$\\RabbitFX\\brightness = 15\nResource\\RabbitFX\\Glowmap = ref ResourceGlow\nrun = CommandList\\RabbitFX\\Run\n; run = CommandList\\Old\\X\nrun = CommandListSkinTexture\n".to_string(),
        )];
        assert_eq!(referenced(&texts).into_iter().collect::<Vec<_>>(), vec!["rabbitfx"]);
        assert_eq!(written(&texts, "rabbitfx"), "RabbitFX");
        let lib = vec![("RabbitFX/RabbitFX.ini".to_string(), "namespace = RabbitFX\n[CommandListRun]\n".to_string())];
        assert!(provided(&lib).contains("rabbitfx"));
    }
}
