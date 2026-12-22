//! Which game character a mod is for, when its hashes are not ones Huss knows (an agent newer than the asset repo,
//! or a game update that changed the hashes). Knowing it is what brings the parts a mod does not ship (the face,
//! eyes, brows, hair) and the game's skeleton and animations.
//!
//! A mod says it in two ways:
//! - its numbers: to draw over a game mesh, a mod names the game's own index ranges (`match_first_index`,
//!   `match_index_count`), and some tools write the game mesh's vertex count into a section's name
//!   (`TextureOverride<hash>_40_21959_VertexLimitRaise`). These are the game's data, checked against every agent's
//!   meshes (zzz_rigs.json `mesh_sizes`, and `layouts` for an older game version). An `override_vertex_count` is
//!   the mod's own count, the game's only when the part was left as it was, so it counts for less.
//! - its names: modders name the parts after the character (`TextureOverrideRobinBodyA`, a "Phoenix" folder),
//!   by the game's name for it or the English one (zzz_rigs.json `names`, from the game's text). A name that
//!   belongs to more than one character (a family name) says nothing.
//!
//! Numbers that several characters share count for less, numbers most characters have (a 102-index eyebrow) not at
//! all. The answer is the character the evidence points at clearly, or none: a wrong character is worse than none.
//! An outfit wins over its base character only when its own meshes fit the mod better.

use crate::extract::{self, Entry};
use crate::ini::{Ini, Line};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// One fact a mod can give about the game mesh it draws over.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Item {
    /// A submesh: (first index, index count).
    Pair(u32, u32),
    /// A submesh's first index (not 0).
    First(u32),
    /// A submesh's index count.
    Count(u32),
    /// A mesh's vertex count.
    Verts(u32),
}

struct Table {
    /// (Huss's name, game index entry), sorted by name.
    agents: Vec<(&'static str, &'static Entry)>,
    /// Agent -> its character (the game's codename, shared by a character and its outfits).
    group: Vec<usize>,
    groups: usize,
    /// Fact -> the agents whose meshes have it.
    items: HashMap<Item, Vec<usize>>,
    /// A name (lower case, letters and digits) -> the one character it belongs to.
    aliases: HashMap<String, usize>,
}

/// Words every mod's sections use, never taken as a character's name.
const COMMON: [&str; 24] = [
    "body", "hair", "face", "head", "eyes", "eye", "texture", "resource", "merged", "mod", "skin", "outfit", "dress", "weapon", "blend",
    "position", "texcoord", "vertex", "diffuse", "light", "normal", "material", "shadow", "model",
];

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

fn table() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| {
        let mut agents: Vec<(&'static str, &'static Entry)> = extract::entries().collect();
        agents.sort_by_key(|a| a.0);
        let mut codes: Vec<String> = Vec::new();
        let mut group = Vec::new();
        for (_, e) in &agents {
            let c = extract::code_of(&e.avatar).to_lowercase();
            group.push(codes.iter().position(|x| *x == c).unwrap_or_else(|| {
                codes.push(c);
                codes.len() - 1
            }));
        }
        let mut items: HashMap<Item, Vec<usize>> = HashMap::new();
        let mut add = |it: Item, a: usize| {
            let v = items.entry(it).or_default();
            if v.last() != Some(&a) {
                v.push(a);
            }
        };
        let mut names: HashMap<String, HashSet<usize>> = HashMap::new();
        let mut family: HashMap<String, HashSet<usize>> = HashMap::new();
        for (a, (key, e)) in agents.iter().enumerate() {
            let subs = e.layouts.values().flat_map(|l| l.iter().map(|s| (s[0], s[1]))).chain(e.mesh_sizes.values().flat_map(|m| m.subs.iter().map(|s| (s[0], s[1]))));
            for (f, c) in subs {
                add(Item::Pair(f, c), a);
                add(Item::Count(c), a);
                if f > 0 {
                    add(Item::First(f), a);
                }
            }
            for m in e.mesh_sizes.values() {
                add(Item::Verts(m.verts), a);
            }
            // its names: the game's codename, Huss's name, the codename its meshes go by (NuoCha for Nicole), and
            // the English names (a given name, or a full name written as one word)
            let mut own: Vec<String> = vec![norm(extract::code_of(&e.avatar)), norm(key.split('_').next().unwrap_or(key))];
            // the words of a codename are names too, shared with every character whose codename has them
            // ("AriaRobot" and "AriaIdol" are both Aria, "SilverAnby" is an Anby)
            for w in camel_words(extract::code_of(&e.avatar)).into_iter().filter(|w| w.len() >= 3) {
                family.entry(w).or_default().insert(group[a]);
            }
            for r in e.meshes.keys() {
                if let Some((p, rest)) = r.split_once('_')
                    && ["Body", "Face", "Hair"].iter().any(|w| rest.starts_with(w))
                {
                    own.push(norm(p));
                }
            }
            for n in &e.names {
                let words: Vec<&str> = n.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
                if let Some(w) = words.first() {
                    own.push(norm(w));
                }
                own.push(norm(n));
                // a family name is nobody's alone ("Sunbringer": Eldreda, Lindverne and Dracaene)
                for w in words.iter().skip(1) {
                    family.entry(norm(w)).or_default().insert(group[a]);
                }
            }
            for n in own {
                if n.len() >= 3 && !n.chars().all(|c| c.is_ascii_digit()) && !COMMON.contains(&n.as_str()) {
                    names.entry(n).or_default().insert(group[a]);
                }
            }
        }
        for (w, gs) in family {
            names.entry(w).and_modify(|g| g.extend(gs.iter().copied()));
        }
        let aliases = names.into_iter().filter(|(_, g)| g.len() == 1).map(|(n, g)| (n, g.into_iter().next().unwrap())).collect();
        Table { agents, group, groups: codes.len(), items, aliases }
    })
}

/// The characters a piece of a name points at: a word of it that starts with one of a character's names
/// (`robinbodya`, `zzz_robin_hair`), whole for a name of three letters.
fn name_hits(t: &Table, text: &str, out: &mut HashSet<usize>) {
    for seg in text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| s.len() >= 3) {
        let seg = seg.to_ascii_lowercase();
        for end in 3..=seg.len() {
            if let Some(&g) = t.aliases.get(&seg[..end])
                && (end >= 4 || end == seg.len())
            {
                out.insert(g);
            }
        }
    }
}

/// A name's words, split at capitals ("AriaRobot" -> aria, robot; "UIBlock" -> ui, block) and between letters and
/// digits, lower case.
fn camel_words(part: &str) -> Vec<String> {
    let c: Vec<char> = part.chars().collect();
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..=c.len() {
        let cut = i == c.len()
            || (c[i - 1].is_ascii_lowercase() && c[i].is_ascii_uppercase())
            || (c[i - 1].is_ascii_alphabetic() != c[i].is_ascii_alphabetic())
            || (i + 1 < c.len() && c[i - 1].is_ascii_uppercase() && c[i].is_ascii_uppercase() && c[i + 1].is_ascii_lowercase());
        if cut {
            out.push(c[start..i].iter().collect::<String>().to_ascii_lowercase());
            start = i;
        }
    }
    out
}

/// The characters a folder or file name names: one of its words (split at capitals too, as in "RoxyThicc") is a
/// character's name. Whole words only: a folder is free text ("summeretto" is not Sunna's codename "Summer").
fn path_hits(t: &Table, text: &str, out: &mut HashSet<usize>) {
    for part in text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|s| !s.is_empty()) {
        for w in camel_words(part) {
            if let Some(&g) = t.aliases.get(&w) {
                out.insert(g);
            }
        }
    }
}

/// The mod's scores, best first: (agent, total, from its numbers, from its names).
fn scores(ini: &Ini, hint: &str) -> Vec<(&'static str, f32, f32, f32)> {
    let t = table();
    let mut data = vec![0f32; t.agents.len()];
    let mut seen: HashSet<Item> = HashSet::new();
    let mut give = |it: Item, w: f32, data: &mut Vec<f32>| {
        if !seen.insert(it) {
            return;
        }
        let Some(holders) = t.items.get(&it) else { return };
        let groups: HashSet<usize> = holders.iter().map(|&a| t.group[a]).collect();
        if groups.len() > 2 {
            return;
        }
        for &a in holders {
            data[a] += w / groups.len() as f32;
        }
    };
    let has = |it: Item| t.items.contains_key(&it);

    // the numbers
    let mut mod_verts: Vec<u32> = Vec::new();
    let (mut named, mut sec_hits) = (0usize, vec![0usize; t.groups]);
    let mut paths: HashSet<usize> = HashSet::new();
    for s in &ini.sections {
        let lower = s.name.to_ascii_lowercase();
        let num = |k: &str| ini.get(&s.name, k).and_then(|v| v.trim().parse::<u32>().ok());
        if lower.starts_with("textureoverride") {
            let (first, count) = (num("match_first_index"), num("match_index_count"));
            match (first, count) {
                (f, Some(c)) if c > 0 => {
                    let f = f.unwrap_or(0);
                    if has(Item::Pair(f, c)) {
                        give(Item::Pair(f, c), if f > 0 { 3.0 } else if c >= 1000 { 2.0 } else { 1.0 }, &mut data);
                    } else {
                        // a game update moved the submeshes: their counts and starts may still be the game's
                        give(Item::Count(c), 1.0, &mut data);
                        if f > 0 {
                            give(Item::First(f), 2.0, &mut data);
                        }
                    }
                }
                (Some(f), _) if f > 0 => give(Item::First(f), 2.0, &mut data),
                _ => {}
            }
            // `<hash>_<stride>_<vertex count>_VertexLimitRaise`: the game mesh's vertex count
            if let Some(rest) = lower.strip_suffix("_vertexlimitraise") {
                let mut it = rest.rsplit('_');
                if let (Some(n), Some(stride)) = (it.next().and_then(|v| v.parse::<u32>().ok()), it.next().and_then(|v| v.parse::<u32>().ok()))
                    && (8..=128).contains(&stride)
                    && n >= 50
                {
                    give(Item::Verts(n), 2.0, &mut data);
                }
            }
            mod_verts.extend(num("override_vertex_count").filter(|&n| n >= 50));
        }
        // the names of its parts
        let stem = ["textureoverride", "resource"].iter().find_map(|p| lower.strip_prefix(p));
        if let Some(stem) = stem {
            named += 1;
            let mut hit = HashSet::new();
            name_hits(t, stem, &mut hit);
            for g in hit {
                sec_hits[g] += 1;
            }
            // the folders its files are in (a pack's file names start at the mod's root)
            for l in &s.lines {
                if let Line::Set(k, v) = l
                    && k.eq_ignore_ascii_case("filename")
                    && let Some((dir, _)) = v.trim_matches('"').rsplit_once(['/', '\\'])
                {
                    path_hits(t, dir, &mut paths);
                }
            }
        }
    }
    for n in mod_verts {
        give(Item::Verts(n), 1.0, &mut data);
    }
    // the mod's folders and file name
    let hint = hint.rsplit_once('.').filter(|(_, ext)| ext.eq_ignore_ascii_case("ini")).map_or(hint, |(s, _)| s);
    path_hits(t, hint, &mut paths);

    // names: most of its parts, or its folder alone, naming one character
    let mut name = vec![0f32; t.groups];
    for g in 0..t.groups {
        let part = 3.0 * (2.0 * sec_hits[g] as f32 / named.max(1) as f32).min(1.0);
        let path = if paths.len() == 1 && paths.contains(&g) { 1.5 } else { 0.0 };
        name[g] = (part + path).min(3.0);
    }
    let mut order: Vec<usize> = (0..t.groups).collect();
    order.sort_by(|&a, &b| name[b].total_cmp(&name[a]));
    if t.groups > 1 && name[order[1]] > 0.5 * name[order[0]] {
        name.iter_mut().for_each(|n| *n = 0.0);
    } else {
        for &g in &order[1..] {
            name[g] = 0.0;
        }
    }

    let mut out: Vec<(&'static str, f32, f32, f32)> = t.agents.iter().enumerate().map(|(a, (k, _))| (*k, data[a] + name[t.group[a]], data[a], name[t.group[a]])).filter(|s| s.1 > 0.0).collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(b.0)));
    out
}

/// The agent a mod is for, from its numbers and names (see the module's notes); None unless the answer is clear.
/// `hint` is where the ini is (its folders and file name).
pub fn identify(ini: &Ini, hint: &str) -> Option<&'static str> {
    let t = table();
    let s = scores(ini, hint);
    let &(best, total, _, _) = s.first()?;
    let group_of = |k: &str| t.agents.iter().position(|a| a.0 == k).map(|a| t.group[a]);
    let g = group_of(best)?;
    let rival = s.iter().find(|x| group_of(x.0) != Some(g)).map_or(0.0, |x| x.1);
    if total < 3.0 || total - rival < 1.5 {
        return None;
    }
    // the character's base, unless an outfit's own meshes fit better, or fit as well and the mod names the outfit
    // ("IllnessCalledLife" for Pheony_Illness)
    let words: Vec<String> = ini
        .sections
        .iter()
        .map(|x| x.name.as_str())
        .chain([hint])
        .flat_map(|x| x.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| w.len() >= 4)
        .map(str::to_ascii_lowercase)
        .collect();
    let named = |agent: &str| {
        let Some(e) = extract::entry(agent) else { return false };
        let code = extract::code_of(&e.avatar);
        let mut own = vec![norm(e.avatar.rsplit_once(code).map_or("", |x| x.1))];
        own.push(norm(agent.strip_prefix(code).unwrap_or("")));
        own.iter().filter(|w| w.len() >= 4).any(|w| words.iter().any(|x| x.starts_with(w.as_str())))
    };
    s.iter()
        .filter(|x| group_of(x.0) == Some(g) && x.2 >= s[0].2 - 1e-3)
        .min_by_key(|x| {
            let e = extract::entry(x.0);
            (!named(x.0), e.is_some_and(|e| e.base.is_some()), x.0.len(), x.0)
        })
        .map(|x| x.0)
}

/// The character a mod's names alone point at, for a mod whose numbers say nothing (texture-only, a module for
/// another mod): `paths` are its inis' places in the mod, `sections` their section names. The same name rules and
/// bar as `identify`, so only a clear answer.
pub fn by_names(paths: &[&str], sections: &[&str]) -> Option<&'static str> {
    let text: String = sections.iter().filter(|s| !s.contains([']', '\n'])).map(|s| format!("[{s}]\n")).collect();
    let hint: Vec<&str> = paths.iter().map(|p| p.rsplit_once('.').filter(|(_, e)| e.eq_ignore_ascii_case("ini")).map_or(*p, |x| x.0)).collect();
    let ini = Ini::parse(&text);
    let hint = hint.join("/");
    if let Some(a) = identify(&ini, &hint) {
        return Some(a);
    }
    // a mod with no numbers that names one character in its own folders or ini names and nothing else anywhere
    // ("Miyabi-Muramasa FX/MiyabiSword.ini" over [TextureOverrideSword]): that character, the base one
    let t = table();
    let group_of = |k: &str| t.agents.iter().position(|a| a.0 == k).map(|a| t.group[a]);
    let s = scores(&ini, &hint);
    let g = group_of(s.first()?.0)?;
    if s.iter().any(|x| x.2 > 0.0 || group_of(x.0) != Some(g)) || s[0].3 < 1.5 {
        return None;
    }
    s.iter().filter(|x| group_of(x.0) == Some(g)).min_by_key(|x| (extract::entry(x.0).is_some_and(|e| e.base.is_some()), x.0.len(), x.0)).map(|x| x.0)
}

/// Whether the mod's own numbers point at another character than `agent` (named some other way), clearly enough
/// that taking `agent` would be a guess against the data.
pub fn contradicts(ini: &Ini, hint: &str, agent: &str) -> bool {
    let t = table();
    let group_of = |k: &str| t.agents.iter().position(|a| a.0 == k).map(|a| t.group[a]);
    let mut s = scores(ini, hint);
    s.sort_by(|a, b| b.2.total_cmp(&a.2));
    s.first().is_some_and(|x| x.2 >= 2.0 && group_of(x.0) != group_of(agent))
}

/// The best few scores, for diagnostics: "agent total (numbers + names)".
pub fn explain(ini: &Ini, hint: &str) -> String {
    scores(ini, hint).iter().take(5).map(|(a, t, d, n)| format!("{a} {t:.1} ({d:.1}+{n:.1})")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str, hint: &str) -> Option<&'static str> {
        identify(&Ini::parse(text), hint)
    }

    #[test]
    fn a_folder_alone_names_a_mod_with_no_numbers() {
        assert_eq!(by_names(&["Miyabi-Muramasa FX 1.1/MiyabiSword.ini"], &["Constants", "TextureOverrideSword", "TextureOverrideSheath"]), Some("Miyabi"));
        // two characters named: nobody
        assert_eq!(by_names(&["Miyabi and Yanagi/Swords.ini"], &["TextureOverrideSword"]), None);
        assert_eq!(by_names(&["Glow/A.ini"], &["TextureOverrideSword"]), None);
    }

    #[test]
    fn names_come_from_the_game() {
        let t = table();
        let g = |n: &str| t.aliases.get(n).map(|&g| t.agents[t.group.iter().position(|&x| x == g).unwrap()].1.avatar.clone());
        assert_eq!(g("phoenix").as_deref(), Some("Avatar_Female_Size02_Pheony"));
        assert_eq!(g("roxy").as_deref(), Some("Avatar_Female_Size01_Pryce"));
        assert_eq!(g("eldreda").as_deref(), Some("Avatar_Female_Size03_Sunbringer"));
        assert_eq!(g("dracaene").as_deref(), Some("Avatar_Female_Size01_CampusLead"));
        assert_eq!(g("nuocha").as_deref(), Some("Avatar_Female_Size02_Nostradamus"));
        // a family name three characters share is nobody's
        assert_eq!(g("demara"), None);
    }

    #[test]
    fn submeshes_tell_the_character() {
        // Robin's hair as the game has it: two submeshes
        let hair = "[TextureOverrideHairA]\nhash = 130fe8a9\nmatch_first_index = 0\nmatch_index_count = 4329\n\
                    [TextureOverrideHairB]\nhash = 130fe8a9\nmatch_first_index = 4329\nmatch_index_count = 24033\n";
        assert_eq!(id(hair, "mod/x.ini"), Some("Robin"));
        // Eldreda's body and coat, whole meshes (first index 0)
        let body = "[TextureOverrideABodyA]\nhash = 31c1e79c\nmatch_first_index = 0\nmatch_index_count = 50724\n\
                    [TextureOverrideACapeA]\nhash = deeb209c\nmatch_first_index = 0\nmatch_index_count = 19665\n";
        assert_eq!(id(body, "x.ini"), Some("Sunbringer"));
        // Roxy's body, hair and glasses
        let roxy = "[TextureOverrideXBodyA]\nhash = d5e1e7ff\nmatch_first_index = 0\nmatch_index_count = 61305\n\
                    [TextureOverrideXHairB]\nhash = 4e6e989e\nmatch_first_index = 11700\nmatch_index_count = 3204\n";
        assert_eq!(id(roxy, "x.ini"), Some("Pryce"));
    }

    #[test]
    fn names_tell_the_character_when_the_numbers_do_not() {
        let phoenix = "[TextureOverridePhoenixBodyBlend]\nhash = 0fc8027f\n[TextureOverridePhoenixBodyVertexLimitRaise]\nhash = 4ac4d074\noverride_vertex_count = 36050\n\
                       [TextureOverridePhoenixBodyIB]\nhash = 9040e2c4\n[TextureOverridePhoenixBodyA]\nhash = 9040e2c4\nmatch_first_index = 0\n\
                       [ResourcePhoenixBodyPosition]\nfilename = PhoenixBodyPosition.buf\n[ResourcePhoenixBodyAIB]\nfilename = PhoenixBodyA.ib\n";
        assert_eq!(id(phoenix, "Goth Leotard Phoenix NSFW/Phoenix.ini"), Some("Pheony"));
        // the folder alone with numbers that fit (a merged mod's sections have no names)
        let merged = "[TextureOverrideMerged003]\nhash = e7d37ae7\nmatch_first_index = 0\nmatch_index_count = 62316\n";
        assert_eq!(id(merged, "imgiogio-robin summeretto repair/robin/Merged.ini"), Some("Robin"));
    }

    #[test]
    fn unclear_is_none() {
        // nothing but a first index of 0 and no names
        assert_eq!(id("[TextureOverrideFooA]\nhash = 12345678\nmatch_first_index = 0\n", "mods/foo.ini"), None);
        // the names say one character, a number another (Lycaon's face starts a submesh at 10170)
        let mixed = "[TextureOverridePhoenixA]\nhash = 1\nmatch_first_index = 0\n[TextureOverridePhoenixB]\nhash = 1\nmatch_first_index = 10170\n";
        assert_eq!(id(mixed, "x.ini"), None);
        // a name in a part's name is not a word inside another word ("variant" is not Aria)
        let mut hits = HashSet::new();
        name_hits(table(), "variant_highlighter_otherwise", &mut hits);
        assert!(hits.is_empty(), "{hits:?}");
    }

    #[test]
    fn an_outfit_the_mod_names_wins_a_tie() {
        // Robin's body is Robin_Cosmic's too: the base, unless the mod names the outfit
        let body = "[TextureOverrideXBodyA]\nhash = e7d37ae7\nmatch_first_index = 0\nmatch_index_count = 62316\n";
        assert_eq!(id(body, "Robin/x.ini"), Some("Robin"));
        assert_eq!(id(body, "Robin_Cosmic/x.ini"), Some("Robin_Cosmic"));
    }

    #[test]
    fn outfits_resolve_to_the_base() {
        // base Robin's body: Robin, not Robin_Cosmic (which keeps Robin's meshes too)
        let body = "[TextureOverrideRobinBodyA]\nhash = e7d37ae7\nmatch_first_index = 0\nmatch_index_count = 62316\n";
        assert_eq!(id(body, "Robin/Robin.ini"), Some("Robin"));
    }
}
