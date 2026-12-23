//! A mod's looks for the replay: which of its keys to press, and how often, so XXMI shows each look. Nothing per mod.
//!
//! The toggle rule (spike S2):
//! - a `[Key*]` section (not `hold`, not a mouse button) whose effect (its own `$var` assignments, and those of the
//!   command lists it reaches through `run =`, followed through) changes a variable away from its `global` value,
//!   where that variable is tested in an `if` / `elif` of a `[TextureOverride*]` section (falling back to variables
//!   tested in other sections);
//! - when the key has a `condition =` that the starting state fails (`$menu == 1`), the key that makes it true (the
//!   mod's menu) is pressed first, and again afterwards, so the picture shows the mod's starting UI state. The
//!   starting state is the `global` values plus constant assignments made in `[TextureOverride*]` sections (true as
//!   soon as the character is drawn);
//! - ranked by the fewest such presses, then file order; one toggle per key.
//!
//! A look is reached by pressing: the keys are simulated (cycle, toggle and activate keys, 3DMigoto's smart cycles,
//! command lists with `if` / `else`) to know each key's values and how many presses reach one.

use crate::ini::{self, Ini, Line, Toggle};
use std::collections::{HashMap, HashSet};

/// One ini of the mod as XXMI loads it.
pub struct ModIni {
    /// Where it is in the mod.
    pub rel: String,
    pub ini: Ini,
    /// Its namespace, lower case (`namespace =`, else its path in the sandbox's Mods folder, as XXMI names it).
    pub ns: String,
    /// The variables it declares (`global $x`, `global persist $x = 1` in [Constants]), by global name.
    pub declared: HashSet<String>,
}

impl ModIni {
    pub fn new(rel: &str, text: &str) -> ModIni {
        let ns = crate::mesh::ini_namespace(text).unwrap_or_else(|| format!("mods\\huss\\{rel}")).to_lowercase().replace('/', "\\");
        // as XXMI reads [Constants]: a line whose first words are `global` / `persist` declares the variable after
        let mut declared = HashSet::new();
        let mut in_constants = false;
        for line in text.lines().map(str::trim) {
            if line.starts_with('[') {
                in_constants = line.trim_matches(['[', ']']).trim().eq_ignore_ascii_case("constants");
                continue;
            }
            if !in_constants {
                continue;
            }
            let decl = line.split('=').next().unwrap_or("").to_lowercase();
            let words: Vec<&str> = decl.split_whitespace().collect();
            if let [flags @ .., var] = &words[..]
                && var.starts_with('$')
                && flags.contains(&"global")
                && flags.iter().all(|f| matches!(*f, "global" | "persist"))
            {
                declared.insert(global(&ns, var));
            }
        }
        ModIni { rel: rel.to_string(), ini: Ini::parse(text), ns, declared }
    }
}

/// Whether XXMI takes a key's `condition`: it refuses one naming a variable no ini declares ("Invalid condition"
/// in its log) and the key then works without it.
fn condition_holds_up(inis: &[ModIni], ns: &str, cond: &str) -> bool {
    let lower = cond.to_lowercase();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find('$') {
        let tail = &rest[at + 1..];
        let end = tail.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '\\')).unwrap_or(tail.len());
        let var = global(ns, &tail[..end]);
        if !inis.iter().any(|m| m.declared.contains(&var)) {
            return false;
        }
        rest = &tail[end..];
    }
    true
}

/// The key a toggle presses: its virtual keys (with modifiers) and the presses that open its gate first.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyPress {
    pub ini: usize,
    pub section: String,
    pub vks: Vec<u8>,
    pub pre: Vec<Vec<u8>>,
}

/// A look the mod can switch: the toggle shown (its `var` unique among the mod's) and the key that switches it.
#[derive(Debug, Clone)]
pub struct KeyToggle {
    pub toggle: Toggle,
    /// The variable as the simulation names it (`<namespace>\<var>`).
    pub global_var: String,
    pub key: KeyPress,
}

fn vk_of(tok: &str) -> Option<u8> {
    let t = tok.trim().to_lowercase();
    let t = t.strip_prefix("vk_").unwrap_or(&t);
    let named: &[(&str, u8)] = &[
        ("lbutton", 1), ("rbutton", 2), ("mbutton", 4), ("xbutton1", 5), ("xbutton2", 6), ("back", 8), ("backspace", 8), ("tab", 9), ("clear", 12),
        ("return", 13), ("enter", 13), ("shift", 16), ("control", 17), ("ctrl", 17), ("menu", 18), ("alt", 18), ("pause", 19), ("capital", 20),
        ("capslock", 20), ("escape", 27), ("esc", 27), ("space", 32), ("prior", 33), ("next", 34), ("pgup", 33), ("pgdn", 34), ("page_up", 33),
        ("page_down", 34), ("pageup", 33), ("pagedown", 34), ("end", 35), ("home", 36), ("left", 37), ("up", 38), ("right", 39), ("down", 40),
        ("insert", 45), ("ins", 45), ("delete", 46), ("del", 46), ("multiply", 106), ("add", 107), ("separator", 108), ("subtract", 109),
        ("decimal", 110), ("divide", 111), ("lshift", 160), ("rshift", 161), ("lcontrol", 162), ("rcontrol", 163), ("lctrl", 162),
        ("rctrl", 163), ("lmenu", 164), ("rmenu", 165), ("lalt", 164), ("ralt", 165), ("oem_1", 0xBA), ("oem_plus", 0xBB),
        ("oem_comma", 0xBC), ("oem_minus", 0xBD), ("oem_period", 0xBE), ("oem_2", 0xBF), ("oem_3", 0xC0), ("oem_4", 0xDB), ("oem_5", 0xDC),
        ("oem_6", 0xDD), ("oem_7", 0xDE), ("oem_102", 0xE2),
    ];
    if let Some((_, v)) = named.iter().find(|(n, _)| *n == t) {
        return Some(*v);
    }
    if let Some(n) = t.strip_prefix("numpad").and_then(|n| n.parse::<u8>().ok()).filter(|n| *n <= 9) {
        return Some(0x60 + n);
    }
    if let Some(n) = t.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some(0x6F + n);
    }
    if let Some(h) = t.strip_prefix("0x") {
        return u8::from_str_radix(h, 16).ok();
    }
    let mut c = t.chars();
    match (c.next(), c.next()) {
        (Some(ch), None) if ch.is_ascii_alphanumeric() => Some(ch.to_ascii_uppercase() as u8),
        // a key written as its character (`key = /`): the US layout's key for it, as 3DMigoto reads it
        (Some(ch), None) => match ch {
            ';' => Some(0xBA),
            '=' => Some(0xBB),
            ',' => Some(0xBC),
            '-' => Some(0xBD),
            '.' => Some(0xBE),
            '/' => Some(0xBF),
            '`' => Some(0xC0),
            '[' => Some(0xDB),
            '\\' => Some(0xDC),
            ']' => Some(0xDD),
            '\'' => Some(0xDE),
            _ => None,
        },
        _ => None,
    }
}

/// A `key =` value's keys: its key and modifiers (`no_*` and controller buttons dropped). None when one is unknown.
pub fn parse_keys(v: &str) -> Option<Vec<u8>> {
    let toks: Vec<&str> = v.split_whitespace().filter(|t| !t.to_lowercase().starts_with("no_") && !t.to_lowercase().starts_with("xb_")).collect();
    if toks.is_empty() {
        return None;
    }
    toks.iter().map(|t| vk_of(t)).collect()
}

fn num(s: &str) -> Option<f64> {
    s.trim().parse().ok()
}

/// A variable named in ini `ns`: `$x` -> `ns\x`, `$\other\x` -> `other\x`.
fn global(ns: &str, v: &str) -> String {
    let v = v.trim().trim_start_matches('$').to_lowercase();
    match v.strip_prefix('\\') {
        Some(rest) => rest.to_string(),
        None => format!("{ns}\\{v}"),
    }
}

/// The assigned variable of a `key` (`$x`, `global persist $x`), when it is one.
fn assigned(k: &str) -> Option<String> {
    k.trim().to_lowercase().split_whitespace().last().filter(|w| w.starts_with('$')).map(str::to_string)
}

fn is_run(k: &str) -> bool {
    let k = k.trim().to_lowercase();
    k == "run" || k.ends_with(" run")
}

/// The section a `run =` names: the ini's own first, then `\ns\Name` / `CommandList\ns\Name` of another.
fn find_section<'a>(inis: &'a [ModIni], i: usize, name: &str) -> Option<(usize, &'a [Line])> {
    let n = name.trim();
    if let Some(s) = inis[i].ini.section(n) {
        return Some((i, &s.lines));
    }
    let low = n.to_lowercase();
    for (j, m) in inis.iter().enumerate() {
        for s in &m.ini.sections {
            let sl = s.name.to_lowercase();
            let kind = ["commandlist", "customshader"].iter().find(|k| sl.starts_with(**k));
            let a = format!("\\{}\\{sl}", m.ns);
            let b = kind.map(|k| format!("{k}\\{}\\{}", m.ns, &sl[k.len()..]));
            if low == a || b.is_some_and(|b| low == b) {
                return Some((j, &s.lines));
            }
        }
    }
    None
}

struct Key {
    ini: usize,
    section: String,
    vks: Vec<u8>,
    kind: String,
    condition: Option<String>,
    wrap: bool,
    smart: bool,
    /// (global var, values as written)
    sets: Vec<(String, Vec<String>)>,
    runs: Vec<String>,
}

/// The state the simulation keeps: variables by global name, cycle positions and toggles' saved values per key.
#[derive(Clone, Default)]
struct Sim {
    vars: HashMap<String, f64>,
    cycle: HashMap<usize, i32>,
    toggled: HashMap<usize, Vec<(String, f64)>>,
}

impl Sim {
    /// The variables as ini `ns` sees them (its own by plain name, every one as `\ns\x`).
    fn view(&self, ns: &str) -> HashMap<String, f64> {
        let mut m = HashMap::with_capacity(self.vars.len() * 2);
        let pre = format!("{ns}\\");
        for (k, v) in &self.vars {
            if let Some(own) = k.strip_prefix(&pre) {
                m.insert(own.to_string(), *v);
            }
            m.insert(format!("\\{k}"), *v);
        }
        m
    }

    fn eval(&self, ns: &str, expr: &str) -> Option<f64> {
        ini::value(expr, &self.view(ns))
    }

    fn get(&self, var: &str) -> f64 {
        self.vars.get(var).copied().unwrap_or(0.0)
    }

    /// Runs a command list's lines (assignments, `if` blocks, `run =`). `post`: whether its `post` lines run too
    /// (not in a frame's [Present]: they run after the frame, and the draws set those variables again first).
    fn run(&mut self, inis: &[ModIni], i: usize, lines: &[Line], depth: u32, post: bool) {
        if depth > 8 {
            return;
        }
        let ns = inis[i].ns.clone();
        // per open block: (this branch runs, some branch of it ran)
        let mut stack: Vec<(bool, bool)> = Vec::new();
        let on = |st: &[(bool, bool)]| st.iter().all(|x| x.0);
        for l in lines {
            match l {
                Line::If(c) => {
                    let t = on(&stack) && self.eval(&ns, c).is_some_and(|v| v != 0.0);
                    stack.push((t, t));
                }
                Line::ElseIf(c) => {
                    if let Some(top) = stack.pop() {
                        let t = on(&stack) && !top.1 && self.eval(&ns, c).is_some_and(|v| v != 0.0);
                        stack.push((t, top.1 || t));
                    }
                }
                Line::Else => {
                    if let Some(top) = stack.pop() {
                        let t = on(&stack) && !top.1;
                        stack.push((t, true));
                    }
                }
                Line::EndIf => {
                    stack.pop();
                }
                Line::Set(k, _) if !post && k.trim().to_lowercase().starts_with("post ") => {}
                Line::Set(k, v) if on(&stack) => {
                    if let Some(var) = assigned(k) {
                        if let Some(x) = self.eval(&ns, v) {
                            self.vars.insert(global(&ns, &var), x);
                        }
                    } else if is_run(k)
                        && let Some((j, ls)) = find_section(inis, i, v)
                    {
                        self.run(inis, j, ls, depth + 1, post);
                    }
                }
                _ => {}
            }
        }
    }

    /// One press of `keys[k]`, as XXMI handles it, and a frame after it.
    fn press(&mut self, inis: &[ModIni], keys: &[Key], k: usize) {
        self.press_only(inis, keys, k);
        self.frame(inis);
    }

    /// What each frame runs: the mods' [Present] lines (`post` ones run after the frame's draws, which set them
    /// again: left out). Mods work out flags there from their toggles ("$draw_wings = 1 if $wings == 1").
    fn frame(&mut self, inis: &[ModIni]) {
        for (i, m) in inis.iter().enumerate() {
            for s in m.ini.sections.iter().filter(|s| s.name.eq_ignore_ascii_case("present")) {
                self.run(inis, i, &s.lines, 1, false);
            }
        }
    }

    fn press_only(&mut self, inis: &[ModIni], keys: &[Key], k: usize) {
        let key = &keys[k];
        let ns = inis[key.ini].ns.clone();
        if let Some(c) = &key.condition
            && self.eval(&ns, c) == Some(0.0)
        {
            return;
        }
        let apply = |sim: &mut Sim, i: usize| {
            for (var, vals) in &key.sets {
                if let Some(x) = vals.get(i.min(vals.len().saturating_sub(1))).and_then(|v| sim.eval(&ns, v)) {
                    sim.vars.insert(var.clone(), x);
                }
            }
        };
        match key.kind.as_str() {
            "cycle" => {
                let n = key.sets.iter().map(|s| s.1.len()).max().unwrap_or(0);
                if n > 0 {
                    let mut cur = *self.cycle.get(&k).unwrap_or(&-1);
                    // a smart cycle first finds the preset the variables now match
                    let matches = |sim: &Sim, i: usize| {
                        key.sets.iter().filter(|s| s.1.len() > i).all(|(var, vals)| sim.eval(&ns, &vals[i]).is_some_and(|x| (sim.get(var) - x).abs() < 1e-9))
                    };
                    if key.smart
                        && !(cur >= 0 && matches(self, cur as usize))
                        && let Some(i) = (0..n).find(|&i| matches(self, i))
                    {
                        cur = i as i32;
                    }
                    cur = if cur < 0 {
                        0
                    } else if key.wrap {
                        (cur + 1) % n as i32
                    } else {
                        (cur + 1).min(n as i32 - 1)
                    };
                    self.cycle.insert(k, cur);
                    apply(self, cur as usize);
                }
            }
            "toggle" => {
                if let Some(saved) = self.toggled.remove(&k) {
                    for (var, v) in saved {
                        self.vars.insert(var, v);
                    }
                    return;
                }
                let saved = key.sets.iter().map(|(var, _)| (var.clone(), self.get(var))).collect();
                self.toggled.insert(k, saved);
                apply(self, 0);
            }
            _ => apply(self, 0),
        }
        for r in &key.runs {
            if let Some((j, ls)) = find_section(inis, key.ini, r) {
                self.run(inis, j, ls, 1, true);
            }
        }
    }
}

/// Every assignment some lines make, `run =` followed: (global var, value when a plain number).
fn effects(inis: &[ModIni], i: usize, lines: &[Line], seen: &mut HashSet<String>, out: &mut HashMap<String, Vec<Option<f64>>>) {
    let ns = &inis[i].ns;
    for l in lines {
        let Line::Set(k, v) = l else { continue };
        if let Some(var) = assigned(k) {
            out.entry(global(ns, &var)).or_default().extend(v.split(',').map(num));
        } else if is_run(k)
            && seen.insert(v.trim().to_lowercase())
            && let Some((j, ls)) = find_section(inis, i, v)
        {
            effects(inis, j, ls, seen, out);
        }
    }
}

/// What a key sets, its command lists followed.
fn key_effects(inis: &[ModIni], key: &Key) -> HashMap<String, Vec<Option<f64>>> {
    let mut eff: HashMap<String, Vec<Option<f64>>> = HashMap::new();
    for (var, vals) in &key.sets {
        eff.entry(var.clone()).or_default().extend(vals.iter().map(|v| num(v)));
    }
    let mut seen = HashSet::new();
    for r in &key.runs {
        if seen.insert(r.trim().to_lowercase())
            && let Some((j, ls)) = find_section(inis, key.ini, r)
        {
            effects(inis, j, ls, &mut seen, &mut eff);
        }
    }
    eff
}

/// The `global` values of every ini (`[Constants]`, and `global $x = 1` written elsewhere).
fn globals(inis: &[ModIni]) -> Sim {
    let mut sim = Sim::default();
    for m in inis {
        for s in &m.ini.sections {
            for l in &s.lines {
                if let Line::Set(k, v) = l
                    && let Some(var) = assigned(k)
                    && (s.name.eq_ignore_ascii_case("constants") || k.trim().to_lowercase().starts_with("global"))
                {
                    sim.vars.entry(global(&m.ns, &var)).or_insert(num(v).unwrap_or(0.0));
                }
            }
        }
    }
    sim
}

/// The starting state: the `global` values, then constant assignments in [TextureOverride*] sections.
fn start_state(inis: &[ModIni]) -> Sim {
    let mut sim = globals(inis);
    for (i, m) in inis.iter().enumerate() {
        for s in m.ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("textureoverride")) {
            let mut eff = HashMap::new();
            effects(inis, i, &s.lines, &mut HashSet::new(), &mut eff);
            for (var, vals) in eff {
                if let [Some(x)] = vals[..] {
                    sim.vars.insert(var, x);
                }
            }
        }
    }
    // and as the first frame leaves it
    sim.frame(inis);
    sim
}

fn keys_of(inis: &[ModIni]) -> Vec<Key> {
    let mut out = Vec::new();
    for (i, m) in inis.iter().enumerate() {
        for s in &m.ini.sections {
            if !s.name.to_lowercase().starts_with("key") {
                continue;
            }
            let mut kv: HashMap<String, String> = HashMap::new();
            let mut sets = Vec::new();
            let mut runs = Vec::new();
            for l in &s.lines {
                let Line::Set(k, v) = l else { continue };
                let kl = k.trim().to_lowercase();
                if kl.starts_with('$') {
                    sets.push((global(&m.ns, &kl), v.split(',').map(|x| x.trim().to_string()).collect::<Vec<_>>()));
                } else if kl == "run" {
                    runs.push(v.trim().to_string());
                } else {
                    kv.entry(kl).or_insert_with(|| v.clone());
                }
            }
            let kind = kv.get("type").map(|t| t.trim().to_lowercase()).unwrap_or_else(|| "activate".into());
            if kind == "hold" {
                continue;
            }
            let Some(vks) = kv.get("key").and_then(|k| parse_keys(k)) else { continue };
            if vks.iter().any(|v| matches!(v, 1 | 2 | 4 | 5 | 6)) {
                continue;
            }
            let flag = |k: &str, d: bool| kv.get(k).map_or(d, |v| !matches!(v.trim().to_lowercase().as_str(), "0" | "false" | "no"));
            let condition = kv.get("condition").filter(|c| condition_holds_up(inis, &m.ns, c)).cloned();
            out.push(Key { ini: i, section: s.name.clone(), vks, kind, condition, wrap: flag("wrap", true), smart: flag("smart", true), sets, runs });
        }
    }
    out
}

/// The `$v == N` / `$v != N` clauses of a condition joined by `&&`: (global var, ==, N). None when it has others.
fn clauses(ns: &str, cond: &str) -> Option<Vec<(String, bool, f64)>> {
    if cond.contains("||") {
        return None;
    }
    cond.split("&&")
        .map(|c| {
            let c = c.trim().trim_start_matches('(').trim_end_matches(')').trim();
            let (l, eq, r) = if let Some((l, r)) = c.split_once("==") {
                (l, true, r)
            } else if let Some((l, r)) = c.split_once("!=") {
                (l, false, r)
            } else {
                return None;
            };
            let l = l.trim();
            if !l.starts_with('$') {
                return None;
            }
            Some((global(ns, l), eq, num(r)?))
        })
        .collect()
}

/// The keys to press first so `keys[k]`'s condition holds from `st` (each opener's own gate opened before it).
/// None when out of reach.
fn openers(inis: &[ModIni], keys: &[Key], effs: &[HashMap<String, Vec<Option<f64>>>], k: usize, st: &Sim, depth: u32) -> Option<Vec<usize>> {
    let key = &keys[k];
    let Some(cond) = &key.condition else { return Some(Vec::new()) };
    let ns = &inis[key.ini].ns;
    if st.eval(ns, cond).is_some_and(|v| v != 0.0) {
        return Some(Vec::new());
    }
    if depth > 2 {
        return None;
    }
    let mut st = st.clone();
    let mut need = Vec::new();
    for (var, eq, n) in clauses(ns, cond)? {
        if ((st.get(&var) - n).abs() < 1e-9) == eq {
            continue;
        }
        if !eq {
            return None;
        }
        let mut got = None;
        for j in (0..keys.len()).filter(|&j| j != k) {
            if effs[j].get(&var).is_some_and(|v| v.iter().flatten().any(|x| (x - n).abs() < 1e-9))
                && let Some(mut sub) = openers(inis, keys, effs, j, &st, depth + 1)
            {
                sub.push(j);
                got = Some(sub);
                break;
            }
        }
        need.extend(got?);
        st.vars.insert(var, n);
    }
    Some(need)
}

/// The toggles of a mod's inis (`inis`, as XXMI loads them), in rank order, each with the key that switches it.
pub fn toggles(inis: &[ModIni]) -> Vec<KeyToggle> {
    let keys = keys_of(inis);
    let start = start_state(inis);
    let init = globals(inis);
    // variables tested in an if of a [TextureOverride*] section or a command list it runs (where mods draw their
    // parts: "run = CommandList_Draw_Wings"), and of any other section
    let (mut tested_to, mut tested_other) = (HashSet::new(), HashSet::new());
    let mut drawn: Vec<(usize, &[Line])> = Vec::new();
    for (i, m) in inis.iter().enumerate() {
        drawn.extend(m.ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("textureoverride")).map(|s| (i, s.lines.as_slice())));
    }
    let mut seen: HashSet<*const Line> = drawn.iter().map(|d| d.1.as_ptr()).collect();
    let mut at = 0;
    while at < drawn.len() {
        let (i, lines) = drawn[at];
        at += 1;
        for l in lines {
            if let Line::Set(k, v) = l
                && is_run(k)
                && let Some((j, ls)) = find_section(inis, i, v)
                && seen.insert(ls.as_ptr())
            {
                drawn.push((j, ls));
            }
        }
    }
    for m in inis {
        for s in &m.ini.sections {
            let to = seen.contains(&s.lines.as_ptr());
            for l in &s.lines {
                if let Line::If(c) | Line::ElseIf(c) = l {
                    for w in c.split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '\\' || ch == '.')).filter(|w| w.starts_with('$')) {
                        (if to { &mut tested_to } else { &mut tested_other }).insert(global(&m.ns, w));
                    }
                }
            }
        }
    }
    let effs: Vec<_> = keys.iter().map(|k| key_effects(inis, k)).collect();
    // the variables each key moves away from their global value (a key that only puts them back is a reset)
    let mut changed: Vec<Vec<String>> = effs
        .iter()
        .map(|eff| {
            let mut v: Vec<String> = eff.iter().filter(|(var, vals)| vals.iter().any(|x| x.is_none_or(|x| (x - init.get(var)).abs() > 1e-9))).map(|(v, _)| v.clone()).collect();
            v.sort();
            v
        })
        .collect();
    // and those the next frame moves because of the press: a key that only raises a request flag ("$earsup = 1")
    // which the mod's [Present] turns into the option ("if $earsup == 1: $ears = $ears + 1; $earsup = 0"). Measured
    // against a frame without the press, so what [Present] does on its own (timers) does not count. Only a request
    // the frame used up counts: every variable the key sets is back where it was (a key whose own variable stays, a
    // menu it opens or an option it sets, is read from that variable as before).
    for k in 0..keys.len() {
        if keys[k].sets.is_empty() {
            continue;
        }
        let Some(pre) = openers(inis, &keys, &effs, k, &start, 0) else { continue };
        let mut base = start.clone();
        for &p in &pre {
            base.press(inis, &keys, p);
        }
        let mut with = base.clone();
        base.frame(inis);
        with.press(inis, &keys, k);
        if keys[k].sets.iter().any(|(var, _)| (with.get(var) - base.get(var)).abs() > 1e-9) {
            continue;
        }
        let mut more: Vec<String> = with.vars.iter().filter(|(var, x)| (base.get(var) - **x).abs() > 1e-9 && !changed[k].contains(var)).map(|(v, _)| v.clone()).collect();
        more.sort();
        changed[k].extend(more);
    }
    // a variable other keys wait on is a menu's state (open, page, cursor), not an option, when it draws nothing
    // (every key section counts: mouse and hold keys too)
    let gates: HashSet<String> = inis
        .iter()
        .enumerate()
        .flat_map(|(i, m)| m.ini.sections.iter().filter(|s| s.name.to_lowercase().starts_with("key")).filter_map(move |s| m.ini.get(&s.name, "condition").map(|c| (i, c))))
        .flat_map(|(i, c)| c.split(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$' || ch == '\\' || ch == '.')).filter(|w| w.starts_with('$')).map(|w| global(&inis[i].ns, w)).collect::<Vec<_>>())
        .collect();
    let tested_other: HashSet<String> = tested_other.into_iter().filter(|v| !gates.contains(v)).collect();
    let mut picked: Vec<(usize, Vec<usize>, Vec<String>)> = Vec::new();
    // (found among the variables no part's draw tests: a fraction there is a position or a timer)
    let mut fallback = false;
    for pool in [&tested_to, &tested_other] {
        let mut cands: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        for (k, ch) in changed.iter().enumerate() {
            if ch.iter().any(|v| pool.contains(v))
                && let Some(pre) = openers(inis, &keys, &effs, k, &start, 0)
            {
                cands.push((pre.len(), k, pre));
            }
        }
        cands.sort_by_key(|c| (c.0, c.1));
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        for (_, k, pre) in cands {
            if seen.insert(keys[k].vks.clone()) {
                // its own variables first, then those of its command lists
                let mut vars: Vec<String> = keys[k].sets.iter().map(|s| s.0.clone()).filter(|v| changed[k].contains(v)).collect();
                vars.extend(changed[k].iter().filter(|v| !vars.contains(v)).cloned().collect::<Vec<_>>());
                vars.retain(|v| pool.contains(v));
                picked.push((k, pre, vars));
            }
        }
        if !picked.is_empty() {
            fallback = std::ptr::eq(pool, &tested_other);
            break;
        }
    }
    let mut out: Vec<KeyToggle> = Vec::new();
    // the values a variable goes through as the key is pressed again and again from `from`
    let cycle = |from: &Sim, k: usize, pre: &[usize], var: &str| -> Vec<f64> {
        let mut sim = from.clone();
        let mut vals = vec![sim.get(var)];
        for _ in 0..24 {
            for &p in pre {
                sim.press(inis, &keys, p);
            }
            sim.press(inis, &keys, k);
            for &p in pre.iter().rev() {
                sim.press(inis, &keys, p);
            }
            let x = sim.get(var);
            if !vals.iter().any(|v| (v - x).abs() < 1e-9) {
                vals.push(x);
            }
        }
        vals
    };
    let mut later: Vec<(usize, Vec<usize>, Vec<String>)> = Vec::new();
    for round in 0..2 {
        let todo = if round == 0 { picked.clone() } else { std::mem::take(&mut later) };
        // the states the toggles found so far reach (a sub-toggle works only in another's mode: Aria's robot eyes
        // only once her robot form is on, its command list putting them back otherwise)
        let mut froms: Vec<Sim> = vec![start.clone()];
        if round == 1 {
            for t in &out {
                let Some(k) = keys.iter().position(|x| x.ini == t.key.ini && x.section == t.key.section) else { continue };
                let pre: Vec<usize> = t.key.pre.iter().filter_map(|vks| keys.iter().position(|x| &x.vks == vks)).collect();
                for &v in t.toggle.values.iter().filter(|v| (**v - t.toggle.start).abs() > 1e-9) {
                    let mut sim = start.clone();
                    for _ in 0..32 {
                        if (sim.get(&t.global_var) - v).abs() < 1e-9 {
                            break;
                        }
                        for &p in &pre {
                            sim.press(inis, &keys, p);
                        }
                        sim.press(inis, &keys, k);
                        for &p in pre.iter().rev() {
                            sim.press(inis, &keys, p);
                        }
                    }
                    if (sim.get(&t.global_var) - v).abs() < 1e-9 {
                        froms.push(sim);
                    }
                }
            }
        }
        for (k, pre, vars) in todo {
            let mut best: Option<(String, Vec<f64>)> = None;
            // on a tie, a flag named after the key's own variable ($robot -> $draw_robot) over the others it moves
            let own: Vec<String> = keys[k].sets.iter().map(|s| s.0.rsplit('\\').next().unwrap_or("").to_string()).filter(|n| n.len() >= 3).collect();
            let named = |v: &str| own.iter().any(|o| v.rsplit('\\').next().unwrap_or("").contains(o.as_str()));
            for from in &froms {
                for var in &vars {
                    let mut vals = cycle(from, k, &pre, var);
                    // the value it has from the start comes first
                    let s0 = start.get(var);
                    if !vals.iter().any(|v| (v - s0).abs() < 1e-9) {
                        vals.insert(0, s0);
                    }
                    if vals.len() > 1 && best.as_ref().is_none_or(|b| vals.len() > b.1.len() || (vals.len() == b.1.len() && named(var) && !named(&b.0))) {
                        best = Some((var.clone(), vals));
                    }
                }
                if best.is_some() {
                    break;
                }
            }
            let Some((gvar, values)) = best else {
                if round == 0 {
                    later.push((k, pre, vars));
                }
                continue;
            };
            if fallback && values.iter().any(|v| v.fract().abs() > 1e-9) {
                continue;
            }
            if out.iter().any(|t| t.global_var == gvar) {
                continue;
            }
            let key = &keys[k];
            // named by the ini the variable lives in
            let (host, local) = match inis.iter().filter(|x| gvar.starts_with(&format!("{}\\", x.ns))).max_by_key(|x| x.ns.len()) {
                Some(x) => (&x.ini, gvar[x.ns.len() + 1..].to_string()),
                None => (&inis[key.ini].ini, gvar.rsplit('\\').next().unwrap_or(&gvar).to_string()),
            };
            let start_v = start.get(&gvar);
            let t = Toggle { var: local, label: inis[key.ini].ini.key_label(&key.section), start: start_v, values, names: Vec::new() };
            let Some(mut t) = host.name_toggles(vec![t]).pop() else { continue };
            t.start = start_v;
            out.push(KeyToggle {
                toggle: t,
                global_var: gvar,
                key: KeyPress { ini: key.ini, section: key.section.clone(), vks: key.vks.clone(), pre: pre.iter().map(|&p| keys[p].vks.clone()).collect() },
            });
        }
    }
    // a variable name two inis share is told apart by its ini
    let names: Vec<String> = out.iter().map(|t| t.toggle.var.clone()).collect();
    for t in out.iter_mut() {
        if names.iter().filter(|n| **n == t.toggle.var).count() > 1 {
            t.toggle.var = format!("{}@{}", t.toggle.var, t.key.ini);
        }
    }
    out
}

/// The presses that take toggle `t` from where `sim` is to `want` (tried on a copy: none when it does not get there,
/// as for a sub-toggle whose mode is off). `sim` is moved on when it does.
fn reach(inis: &[ModIni], keys: &[Key], sim: &mut Sim, t: &KeyToggle, want: f64) -> Option<Vec<Vec<u8>>> {
    let k = keys.iter().position(|k| k.ini == t.key.ini && k.section == t.key.section)?;
    let pre: Vec<usize> = t.key.pre.iter().filter_map(|vks| keys.iter().position(|k| &k.vks == vks)).collect();
    let mut try_sim = sim.clone();
    let mut out = Vec::new();
    let mut n = 0;
    while (try_sim.get(&t.global_var) - want).abs() > 1e-9 && n < 32 {
        for &p in &pre {
            try_sim.press(inis, keys, p);
            out.push(keys[p].vks.clone());
        }
        try_sim.press(inis, keys, k);
        out.push(keys[k].vks.clone());
        for &p in pre.iter().rev() {
            try_sim.press(inis, keys, p);
            out.push(keys[p].vks.clone());
        }
        n += 1;
    }
    ((try_sim.get(&t.global_var) - want).abs() < 1e-9).then(|| {
        *sim = try_sim;
        out
    })
}

/// Sets every toggle of `wants` (index into `toggles`, value) it can from `sim`, round after round (a toggle another
/// one's mode gates gets set once that one is): the presses, and the toggles left unreached.
fn set_all(inis: &[ModIni], keys: &[Key], sim: &mut Sim, toggles: &[KeyToggle], wants: &[(usize, f64)]) -> (Vec<Vec<u8>>, Vec<usize>) {
    let mut out = Vec::new();
    let mut left: Vec<(usize, f64)> = wants.to_vec();
    loop {
        let before = left.len();
        left.retain(|&(i, want)| match reach(inis, keys, sim, &toggles[i], want) {
            Some(p) => {
                out.extend(p);
                false
            }
            None => true,
        });
        if left.is_empty() || left.len() == before {
            break;
        }
    }
    (out, left.into_iter().map(|x| x.0).collect())
}

/// The presses that take the mod from its start to `look` (toggle var -> value), each a set of keys held together.
/// Toggles not in `look` stay as they start. Returns the presses and the labels of toggles it could not reach.
pub fn presses_for(inis: &[ModIni], toggles: &[KeyToggle], look: &HashMap<String, f64>) -> (Vec<Vec<u8>>, Vec<String>) {
    let keys = keys_of(inis);
    let mut sim = start_state(inis);
    let wants: Vec<(usize, f64)> = toggles.iter().enumerate().filter_map(|(i, t)| look.get(&t.toggle.var).map(|&w| (i, w))).collect();
    let (out, left) = set_all(inis, &keys, &mut sim, toggles, &wants);
    (out, left.into_iter().map(|i| toggles[i].toggle.label.clone()).collect())
}

/// The presses that take the mod on from where `done` (presses made since it opened) left it to `look`: every toggle
/// to its value in `look`, the others back to how they start. None when the keys cannot get there from here (the
/// mod is then opened afresh).
pub fn presses_between(inis: &[ModIni], toggles: &[KeyToggle], done: &[Vec<u8>], look: &HashMap<String, f64>) -> Option<Vec<Vec<u8>>> {
    let keys = keys_of(inis);
    let mut sim = start_state(inis);
    for vks in done {
        let k = keys.iter().position(|k| &k.vks == vks)?;
        sim.press(inis, &keys, k);
    }
    let want = |t: &KeyToggle| look.get(&t.toggle.var).copied().unwrap_or(t.toggle.start);
    let wants: Vec<(usize, f64)> = toggles.iter().enumerate().map(|(i, t)| (i, want(t))).collect();
    let (out, _) = set_all(inis, &keys, &mut sim, toggles, &wants);
    // every toggle where it should be at the end (a later key may move an earlier toggle's variable)
    toggles.iter().all(|t| (sim.get(&t.global_var) - want(t)).abs() < 1e-9).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mods(files: &[(&str, &str)]) -> Vec<ModIni> {
        files.iter().map(|(r, t)| ModIni::new(r, t)).collect()
    }

    #[test]
    fn cycle_key_values_and_presses() {
        let ini = "[Constants]\nglobal persist $swap = 0\n[KeySwap]\nkey = VK_UP\ntype = cycle\n$swap = 0,1,2\n\
                   [TextureOverrideBody]\nhash = 12345678\nif $swap == 0\n; Jacket (12)\ndrawindexed = 3,0,0\nelif $swap == 1\n; Coat (12)\ndrawindexed = 3,3,0\nendif\n";
        let m = mods(&[("Mod/a.ini", ini)]);
        let t = toggles(&m);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].toggle.var, "swap");
        assert_eq!(t[0].toggle.values, vec![0.0, 1.0, 2.0]);
        assert_eq!(t[0].key.vks, vec![38]);
        let look: HashMap<String, f64> = [("swap".to_string(), 2.0)].into();
        let (p, missed) = presses_for(&m, &t, &look);
        assert_eq!(p, vec![vec![38], vec![38]]);
        assert!(missed.is_empty());
        // from that look to the next value: one more press; back to the start: a press round the cycle
        let three: HashMap<String, f64> = [("swap".to_string(), 0.0)].into();
        assert_eq!(presses_between(&m, &t, &p, &three), Some(vec![vec![38]]));
        assert_eq!(presses_between(&m, &t, &p, &look), Some(vec![]));
    }

    #[test]
    fn gated_key_opens_its_menu_first() {
        // options only work while the mod's menu is open, and set their variable in a command list
        let ini = "[Constants]\nglobal $menu = 0\nglobal $hair = 0\n[KeyMenu]\nkey = H\ntype = cycle\n$menu = 1,0\n\
                   [KeyHair]\nkey = 5\ncondition = $menu == 1\nrun = CommandListNextHair\n\
                   [CommandListNextHair]\n$hair = $hair + 1\nif $hair > 2\n$hair = 0\nendif\n\
                   [TextureOverrideHair]\nhash = 0badf00d\nif $hair == 1\nib = null\nendif\n";
        let m = mods(&[("Eclipse/e.ini", ini)]);
        let t = toggles(&m);
        assert_eq!(t.len(), 1, "{:?}", t.iter().map(|x| &x.key.section).collect::<Vec<_>>());
        assert_eq!(t[0].key.vks, vec![b'5']);
        assert_eq!(t[0].key.pre, vec![vec![b'H']]);
        assert_eq!(t[0].toggle.values, vec![0.0, 1.0, 2.0]);
        let look: HashMap<String, f64> = [("hair".to_string(), 1.0)].into();
        let (p, _) = presses_for(&m, &t, &look);
        assert_eq!(p, vec![vec![b'H'], vec![b'5'], vec![b'H']]);
    }

    #[test]
    fn a_condition_on_an_undeclared_variable_is_left_out_as_xxmi_does() {
        // $object_detected is declared nowhere: XXMI logs "Invalid condition" and the key works without it
        let ini = "[Constants]\nglobal persist $form = 0\n[KeyForm]\nkey = 5\ntype = cycle\ncondition = $object_detected == 1\n$form = 0,1\n\
                   [TextureOverrideBody]\nhash = 0badf00d\nif $form == 1\nib = null\nendif\n";
        let m = mods(&[("Aria/a.ini", ini)]);
        let t = toggles(&m);
        assert_eq!(t.len(), 1);
        assert!(t[0].key.pre.is_empty());
        // a declared one stays a gate
        assert!(condition_holds_up(&m, &m[0].ns, "$form == 1"));
        assert!(!condition_holds_up(&m, &m[0].ns, "$form == 1 && $object_detected == 1"));
    }

    #[test]
    fn toggles_that_draw_through_flags_worked_out_each_frame() {
        // the keys set $wings / $robot; each frame a command list works out the $draw_* flags the draws test
        let ini = "[Constants]\nglobal $active = 0\nglobal persist $wings = 1\nglobal persist $robot = 0\nglobal $draw_wings = 0\nglobal $draw_body = 0\nglobal $draw_robot = 0\n\
                   [KeyWings]\nkey = 1\ntype = cycle\n$wings = 1,0\nrun = CommandListUpdate\n[KeyRobot]\nkey = 2\ntype = cycle\n$robot = 0,1\nrun = CommandListUpdate\n\
                   [Present]\nif $active == 1\nrun = CommandListUpdate\nendif\npost $active = 0\n\
                   [CommandListUpdate]\n$draw_wings = 0\n$draw_body = 0\n$draw_robot = 0\nif $robot == 1\n$draw_robot = 1\nelse\n$draw_body = 1\nif $wings == 1\n$draw_wings = 1\nendif\nendif\n\
                   [TextureOverrideBody]\nhash = 11111111\n$active = 1\nif $robot == 1\nib = null\nendif\nrun = CommandListDraw\n[CommandListDraw]\nif $draw_body == 1\ndrawindexed = 3,0,0\nendif\nif $draw_wings == 1\ndrawindexed = 3,3,0\nendif\nif $draw_robot == 1\ndrawindexed = 3,6,0\nendif\n";
        let m = mods(&[("Aria/a.ini", ini)]);
        let t = toggles(&m);
        let got: Vec<(&str, &str, f64)> = t.iter().map(|x| (x.key.section.as_str(), x.global_var.rsplit('\\').next().unwrap(), x.toggle.start)).collect();
        assert_eq!(got, vec![("KeyWings", "draw_wings", 1.0), ("KeyRobot", "robot", 0.0)]);
    }

    #[test]
    fn keys_that_raise_a_request_flag_present_turns_into_the_option() {
        // the keys only set $up / $down; each frame [Present] steps $size and clears the flag
        let ini = "[Constants]\nglobal persist $size = 1\nglobal $up = 0\nglobal $down = 0\nglobal $tick = 0\n\
                   [Present]\n$tick = $tick + 1\nif $up == 1\nif $size < 3\n$size = $size + 1\nelse\n$size = 0\nendif\n$up = 0\nendif\n\
                   if $down == 1\nif $size > 0\n$size = $size - 1\nelse\n$size = 3\nendif\n$down = 0\nendif\n\
                   [KeyBigger]\nkey = VK_UP\ntype = activate\n$up = 1\n[KeySmaller]\nkey = VK_DOWN\ntype = activate\n$down = 1\n\
                   [TextureOverrideEars]\nhash = 11111111\nif $size == 0\nib = null\nendif\nif $tick > 99999\nib = null\nendif\n";
        let m = mods(&[("Seth/s.ini", ini)]);
        let t = toggles(&m);
        // one toggle for $size (the second key steps the same variable); $tick moves without a press: no toggle
        assert_eq!(t.len(), 1, "{:?}", t.iter().map(|x| &x.global_var).collect::<Vec<_>>());
        assert_eq!(t[0].key.section, "KeyBigger");
        assert_eq!(t[0].global_var.rsplit('\\').next(), Some("size"));
        assert_eq!(t[0].toggle.start, 1.0);
        assert_eq!(t[0].toggle.values, vec![0.0, 1.0, 2.0, 3.0]);
        let look: HashMap<String, f64> = [("size".to_string(), 0.0)].into();
        let (p, missed) = presses_for(&m, &t, &look);
        assert_eq!(p, vec![vec![38], vec![38], vec![38]]);
        assert!(missed.is_empty());
    }

    #[test]
    fn reset_keys_and_untested_vars_are_not_toggles() {
        let ini = "[Constants]\nglobal $a = 0\nglobal $help = 0\n[KeyA]\nkey = 1\ntype = cycle\n$a = 0,1\n\
                   [KeyReset]\nkey = 0\n$a = 0\n[KeyHelp]\nkey = F1\ntype = toggle\n$help = 1\n\
                   [TextureOverrideX]\nhash = 11111111\nif $a == 1\nib = null\nendif\n[Present]\nif $help == 1\nrun = CustomShaderHelp\nendif\n";
        let t = toggles(&mods(&[("m.ini", ini)]));
        assert_eq!(t.iter().map(|x| x.key.section.as_str()).collect::<Vec<_>>(), vec!["KeyA"]);
    }

    #[test]
    fn keys_with_modifiers() {
        assert_eq!(parse_keys("no_ctrl no_shift alt VK_K"), Some(vec![18, b'K']));
        assert_eq!(parse_keys("VK_NUMPAD3"), Some(vec![0x63]));
        assert_eq!(parse_keys("bogus_key"), None);
        assert_eq!(parse_keys("no_modifiers /"), Some(vec![0xBF]));
    }
}
