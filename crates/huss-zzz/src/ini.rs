//! The 3DMigoto ini a ZZMI mod is written in: sections of `key = value` lines, with `if / elif / else / endif`
//! around them (toggles), `;` comments and `[Constants]` for the toggles' starting values.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// `key = value`, the key as written (trimmed), the value trimmed.
    Set(String, String),
    If(String),
    ElseIf(String),
    Else,
    EndIf,
    /// A `;` comment's text: XXMI Tools writes the Blender object's name above each draw.
    Comment(String),
}

#[derive(Debug, Clone)]
pub struct Section {
    /// As written, without the brackets.
    pub name: String,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Default)]
pub struct Ini {
    pub sections: Vec<Section>,
    /// The comments above the first section (where modders list their keys: "Alt + . : Cycle Stockings (...)").
    pub head: Vec<String>,
    /// Lower-case section name -> index.
    by_name: HashMap<String, usize>,
}

impl Ini {
    pub fn parse(text: &str) -> Ini {
        let mut ini = Ini::default();
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.trim();
            if line.is_empty() {
                continue;
            }
            if let Some(c) = line.strip_prefix(';') {
                match ini.sections.last_mut() {
                    Some(s) => s.lines.push(Line::Comment(c.trim().to_string())),
                    None => ini.head.push(c.trim().to_string()),
                }
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let name = line[1..line.len() - 1].trim().to_string();
                ini.by_name.entry(name.to_lowercase()).or_insert(ini.sections.len());
                ini.sections.push(Section { name, lines: Vec::new() });
                continue;
            }
            let Some(s) = ini.sections.last_mut() else { continue };
            let lower = line.to_lowercase();
            let word = lower.split_whitespace().next().unwrap_or("");
            let parsed = match word {
                "if" => Line::If(line[2..].trim().to_string()),
                "elif" => Line::ElseIf(line[4..].trim().to_string()),
                "else" if lower.starts_with("else if") => Line::ElseIf(line[7..].trim().to_string()),
                "else" => Line::Else,
                "endif" => Line::EndIf,
                _ => match line.split_once('=') {
                    Some((k, v)) => Line::Set(k.trim().to_string(), v.trim().to_string()),
                    None => continue,
                },
            };
            s.lines.push(parsed);
        }
        ini
    }

    pub fn section(&self, name: &str) -> Option<&Section> {
        self.by_name.get(&name.to_lowercase()).map(|&i| &self.sections[i])
    }

    /// A plain key's value in a section (the first, outside or inside conditions).
    pub fn get<'a>(&'a self, section: &str, key: &str) -> Option<&'a str> {
        self.section(section)?.lines.iter().find_map(|l| match l {
            Line::Set(k, v) if k.eq_ignore_ascii_case(key) => Some(v.as_str()),
            _ => None,
        })
    }

    /// The looks a mod can switch between: each `$var` a [Key...] section sets (`$swap = 0,1,2`) that some `if`
    /// tests, with its values and their names (the comment XXMI Tools writes inside each branch, else "Option n").
    pub fn toggles(&self) -> Vec<Toggle> {
        let start = self.constants();
        let mut out: Vec<Toggle> = Vec::new();
        for s in self.sections.iter().filter(|s| s.name.to_lowercase().starts_with("key")) {
            for l in &s.lines {
                let Line::Set(k, v) = l else { continue };
                let Some(var) = k.trim().strip_prefix('$') else { continue };
                let var = var.to_lowercase();
                let mut vals: Vec<f64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if let Some(&s0) = start.get(&var) {
                    vals.insert(0, s0);
                }
                let label = self.key_label(&s.name);
                match out.iter_mut().find(|t| t.var == var) {
                    Some(t) => t.values.extend(vals),
                    None => out.push(Toggle { var, label, start: f64::NAN, values: vals, names: Vec::new() }),
                }
            }
        }
        // only those an `if` tests where the model is drawn, each value once, in order: a test in [Present] or in a
        // command list only a key runs (a help menu) changes nothing on the character
        let conds = self.drawn_conds();
        out.retain(|t| conds.iter().any(|c| c.2.to_lowercase().contains(&format!("${}", t.var))));
        self.name_toggles(out)
    }

    /// What a [Key...] section does, for its toggle's label.
    pub fn key_label(&self, section: &str) -> String {
        let Some(&si) = self.by_name.get(&section.to_lowercase()) else { return pretty(section) };
        let s = &self.sections[si];
        // the modder's word for it: a comment in the section ("; sleeves" after the key lines too), but not one at
        // its end right above another key's header, which is about that key ("; Hold U to scroll forward")
        let is_key = |i: usize| self.sections.get(i).is_some_and(|n| n.name.to_lowercase().starts_with("key") && self.get(&n.name, "key").is_some());
        // a heading between dividers ("; ====", "; Frame update", "; ====") is about what comes after too
        let divider = |l: &Line| matches!(l, Line::Comment(c) if c.len() >= 3 && c.chars().all(|ch| "=-*#~_ ".contains(ch)));
        let tail = &s.lines[body_len(&s.lines)..];
        let said = if is_key(si + 1) || tail.iter().any(divider) { &s.lines[..body_len(&s.lines)] } else { &s.lines[..] };
        if let Some(c) = said.iter().find_map(|l| match l {
            Line::Comment(c) => object_name(c).filter(|c| c.len() < 32),
            _ => None,
        }) {
            return c;
        }
        // the mod's own name the key sections all start with goes ("KeyEldredaZhulongBambooRow0" -> "Row0")
        let keys: Vec<&str> = self.sections.iter().map(|s| s.name.as_str()).filter(|n| n.to_lowercase().starts_with("key") && self.get(n, "key").is_some()).collect();
        let mut name = s.name.as_str();
        if keys.len() >= 2 && keys.iter().any(|k| k.eq_ignore_ascii_case(name)) {
            let first = keys[0].as_bytes();
            let common = keys.iter().map(|k| k.bytes().zip(first).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count()).min().unwrap_or(0);
            // cut where a word starts, leaving a name
            let cut = (4..=common.min(name.len().saturating_sub(1))).rev().find(|&i| name.is_char_boundary(i) && name[i..].starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit() || c == '_'));
            if let Some(i) = cut {
                name = &name[i..];
                return pretty(name.trim_start_matches('_'));
            }
        }
        key_label(s)
    }

    /// The `if` / `elif` conditions of the sections that can change the model: (section, line, condition).
    fn drawn_conds(&self) -> Vec<(usize, usize, &str)> {
        let drawn = self.model_sections();
        self.sections
            .iter()
            .enumerate()
            .filter(|(si, _)| drawn[*si])
            .flat_map(|(si, s)| s.lines.iter().enumerate().filter_map(move |(li, l)| match l {
                Line::If(c) | Line::ElseIf(c) => Some((si, li, c.as_str())),
                _ => None,
            }))
            .collect()
    }

    /// Names toggles the way the modder wrote them: each value's name from the comment in its branch (or a
    /// `huss-look:` note), the notes above the variable or in its key section, an on/off key that names only what it
    /// turns on; values sorted, each once; toggles with one value left out; labels tidied.
    pub fn name_toggles(&self, mut out: Vec<Toggle>) -> Vec<Toggle> {
        let start = self.constants();
        let conds = self.drawn_conds();
        for t in &mut out {
            t.values.sort_by(f64::total_cmp);
            t.values.dedup();
            t.start = start.get(&t.var).copied().unwrap_or(if t.values.contains(&t.start) { t.start } else { t.values.first().copied().unwrap_or(0.0) });
            t.names = t
                .values
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let want = format!("${} == {}", t.var, fmt(*v));
                    conds
                        .iter()
                        .filter(|c| c.2.to_lowercase().replace(' ', "") == want.replace(' ', ""))
                        .find_map(|&(si, li, _)| {
                            self.sections[si].lines[li + 1..].iter().take_while(|l| !matches!(l, Line::If(_) | Line::ElseIf(_) | Line::Else | Line::EndIf)).find_map(|l| match l {
                                Line::Comment(c) if c.len() < 64 => match c.strip_prefix("huss-look:") {
                                    Some(l) => Some(l.trim().to_string()),
                                    None => object_name(c),
                                },
                                _ => None,
                            })
                        })
                        .unwrap_or_else(|| format!("Option {}", i + 1))
                })
                .collect();
        }
        // what the modder wrote above the variable (";Jacket [0 = Default] [1 = Off] [2 = Pulchra]"), else in the key
        // section ("; 0 Original, 1 Blonde, 2 Dark Blue")
        let mut notes = self.var_notes();
        for s in self.sections.iter().filter(|s| s.name.to_lowercase().contains("key")) {
            let vars: Vec<String> = s.lines.iter().filter_map(|l| match l {
                Line::Set(k, _) => k.trim().strip_prefix('$').map(|v| v.to_lowercase()),
                _ => None,
            }).collect();
            if vars.len() != 1 || notes.contains_key(&vars[0]) {
                continue;
            }
            let found = s.lines.iter().find_map(|l| match l {
                Line::Comment(c) => Some(var_note(c)).filter(|(_, n)| n.len() >= 2),
                _ => None,
            });
            if let Some((_, names)) = found {
                notes.insert(vars[0].clone(), (None, names));
            }
        }
        // what the modder's list of keys says the key does ("Alt + . : Cycle Stockings (Black / Torn / Bare)")
        let bound = self.binding_notes();
        for t in &mut out {
            if let Some((label, names)) = bound.get(&t.var) {
                if notes.get(&t.var).is_none_or(|n| n.0.is_none())
                    && let Some(l) = label
                {
                    t.label = l.clone();
                }
                for (v, n) in names {
                    if let Some(i) = t.values.iter().position(|x| (x - v).abs() < 1e-9)
                        && t.names[i].starts_with("Option ")
                    {
                        t.names[i] = n.clone();
                    }
                }
            }
        }
        for t in &mut out {
            if bound.get(&t.var).is_some_and(|b| b.0.is_some()) && notes.get(&t.var).is_none_or(|n| n.0.is_none()) {
                // named by the key list; its value names from the notes still apply
                if let Some((_, names)) = notes.get(&t.var) {
                    for (v, n) in names {
                        if let Some(i) = t.values.iter().position(|x| (x - v).abs() < 1e-9) {
                            t.names[i] = n.clone();
                        }
                    }
                }
                continue;
            }
            if let Some((label, names)) = notes.get(&t.var) {
                if let Some(l) = label {
                    t.label = l.clone();
                } else if generic_key(&t.label) {
                    t.label = pretty(&t.var);
                }
                for (v, n) in names {
                    if let Some(i) = t.values.iter().position(|x| (x - v).abs() < 1e-9) {
                        t.names[i] = n.clone();
                    }
                }
            } else if generic_key(&t.label) {
                t.label = pretty(&t.var);
            }
        }
        // values the modder named nowhere: named after what each one draws or binds that the others do not (the
        // part above its draw, its index buffer, its pictures): "Slim / Standard / Curvy", "Black / White / Ripped"
        // (only a toggle none of whose values the modder named: names of another kind next to theirs read wrong)
        for t in &mut out {
            if !t.names.iter().all(|n| n.starts_with("Option ")) {
                continue;
            }
            let Some((common, names)) = self.option_names(&t.var, &t.values, &start) else { continue };
            let names: Vec<String> = names.into_iter().map(|n| n.unwrap_or_default()).collect();
            if names.len() == 2 {
                // two values: only an on/off of the thing (named after it when the key's name says nothing); else
                // what each draws tells on from off below
                let Some(off) = names.iter().position(|n| n == "Off") else {
                    // two looks that each draw parts of their own (a scooter or a sleigh: not two pictures) are no on
                    // and off: each is named after what it draws. When the toggle's name is one of them ("Socks":
                    // legs or socks) it is an on and off of that thing after all
                    if self.parts_apart(&t.var, &t.values, &start) && names.iter().all(|n| !n.is_empty()) {
                        let label: Vec<String> = name_words(&t.label).iter().chain(name_words(&pretty(&t.var)).iter()).map(|w| w.to_lowercase()).collect();
                        // what a name has that the other's lacks, whole, not a word of it: "Top" is not said by
                        // "Leotard Top" against "Shirt", but "Saego" is by "Weapon Saego" against "Weapon"
                        let words: Vec<Vec<String>> = names.iter().map(|n| name_words(n).iter().map(|w| w.to_lowercase()).collect()).collect();
                        let says: Vec<usize> = (0..2)
                            .filter(|&i| {
                                let own: Vec<&String> = words[i].iter().filter(|w| !words[1 - i].contains(w)).collect();
                                !own.is_empty() && own.iter().all(|w| label.contains(w))
                            })
                            .collect();
                        if let [on] = says[..] {
                            t.names = vec![String::new(), String::new()];
                            t.names[on] = "On".into();
                            t.names[1 - on] = "Off".into();
                        } else {
                            t.names = names;
                            if let Some(c) = common.filter(|_| bare_key(&t.label)) {
                                t.label = c;
                            }
                        }
                    }
                    continue;
                };
                if bare_key(&t.label) {
                    t.label = names[1 - off].clone();
                }
                t.names = vec![String::new(), String::new()];
                t.names[off] = "Off".into();
                t.names[1 - off] = "On".into();
                continue;
            }
            t.names = names;
            if let Some(c) = common.filter(|_| bare_key(&t.label)) {
                t.label = c;
            }
        }
        // an on/off key that names only what it turns on (and, named only by its key, is named after that)
        for t in &mut out {
            if t.values == [0.0, 1.0] {
                let unnamed = |n: &str| n.starts_with("Option ");
                let one = match (unnamed(&t.names[0]), unnamed(&t.names[1])) {
                    (true, false) => Some(1),
                    (false, true) => Some(0),
                    _ => None,
                };
                if let Some(on) = one {
                    if generic_key(&t.label) || generic_key(&pretty(&t.var)) && t.label.eq_ignore_ascii_case(&pretty(&t.var)) {
                        t.label = t.names[on].clone();
                        t.names[on] = "On".into();
                    }
                    t.names[1 - on] = "Off".into();
                } else if unnamed(&t.names[0]) && unnamed(&t.names[1]) {
                    // two states the mod does not name: what each draws tells on from off
                    let (a, b) = (self.drawn_by(&t.var, 0.0), self.drawn_by(&t.var, 1.0));
                    let hide = ["hide", "remove", "no ", "disable", "without"].iter().any(|w| t.label.to_lowercase().starts_with(w) || t.var.starts_with(w.trim()));
                    let on = if a > b { 0 } else { 1 };
                    let on = if hide { 1 - on } else { on };
                    t.names[on] = "On".into();
                    t.names[1 - on] = "Off".into();
                }
            }
        }
        out.retain(|t| t.values.len() > 1);
        for t in &mut out {
            tidy(t);
        }
        out
    }

    /// What the model sections draw and bind with `$var` at each of `values` (every other variable as it starts; a
    /// test that does not name `$var` is taken both ways): each value's name from what only it draws or binds, and the
    /// words all those names share (a label). Names by rank: the part named above a draw, an index buffer, any other
    /// resource bound. A value that draws nothing of its own, next to values that do, is "Off". None when that tells
    /// the values apart nowhere, or only by codes ("P0", "T1").
    fn option_names(&self, var: &str, values: &[f64], start: &HashMap<String, f64>) -> Option<(Option<String>, Vec<Option<String>>)> {
        // each value's names, best rank kept
        let refs: Vec<Vec<(u8, String)>> = values
            .iter()
            .map(|&v| {
                let mut r = self.refs_with(var, v, start);
                r.sort();
                let mut out: Vec<(u8, String)> = Vec::new();
                for x in r {
                    if !out.iter().any(|o| o.1 == x.1) {
                        out.push(x);
                    }
                }
                out.sort_by_key(|x| x.0);
                out
            })
            .collect();
        let has = |i: usize, n: &str| refs[i].iter().any(|r| r.1 == n);
        let n = values.len();
        // what tells the values apart: drawn or bound by some, not all
        let differs: Vec<Vec<&(u8, String)>> = (0..n).map(|i| refs[i].iter().filter(|r| !(0..n).all(|j| has(j, &r.1))).collect()).collect();
        if differs.iter().all(|d| d.is_empty()) {
            return None;
        }
        let shortest = |rs: &[&(u8, String)]| -> Vec<String> {
            let rank = rs.iter().map(|r| r.0).min().unwrap_or(0);
            rs.iter().filter(|r| r.0 == rank).map(|r| name_words(&r.1)).filter(|w| !w.is_empty()).min_by_key(|w| (w.len(), w.iter().map(|x| x.len()).sum::<usize>())).unwrap_or_default()
        };
        // the words every differing name has (the toggle's subject: "Skirt" of Skirt.Rope / Skirt.Side)
        let all_diff: Vec<Vec<String>> = differs.iter().flatten().filter(|r| r.0 == 0 || r.0 == 1).map(|r| name_words(&r.1)).filter(|w| !w.is_empty()).collect();
        let every: Vec<String> = all_diff.first().map(|f| f.iter().filter(|w| all_diff.iter().all(|d| d.iter().any(|x| x.eq_ignore_ascii_case(w)))).cloned().collect()).unwrap_or_default();
        let mut words: Vec<Option<Vec<String>>> = Vec::with_capacity(n);
        for i in 0..n {
            let own: Vec<&(u8, String)> = differs[i].iter().copied().filter(|r| (0..n).all(|j| j == i || !has(j, &r.1))).collect();
            words.push(if !own.is_empty() {
                // the words its best names share, else its shortest name's
                let rank = own.iter().map(|r| r.0).min().unwrap_or(0);
                let best: Vec<Vec<String>> = own.iter().filter(|r| r.0 == rank).map(|r| name_words(&r.1)).filter(|w| !w.is_empty()).collect();
                let shared: Vec<String> = best.first().map(|f| f.iter().filter(|w| best.iter().all(|b| b.iter().any(|x| x.eq_ignore_ascii_case(w)))).cloned().collect()).unwrap_or_default();
                Some(if shared.is_empty() || best.len() == 1 { shortest(&own) } else { shared })
            } else if !differs[i].is_empty() {
                // only parts other values share too: those it draws, by what tells them apart
                let rank = differs[i].iter().map(|r| r.0).min().unwrap_or(0);
                let mut w: Vec<String> = Vec::new();
                let mut seen: Vec<Vec<String>> = Vec::new();
                for r in differs[i].iter().filter(|r| r.0 == rank) {
                    let all = name_words(&r.1);
                    let mut p: Vec<String> = all.iter().filter(|x| !every.iter().any(|c| c.eq_ignore_ascii_case(x))).cloned().collect();
                    if p.is_empty() {
                        p = all;
                    }
                    if p.is_empty() || seen.contains(&p) {
                        continue;
                    }
                    if seen.len() == 3 {
                        w.push("+".into());
                        w.push("more".into());
                        break;
                    }
                    if !w.is_empty() {
                        w.push("+".into());
                    }
                    w.extend(p.iter().cloned());
                    seen.push(p);
                }
                Some(w)
            } else {
                None
            });
        }
        // a value told apart only by kinds of file ("Position7") has no name here
        if (0..n).any(|i| !differs[i].is_empty() && words[i].as_ref().is_none_or(|w| w.iter().all(|x| x == "+" || x == "more"))) {
            return None;
        }
        // the words every named value shares make the label, when each keeps a word of its own; a value whose words
        // are all shared takes its shortest name instead
        let common = |words: &[Option<Vec<String>>]| -> Vec<String> {
            let named: Vec<&Vec<String>> = words.iter().flatten().filter(|w| !w.is_empty()).collect();
            match named.first() {
                Some(f) if named.len() >= 2 => f.iter().filter(|w| *w != "+" && named.iter().all(|x| x.iter().any(|y| y.eq_ignore_ascii_case(w)))).cloned().collect(),
                _ => Vec::new(),
            }
        };
        let mut shared = common(&words);
        for i in 0..n {
            if let Some(w) = &words[i]
                && !w.iter().any(|x| x != "+" && !shared.iter().any(|c| c.eq_ignore_ascii_case(x)))
            {
                let own: Vec<&(u8, String)> = differs[i].iter().copied().filter(|r| (0..n).all(|j| j == i || !has(j, &r.1))).collect();
                let s = shortest(&own);
                if !s.is_empty() {
                    words[i] = Some(s);
                }
            }
        }
        shared = common(&words);
        // the value it starts at may be the bare thing the others add to ("Hair" next to "Hair Pony", "Hair Bun"):
        // the default
        let bare: Vec<usize> = (0..n).filter(|&i| words[i].as_ref().is_some_and(|w| !w.iter().any(|x| x != "+" && !shared.iter().any(|c| c.eq_ignore_ascii_case(x))))).collect();
        let first = start.get(var).and_then(|s| values.iter().position(|v| (v - s).abs() < 1e-9)).unwrap_or(0);
        let default = (bare.len() == 1 && words.iter().flatten().count() >= 3).then_some(bare.first().copied()).flatten();
        if !bare.is_empty() && default.is_none() {
            shared.clear();
        }
        let mut names: Vec<Option<String>> = words
            .iter()
            .map(|w| {
                let w = w.as_ref()?;
                let rest: Vec<&str> = w.iter().filter(|x| !shared.iter().any(|c| c.eq_ignore_ascii_case(x))).map(String::as_str).collect();
                let mut s = rest.join(" ");
                while s.contains("+ +") {
                    s = s.replace("+ +", "+");
                }
                let s = s.trim_matches(|c| c == '+' || c == ' ').to_string();
                (!s.is_empty()).then_some(s)
            })
            .collect();
        // (named "Default" when it is the one the mod starts at, else after the thing itself)
        if let Some(d) = default {
            names[d] = Some(if d == first { "Default".into() } else { shared.join(" ") });
        }
        // what draws none of it is off
        if names.iter().any(|x| x.is_some()) {
            for x in names.iter_mut().filter(|x| x.is_none()) {
                *x = Some("Off".into());
            }
        }
        let got: Vec<&String> = names.iter().flatten().filter(|x| *x != "Off").collect();
        // codes are no names ("P0", "T1", "02", "Arc000100"), nor notes ("Arm Hide If Gloves Is On"), nor names
        // that differ only by their numbers ("Cloth1", "Cloth2"); two values by one name tell nothing apart
        let code = |w: &str| {
            let digits = w.chars().filter(char::is_ascii_digit).count();
            digits >= 3 || (w.len() >= 6 && w.chars().all(|c| c.is_ascii_hexdigit()) && digits > 0)
        };
        let note = |x: &str| x.split(' ').any(|w| ["if", "when", "hide", "hides", "unless"].iter().any(|n| w.eq_ignore_ascii_case(n)));
        let letters = |x: &str| x.chars().filter(|c| !c.is_ascii_digit() && *c != ' ').collect::<String>().to_lowercase();
        if got.is_empty()
            || got.iter().all(|x| x.chars().count() <= 3 && x.chars().any(|c| c.is_ascii_digit()))
            || got.iter().any(|x| x.chars().count() > 40 || x.split(' ').any(code) || note(x))
            // one letter names a cut only next to other letters ("V / H"), not next to words ("A / Claret2")
            || (got.iter().any(|x| x.chars().count() < 2) && !got.iter().all(|x| x.chars().count() < 2))
            || (got.len() >= 2 && got.iter().all(|x| letters(x) == letters(got[0])))
            || got.iter().enumerate().any(|(i, x)| got[..i].contains(x))
        {
            return None;
        }
        // two values that draw nothing of their own differ by what this does not see: no names
        if names.iter().filter(|x| x.as_deref() == Some("Off")).count() > 1 {
            return None;
        }
        let subject = if shared.is_empty() { &every } else { &shared };
        let label = (!subject.is_empty() && subject.join(" ").chars().count() <= 32).then(|| subject.join(" "));
        Some((label, names))
    }

    /// Whether each of `values` draws a part (named above its draw, or an index buffer) that the others do not: looks
    /// told apart by their meshes, not only by the pictures bound on them.
    fn parts_apart(&self, var: &str, values: &[f64], start: &HashMap<String, f64>) -> bool {
        let parts: Vec<Vec<String>> = values.iter().map(|&v| self.refs_with(var, v, start).into_iter().filter(|r| r.0 <= 1).map(|r| r.1).collect()).collect();
        (0..parts.len()).all(|i| parts[i].iter().any(|p| (0..parts.len()).all(|j| j == i || !parts[j].contains(p))))
    }

    /// What the model sections draw and bind while `$var` is `v` (see `option_names`): (rank, name), rank 0 a part
    /// named above its draw, 1 an index buffer, 2 another resource.
    fn refs_with(&self, var: &str, v: f64, start: &HashMap<String, f64>) -> Vec<(u8, String)> {
        let mut vars = start.clone();
        for (k, x) in self.frame_flags() {
            vars.entry(k).or_insert(x);
        }
        vars.insert(var.to_string(), v);
        let mut out = Vec::new();
        for (si, s) in self.sections.iter().enumerate() {
            let n = s.name.to_lowercase();
            if n.starts_with("textureoverride") || n.starts_with("shaderoverride") {
                let mut cx = RefWalk::default();
                // (what is bound and never drawn with shows nowhere)
                self.walk_refs(si, var, &vars, 0, &mut cx, &mut out);
            }
        }
        out
    }

    fn walk_refs(&self, si: usize, var: &str, vars: &HashMap<String, f64>, depth: u32, cx: &mut RefWalk, out: &mut Vec<(u8, String)>) {
        if depth > 6 {
            return;
        }
        let tag = format!("${var}");
        let names = |c: &str| {
            let low = c.to_lowercase();
            low.match_indices(&tag).any(|(i, _)| !low[i + tag.len()..].starts_with(|ch: char| ch.is_alphanumeric() || ch == '_'))
        };
        // per open block: (this branch on, some branch of it taken, taken both ways)
        let mut stack: Vec<(bool, bool, bool)> = Vec::new();
        for l in &self.sections[si].lines {
            match l {
                Line::If(c) => stack.push(if names(c) {
                    match eval(c, vars) {
                        Some(b) => (b, b, false),
                        None => (true, false, true),
                    }
                } else {
                    (true, false, true)
                }),
                Line::ElseIf(c) => {
                    if let Some(top) = stack.pop() {
                        stack.push(if top.2 {
                            (true, false, true)
                        } else {
                            let t = !top.1 && (!names(c) || eval(c, vars) != Some(false));
                            (t, top.1 || t, false)
                        });
                    }
                }
                Line::Else => {
                    if let Some(top) = stack.pop() {
                        stack.push(if top.2 { (true, false, true) } else { (!top.1, true, false) });
                    }
                }
                Line::EndIf => {
                    stack.pop();
                }
                Line::Comment(c) => {
                    if let Some(n) = object_name(c) {
                        cx.part = Some(n);
                    }
                }
                Line::Set(k, val) => {
                    let k = k.trim().to_lowercase();
                    let on = stack.iter().all(|x| x.0);
                    // (a compute dispatch uses what is bound as a draw does: a body shape's posed buffers)
                    if k.starts_with("drawindexed") || k == "draw" || k == "dispatch" {
                        let part = cx.part.take();
                        if on {
                            if let Some(n) = part {
                                out.push((0, n));
                            }
                            // a resource bound for this draw counts with what it is drawn on (one picture on the
                            // stockings or the pantyhose)
                            let on_ib = cx.ib.clone().unwrap_or_default();
                            out.extend(cx.bound.drain(..).map(|b| (2, format!("{b}@{on_ib}"))));
                        }
                        continue;
                    }
                    if !on {
                        continue;
                    }
                    let val = val.trim();
                    if k == "run" || k.ends_with(" run") {
                        if let Some(&j) = self.by_name.get(&val.to_lowercase()) {
                            self.walk_refs(j, var, vars, depth + 1, cx, out);
                        }
                    } else if k == "ib" {
                        cx.ib = Some(val.to_string());
                        if !val.eq_ignore_ascii_case("null") {
                            out.push((1, val.to_string()));
                        }
                    } else if !k.starts_with('$') && !k.starts_with("post ") {
                        let low = val.to_lowercase();
                        let r = low.strip_prefix("ref ").or_else(|| low.strip_prefix("copy ")).map(|_| val[val.find(' ').unwrap_or(0)..].trim()).unwrap_or(val);
                        if r.to_lowercase().starts_with("resource") && !r.contains('\\') && !cx.bound.iter().any(|b| b == r) {
                            cx.bound.push(r.to_string());
                        }
                    }
                }
            }
        }
    }

    /// How much drawing the branches for `$var == v` do: each draw counts one, each `ib = null` / skip takes one off.
    fn drawn_by(&self, var: &str, v: f64) -> i32 {
        let want = format!("${var}=={}", fmt(v));
        let truthy = format!("${var}");
        let mut score = 0;
        for (si, li, c) in self.drawn_conds() {
            let c = c.to_lowercase().replace(' ', "");
            if !(c == want || (v != 0.0 && c == truthy) || (v == 0.0 && c == format!("!{truthy}"))) {
                continue;
            }
            let mut depth = 0;
            for l in &self.sections[si].lines[li + 1..] {
                match l {
                    Line::If(_) => depth += 1,
                    Line::EndIf if depth == 0 => break,
                    Line::EndIf => depth -= 1,
                    Line::ElseIf(_) | Line::Else if depth == 0 => break,
                    Line::Set(k, val) => {
                        let k = k.trim().to_lowercase();
                        let val = val.trim().to_lowercase();
                        if k.starts_with("drawindexed") || k == "draw" {
                            score += 1;
                        } else if (k == "ib" && val == "null") || (k == "handling" && val == "skip") {
                            score -= 1;
                        } else if k == "run" && val.contains("draw") {
                            score += 1;
                        }
                    }
                    _ => {}
                }
            }
        }
        score
    }

    /// What the modder's list of keys (the comments, most often at the top) says each key does, by the variable the
    /// key sets: "Alt + . : Cycle Stockings (20D Black / Torn / Bare)" over `key = alt VK_OEM_PERIOD`,
    /// `$stocking = 0,1,2` -> stocking: (Some("Stockings"), [(0, "20D Black"), (1, "Torn"), (2, "Bare")]).
    fn binding_notes(&self) -> HashMap<String, (Option<String>, Vec<(f64, String)>)> {
        let comments: Vec<&str> = self.head.iter().map(String::as_str).chain(self.sections.iter().flat_map(|s| s.lines.iter().filter_map(|l| match l {
            Line::Comment(c) => Some(c.as_str()),
            _ => None,
        }))).collect();
        let mut out = HashMap::new();
        if comments.is_empty() {
            return out;
        }
        for s in self.sections.iter().filter(|s| s.name.to_lowercase().starts_with("key")) {
            let Some(key) = self.get(&s.name, "key") else { continue };
            let sets: Vec<(String, Vec<f64>)> = s.lines.iter().filter_map(|l| match l {
                Line::Set(k, v) => k.trim().strip_prefix('$').map(|n| (n.to_lowercase(), v.split(',').filter_map(|x| x.trim().parse().ok()).collect())),
                _ => None,
            }).collect();
            let [(var, listed)] = sets.as_slice() else { continue };
            let Some(said) = comments.iter().find_map(|c| key_said(c, key)) else { continue };
            let (label, names) = describe(&said);
            let mut named: Vec<(f64, String)> = Vec::new();
            if !names.is_empty() && names.iter().all(|n| n.0.is_some()) {
                // numbered by the modder ("0=Red, 1=White"): by number
                named = names.into_iter().filter_map(|(v, n)| Some((v?, n))).filter(|(v, _)| listed.contains(v)).collect();
            } else if !names.is_empty() && names.len() == listed.len() {
                named = listed.iter().copied().zip(names.into_iter().map(|n| n.1)).collect();
            }
            if label.is_some() || !named.is_empty() {
                out.insert(var.clone(), (label, named));
            }
        }
        out
    }

    /// Which sections can change the model: all but [Present], [Key*] and the command lists only those run (a
    /// help menu). A list a [TextureOverride*] / [ShaderOverride*] runs counts even when a key runs it too.
    fn model_sections(&self) -> Vec<bool> {
        let is = |s: &Section, w: &str| s.name.to_lowercase().contains(w);
        let model = self.reach(self.sections.iter().map(|s| is(s, "textureoverride") || is(s, "shaderoverride")).collect());
        let ui = self.reach(self.sections.iter().map(|s| is(s, "present") || s.name.to_lowercase().trim_start_matches("__").split_once('_').map_or(s.name.to_lowercase().starts_with("key"), |(_, n)| n.starts_with("key")) || s.name.to_lowercase().starts_with("key")).collect());
        model.iter().zip(&ui).map(|(m, u)| *m || !*u).collect()
    }

    /// `start` grown by every command list a marked section runs, followed through.
    fn reach(&self, mut on: Vec<bool>) -> Vec<bool> {
        loop {
            let mut grew = false;
            for i in 0..self.sections.len() {
                if !on[i] {
                    continue;
                }
                for l in &self.sections[i].lines {
                    let Line::Set(k, v) = l else { continue };
                    let k = k.to_lowercase();
                    if !(k == "run" || k.ends_with(" run")) {
                        continue;
                    }
                    if let Some(&j) = self.by_name.get(&v.trim().to_lowercase())
                        && !on[j]
                    {
                        on[j] = true;
                        grew = true;
                    }
                }
            }
            if !grew {
                return on;
            }
        }
    }

    /// The note above each `$var` declaration in [Constants]: a label and the values' names, from
    /// ";Jacket [0 = Default] [1 = Off]" or ";Jacket: 0 = Default, 1 = Off". By lower-case name without the `$`.
    fn var_notes(&self) -> HashMap<String, (Option<String>, Vec<(f64, String)>)> {
        let mut out = HashMap::new();
        for s in self.sections.iter().filter(|s| s.name.eq_ignore_ascii_case("Constants")) {
            let mut note: Option<&str> = None;
            for l in &s.lines {
                match l {
                    Line::Comment(c) => note = Some(c),
                    Line::Set(k, _) => {
                        if let (Some(c), Some(name)) = (note.take(), k.split_whitespace().last().and_then(|n| n.strip_prefix('$'))) {
                            let parsed = var_note(c);
                            if parsed.0.is_some() || !parsed.1.is_empty() {
                                out.insert(name.to_lowercase(), parsed);
                            }
                        }
                    }
                    _ => note = None,
                }
            }
        }
        out
    }

    /// The toggles' starting values: `global persist $x = 1` and `$x = 1` in [Constants], by lower-case name
    /// without the `$`.
    pub fn constants(&self) -> HashMap<String, f64> {
        let mut vars = HashMap::new();
        for s in self.sections.iter().filter(|s| s.name.eq_ignore_ascii_case("Constants")) {
            for l in &s.lines {
                if let Line::Set(k, v) = l
                    && let Some(name) = k.split_whitespace().last().and_then(|n| n.strip_prefix('$'))
                {
                    vars.insert(name.to_lowercase(), v.parse().unwrap_or(0.0));
                }
            }
        }
        vars
    }

    /// The flags a mod raises while its character is on screen: a `$var` that [Present] puts back to 0 every
    /// frame and that the mod's other sections (the TextureOverrides that see the character drawn, behind checks
    /// only the game can answer: `if DRAW_TYPE == 1 && vs-t0 !== null`) set to one same value. In game that value
    /// holds whenever the character is drawn, so it is what the parts it gates are seen with ("$seen = 1",
    /// "$palette_ready = 1"). Lower-case names without the `$`.
    pub fn frame_flags(&self) -> HashMap<String, f64> {
        let var = |k: &str| k.split_whitespace().last().and_then(|n| n.strip_prefix('$')).filter(|n| !n.contains('\\')).map(str::to_lowercase);
        let mut reset = std::collections::HashSet::new();
        let mut set: HashMap<String, Vec<f64>> = HashMap::new();
        for s in &self.sections {
            let name = s.name.to_lowercase();
            if name == "constants" || name.starts_with("key") {
                continue;
            }
            for l in &s.lines {
                let Line::Set(k, v) = l else { continue };
                let (Some(n), Ok(x)) = (var(k), v.trim().parse::<f64>()) else { continue };
                if name == "present" {
                    if x == 0.0 {
                        reset.insert(n);
                    }
                } else {
                    // a draw that also puts it back to 0 works it out itself: not a flag that holds
                    let e = set.entry(n).or_default();
                    if !e.contains(&x) {
                        e.push(x);
                    }
                }
            }
        }
        let start = self.constants();
        set.into_iter().filter(|(n, v)| v.len() == 1 && v[0] != 0.0 && reset.contains(n) && start.get(n).is_none_or(|&s| s == 0.0)).map(|(n, v)| (n, v[0])).collect()
    }
}

/// The ways a modder writes a `key =` binding in a note, squeezed (lower case, no spaces): `no_ctrl alt VK_OEM_PERIOD`
/// -> ["alt+.", "alt+period"]. Empty for a binding with a controller button or a key Huss does not know.
fn binding_forms(key: &str) -> Vec<String> {
    let mut mods: Vec<&str> = Vec::new();
    let mut main: Option<Vec<String>> = None;
    for tok in key.split_whitespace() {
        let t = tok.to_lowercase();
        if t.starts_with("no_") {
            continue;
        }
        match t.as_str() {
            "ctrl" | "lctrl" | "rctrl" | "control" => mods.push("ctrl"),
            "shift" | "lshift" | "rshift" => mods.push("shift"),
            "alt" | "lalt" | "ralt" | "menu" => mods.push("alt"),
            _ => {
                if main.is_some() {
                    return Vec::new();
                }
                let k = t.strip_prefix("vk_").unwrap_or(&t);
                let names: Vec<&str> = match k {
                    "oem_period" => vec![".", "period"],
                    "oem_comma" => vec![",", "comma"],
                    "oem_1" => vec![";", "semicolon"],
                    "oem_2" => vec!["/", "slash"],
                    "oem_3" => vec!["`", "~", "tilde", "grave"],
                    "oem_4" => vec!["[", "leftbracket"],
                    "oem_5" => vec!["\\", "backslash"],
                    "oem_6" => vec!["]", "rightbracket"],
                    "oem_7" => vec!["'", "quote", "apostrophe"],
                    "oem_minus" | "subtract" => vec!["-", "minus"],
                    "oem_plus" => vec!["=", "plus", "equals"],
                    "add" => vec!["numpad+", "num+"],
                    "up" => vec!["up", "uparrow", "\u{2191}"],
                    "down" => vec!["down", "downarrow", "\u{2193}"],
                    "left" => vec!["left", "leftarrow", "\u{2190}"],
                    "right" => vec!["right", "rightarrow", "\u{2192}"],
                    "return" => vec!["enter", "return"],
                    "space" => vec!["space"],
                    "tab" => vec!["tab"],
                    "back" => vec!["backspace"],
                    "insert" => vec!["insert", "ins"],
                    "delete" => vec!["delete", "del"],
                    "home" => vec!["home"],
                    "end" => vec!["end"],
                    "prior" => vec!["pageup", "pgup"],
                    "next" => vec!["pagedown", "pgdn"],
                    _ => Vec::new(),
                };
                let mut forms: Vec<String> = names.iter().map(|s| s.to_string()).collect();
                // a key written as its own character (`key = ,`)
                if forms.is_empty() && k.chars().count() == 1 && k.chars().all(|c| c.is_ascii_punctuation()) {
                    let alias = match k {
                        "." => "period",
                        "," => "comma",
                        ";" => "semicolon",
                        "/" => "slash",
                        "[" => "leftbracket",
                        "]" => "rightbracket",
                        "-" => "minus",
                        "=" => "equals",
                        "'" => "quote",
                        _ => k,
                    };
                    forms.extend([k.to_string(), alias.to_string()]);
                }
                if let Some(n) = k.strip_prefix("numpad") {
                    forms.extend([format!("numpad{n}"), format!("num{n}"), format!("kp{n}"), format!("np{n}")]);
                } else if forms.is_empty() && (k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) || (k.starts_with('f') && k.len() <= 3 && k[1..].parse::<u8>().is_ok())) {
                    forms.push(k.to_string());
                }
                if forms.is_empty() {
                    return Vec::new();
                }
                main = Some(forms);
            }
        }
    }
    let Some(main) = main else { return Vec::new() };
    let mut orders: Vec<Vec<&str>> = vec![mods.clone()];
    if mods.len() == 2 {
        orders.push(vec![mods[1], mods[0]]);
    }
    let mut out = Vec::new();
    for o in &orders {
        let pre: String = o.iter().map(|m| format!("{m}+")).collect();
        for k in &main {
            out.push(format!("{pre}{k}"));
        }
    }
    out
}

/// What note `c` says about the key `key` (the text after its binding: "Alt + . : Cycle Stockings (...)" ->
/// "Cycle Stockings (...)"), when it names that binding. A binding of one key with no modifier must start the note.
fn key_said(c: &str, key: &str) -> Option<String> {
    let forms = binding_forms(key);
    if forms.is_empty() {
        return None;
    }
    // squeezed, with each character's place in the note
    let mut sq = String::new();
    let mut at: Vec<usize> = Vec::new();
    for (i, ch) in c.char_indices() {
        if !ch.is_whitespace() {
            // (one entry per byte of the squeezed text, so its byte offsets index this)
            for l in ch.to_lowercase() {
                sq.push(l);
                at.extend(std::iter::repeat_n(i, l.len_utf8()));
            }
        }
    }
    let lead = sq.len() - sq.trim_start_matches(['-', '*', '\u{2022}', '>', '#', '(', '[']).len();
    for f in &forms {
        let bare = !f.contains('+');
        let mut from = 0;
        while let Some(p) = sq[from..].find(f.as_str()).map(|p| p + from) {
            from = p + sq[p..].chars().next().map_or(1, char::len_utf8);
            let end = p + f.len();
            if bare && p != lead {
                continue;
            }
            // not part of a longer word or binding ("alt+.." / "ctrl+alt+." for "alt+.", "f1" in "f10")
            let before_ok = p == 0 || !sq[..p].ends_with(|ch: char| ch.is_alphanumeric() || ch == '+');
            let next = sq[end..].chars().next();
            let after_ok = next.is_some_and(|ch| matches!(ch, ':' | '-' | '=' | '\u{2192}' | '>' | ')' | ']' | '|' | '\u{ff1a}') || (!f.ends_with(char::is_alphanumeric) && ch.is_alphabetic()));
            if !before_ok || !after_ok {
                continue;
            }
            let Some(&i) = at.get(end) else { continue };
            let sep = |ch: char| matches!(ch, ':' | '-' | '=' | '>' | ')' | ']' | '|' | '\u{2192}' | '\u{ff1a}') || ch.is_whitespace();
            let mut rest = c[i..].trim_start_matches(sep);
            // "[;] key : ..."
            for w in ["keys", "key", "button"] {
                if rest.len() > w.len() && rest.get(..w.len()).is_some_and(|h| h.eq_ignore_ascii_case(w)) && rest[w.len()..].trim_start().starts_with([':', '-', '=', '\u{2192}']) {
                    rest = rest[w.len()..].trim_start_matches(sep);
                }
            }
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

/// A key's note made into a label and value names: "Cycle Stockings (20D Black / Torn / Bare)" -> ("Stockings",
/// ["20D Black", "Torn", "Bare"]), each with the value it names when the modder numbered it ("0=Red, 1=White"). The
/// label only when it is short; names only from a list in brackets.
fn describe(said: &str) -> (Option<String>, Vec<(Option<f64>, String)>) {
    let (head, list) = match said.find('(') {
        Some(i) => (&said[..i], said[i + 1..].split(')').next().unwrap_or("")),
        None => (said, ""),
    };
    let mut names: Vec<String> = Vec::new();
    for sep in ['/', '|', ','] {
        if list.contains(sep) {
            names = list.split(sep).map(|x| x.trim().to_string()).collect();
            break;
        }
    }
    // "1=Sheer [default]": the note in square brackets goes
    for n in names.iter_mut() {
        while let (Some(a), Some(b)) = (n.find('['), n.find(']')) {
            if b < a {
                break;
            }
            n.replace_range(a..=b, "");
        }
        *n = n.split_whitespace().collect::<Vec<_>>().join(" ");
    }
    let names: Vec<(Option<f64>, String)> = names
        .into_iter()
        .map(|n| {
            let num = n.find(|c: char| matches!(c, '=' | ':' | ')' | '-')).and_then(|i| Some((n[..i].trim().parse::<f64>().ok()?, n[i + 1..].trim().to_string())));
            match num {
                Some((v, rest)) if !rest.is_empty() => (Some(v), rest),
                _ => (None, n),
            }
        })
        .collect();
    let names = if names.iter().any(|n| n.1.is_empty() || n.1.chars().count() > 32) { Vec::new() } else { names };
    let mut label = head.trim().trim_end_matches([':', '-', '.']).trim();
    loop {
        let low = label.to_lowercase();
        let Some(w) = ["cycle through", "cycle", "toggle", "switch", "swap", "change", "select", "turn on/off", "on/off"].iter().find(|w| low.starts_with(**w) && low[w.len()..].starts_with(' ')) else { break };
        label = label[w.len()..].trim();
    }
    let ok = !label.is_empty() && label.chars().count() <= 32 && label.split_whitespace().count() <= 5 && !label.contains(['=', ';']);
    (ok.then(|| label.to_string()), names)
}

/// The lines of a section before the comments at its end (those are above the next section's header).
fn body_len(lines: &[Line]) -> usize {
    lines.iter().rposition(|l| !matches!(l, Line::Comment(_))).map_or(0, |i| i + 1)
}

/// A key's name, for its label when the modder wrote no word for it.
fn key_label(s: &Section) -> String {
    let n = s.name.trim_start_matches('_');
    let n = n.split_once('_').filter(|(d, _)| d.chars().all(|c| c.is_ascii_digit())).map_or(n, |x| x.1);
    pretty(n.get(3..).unwrap_or(n))
}

/// Works out an expression's value (`$x + 1`, `$a == 2`): None when it names something only the game knows.
pub fn value(expr: &str, vars: &HashMap<String, f64>) -> Option<f64> {
    let toks = tokens(expr)?;
    let mut p = Parser { toks: &toks, at: 0, vars };
    let v = p.or()?;
    (p.at == toks.len()).then_some(v)
}

/// Works out an `if` condition. Numbers, `$vars`, `== != < > <= >=`, `&& ||`, `!`, `+ - * /` and brackets.
/// None when it names something only the game knows (DRAW_TYPE, time, another mod's variable): the caller
/// then takes the first branch, which is how a mod looks when it first loads.
pub fn eval(cond: &str, vars: &HashMap<String, f64>) -> Option<bool> {
    let toks = tokens(cond)?;
    let mut p = Parser { toks: &toks, at: 0, vars };
    let v = p.or()?;
    (p.at == toks.len()).then_some(v != 0.0)
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Var(String),
    Op(&'static str),
}

fn tokens(s: &str) -> Option<Vec<Tok>> {
    const OPS: [&str; 16] = ["==", "!=", "<=", ">=", "&&", "||", "<", ">", "!", "(", ")", "+", "-", "*", "/", "%"];
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let st = i;
            while i < b.len() && ((b[i] as char).is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Num(s[st..i].parse().ok()?));
        } else if c == '$' || c.is_ascii_alphabetic() || c == '_' || c == '\\' {
            let st = i;
            i += 1;
            while i < b.len() && ((b[i] as char).is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'\\' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Var(s[st..i].to_lowercase()));
        } else {
            let op = OPS.iter().find(|o| s[i..].starts_with(**o))?;
            out.push(Tok::Op(op));
            i += op.len();
        }
    }
    Some(out)
}

struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
    vars: &'a HashMap<String, f64>,
}

impl Parser<'_> {
    fn eat(&mut self, op: &str) -> bool {
        if matches!(self.toks.get(self.at), Some(Tok::Op(o)) if *o == op) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn or(&mut self) -> Option<f64> {
        let mut v = self.and()?;
        while self.eat("||") {
            let r = self.and()?;
            v = ((v != 0.0) || (r != 0.0)) as u8 as f64;
        }
        Some(v)
    }
    fn and(&mut self) -> Option<f64> {
        let mut v = self.cmp()?;
        while self.eat("&&") {
            let r = self.cmp()?;
            v = ((v != 0.0) && (r != 0.0)) as u8 as f64;
        }
        Some(v)
    }
    fn cmp(&mut self) -> Option<f64> {
        let l = self.sum()?;
        for op in ["==", "!=", "<=", ">=", "<", ">"] {
            if self.eat(op) {
                let r = self.sum()?;
                let t = match op {
                    "==" => (l - r).abs() < 1e-9,
                    "!=" => (l - r).abs() >= 1e-9,
                    "<=" => l <= r,
                    ">=" => l >= r,
                    "<" => l < r,
                    _ => l > r,
                };
                return Some(t as u8 as f64);
            }
        }
        Some(l)
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat("+") {
                v += self.product()?;
            } else if self.eat("-") {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }
    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat("*") {
                v *= self.unary()?;
            } else if self.eat("/") {
                let d = self.unary()?;
                v = if d == 0.0 { 0.0 } else { v / d };
            } else if self.eat("%") {
                let d = self.unary()?;
                v = if d == 0.0 { 0.0 } else { v % d };
            } else {
                return Some(v);
            }
        }
    }
    fn unary(&mut self) -> Option<f64> {
        if self.eat("!") {
            return Some((self.unary()? == 0.0) as u8 as f64);
        }
        if self.eat("-") {
            return Some(-self.unary()?);
        }
        if self.eat("(") {
            let v = self.or()?;
            return self.eat(")").then_some(v);
        }
        let t = self.toks.get(self.at)?.clone();
        self.at += 1;
        match t {
            Tok::Num(n) => Some(n),
            // a `$var` of this mod that nothing declares or sets is 0 in game (a key the modder took out); another
            // mod's (`$\\mod\\var`) and the game's (`time`) stay unknown
            Tok::Var(name) => match self.vars.get(name.trim_start_matches('$')) {
                Some(v) => Some(*v),
                None if name.starts_with('$') && !name.contains('\\') => Some(0.0),
                None => None,
            },
            Tok::Op(_) => None,
        }
    }
}


/// One switch of a mod's look (a toggle its keys flip in game).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Toggle {
    /// The variable, lower-case, without the `$`.
    pub var: String,
    /// The key section's name, spaced out ("KeySwapJacket" -> "Swap Jacket").
    pub label: String,
    /// The value the mod starts with.
    pub start: f64,
    pub values: Vec<f64>,
    /// A name per value.
    pub names: Vec<String>,
}

/// The object name in a comment an exporter writes above a draw: "Jacket (1234)" (XXMI Tools) or
/// "[sleeves] [53d3f4e5-1.004]  (28450)" (another exporter) -> "Jacket", "sleeves". None for what is not one: a
/// commented-out section or line, a divider ("Resources -----").
pub fn object_name(c: &str) -> Option<String> {
    let c = c.trim();
    let c = if c.starts_with('[') {
        let (first, rest) = c[1..].split_once(']')?;
        // "[TextureOverrideX]": a section, commented out
        if rest.trim().is_empty() || first.is_empty() {
            return None;
        }
        first
    } else {
        c
    };
    // older XXMI Tools: "CaesarHairA-vb0=6de24342.txt.001 (1490)", the object and the dump it came from
    let c = match c.split_once("-vb0=").or_else(|| c.split_once("-ib=")) {
        Some((name, _)) if !name.is_empty() && !name.contains(char::is_whitespace) => name,
        _ => c,
    };
    // (a sentence is a note to the modder, not a name: "Add slot check here to ...")
    if c.is_empty() || c.contains("---") || c.contains('=') || c.chars().count() > 48 || c.split_whitespace().count() > 6 {
        return None;
    }
    // a note, not an object's name ("Add slot check here to ... match_first_index.", "Modding Studio: end")
    if c.split_whitespace().count() > 6 || c.ends_with('.') || c.to_lowercase().starts_with("modding studio") {
        return None;
    }
    let c = c.rsplit_once(" (").filter(|(_, n)| n.trim().trim_end_matches(')').chars().all(|c| c.is_ascii_digit())).map_or(c, |(a, _)| a);
    Some(c.trim().to_string()).filter(|c| !c.is_empty())
}

/// ";Jacket [0 = Default] [1 = Off] [2 = Pulchra]" -> (Some("Jacket"), [(0, "Default"), (1, "Off"), (2, "Pulchra")]).
/// Also "Jacket: 0 = Default, 1 = Off" and "0 - Default | 1 - Off". A label alone only when values are named too.
fn var_note(c: &str) -> (Option<String>, Vec<(f64, String)>) {
    let c = c.trim();
    let mut names = Vec::new();
    let (head, rest) = match c.find('[') {
        Some(i) => (&c[..i], &c[i..]),
        None => match c.find(|ch: char| ch.is_ascii_digit() || ch == '-') {
            Some(i) => (&c[..i], &c[i..]),
            None => (c, ""),
        },
    };
    for part in rest.split(|ch| matches!(ch, '[' | ']' | ',' | '|' | ';')) {
        let part = part.trim();
        // "0 = Default", "0 - Default", "0: Default", or "0 Default" (a number, then the name)
        let plain = part.split_once(char::is_whitespace).filter(|(n, _)| n.parse::<f64>().is_ok());
        let Some((n, name)) = part.split_once('=').or_else(|| part.split_once(" - ")).or_else(|| part.split_once(':')).or(plain) else { continue };
        let (Ok(v), name) = (n.trim().parse::<f64>(), name.trim()) else { continue };
        // the bracket the list was in ("(0=normal, 1=robot-only)")
        let name = if name.contains('(') { name } else { name.trim_end_matches(')').trim() };
        if !name.is_empty() && name.chars().count() <= 40 && !names.iter().any(|(x, _): &(f64, String)| *x == v) {
            names.push((v, name.to_string()));
        }
    }
    if names.is_empty() {
        return (None, names);
    }
    let label = head.trim().trim_end_matches([':', '-', '(']).trim();
    let label = (!label.is_empty() && label.chars().count() <= 32 && label.split_whitespace().count() <= 5).then(|| label.to_string());
    (label, names)
}

/// Makes a toggle readable: the label without key words, `$`, pack tags or hashes ("Swapswapvar Top" -> "Top",
/// "$Socks" -> "Socks", "0 short" -> "Short"), and value names that are not tool markers, each name once.
fn tidy(t: &mut Toggle) {
    let junk = |l: &str| {
        let low = l.to_lowercase();
        low.starts_with("mark:") || low.starts_with("umc") || low.contains("presence_begin") || l.split(|c: char| !c.is_ascii_hexdigit()).any(|w| w.len() >= 8 && w.chars().any(|c| c.is_ascii_digit()))
    };
    let clean = |l: &str| -> String {
        let mut l = l.trim().trim_start_matches('$').trim().to_string();
        // a pack's tag: "__0_short" / "0 short"
        if let Some(r) = l.strip_prefix("__") {
            l = r.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches('_').to_string();
        } else if let Some((n, r)) = l.split_once(' ')
            && n.chars().all(|c| c.is_ascii_digit())
            && !r.is_empty()
        {
            l = r.to_string();
        }
        loop {
            let low = l.to_lowercase();
            let Some(w) = ["swapvar", "swapkey", "swap", "toggle", "cycle", "key", "$"].iter().find(|w| low.starts_with(**w) && l.len() > w.len()) else { break };
            l = l[w.len()..].trim_start_matches([' ', '_', '-', '.', ':']).to_string();
        }
        let l = pretty(&l);
        let mut c = l.chars();
        match c.next() {
            Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
            None => String::new(),
        }
    };
    let mut label = if junk(&t.label) { String::new() } else { clean(&t.label) };
    if label.is_empty() || label == "Look" || label.chars().all(|c| c.is_ascii_digit() || c == ' ') {
        label = clean(&t.var);
    }
    if label.is_empty() || label.chars().all(|c| c.is_ascii_digit() || c == ' ') {
        label = "Look".into();
    }
    t.label = label;
    let named: Vec<String> = t.names.clone();
    for (i, n) in t.names.iter_mut().enumerate() {
        if junk(n) || named.iter().filter(|m| *m == n).count() > 1 {
            *n = format!("Option {}", i + 1);
        }
    }
}

/// A key section named only by its key: "Swap1", "Swap UP", "Swap=", "Toggle 3".
fn generic_key(label: &str) -> bool {
    let rest: String = label
        .to_lowercase()
        .replace("swap", "")
        .replace("toggle", "")
        .replace("cycle", "")
        .replace("key", "")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    // a word that only numbers the key ("Row0", "Option 3", "Slot2", "Btn 1")
    let numbered = ["row", "option", "opt", "slot", "btn", "button", "item", "entry", "line", "sel", "page", "num", "index", "idx", "var", "value", "val", "set", "mode", "k"]
        .iter()
        .any(|w| rest.strip_prefix(w).is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit())));
    numbered || rest.chars().all(|c| c.is_ascii_digit()) || matches!(rest.as_str(), "up" | "down" | "left" | "right" | "a1" | "a2" | "a3" | "b1" | "b2")
        || (rest.len() <= 2 && rest.chars().any(|c| c.is_ascii_digit()))
}

/// `generic_key`, also for a key named after its keys alone ("Swap altUP", "SwapaltDOWN", "Swap LOW").
fn bare_key(label: &str) -> bool {
    let l = label.to_lowercase().replace("alt", "").replace("ctrl", "").replace("shift", "").replace("low", "down");
    generic_key(label) || generic_key(&l)
}

fn fmt(v: f64) -> String {
    if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v}") }
}

/// What `Ini::walk_refs` carries across the command lists it follows: the part named above the next draw, the
/// index buffer bound, the resources bound since the last draw.
#[derive(Default)]
struct RefWalk {
    part: Option<String>,
    ib: Option<String>,
    bound: Vec<String>,
}

/// The words of a part or resource name, without the words that only say what kind of resource it is:
/// "ResourceStkRippedBlackMatchedDiff" -> ["Stk", "Ripped", "Black", "Matched"], "20_Swimsuit.Base.Lower.T" ->
/// ["Swimsuit", "Base", "Lower", "T"].
fn name_words(n: &str) -> Vec<String> {
    // "picture@index buffer": both names' words
    if let Some((a, b)) = n.split_once('@') {
        let mut w = name_words(a);
        for x in name_words(b) {
            if !w.iter().any(|y| y.eq_ignore_ascii_case(&x)) {
                w.push(x);
            }
        }
        return w;
    }
    let n = n.trim();
    let n = if n.len() > 8 && n[..8].eq_ignore_ascii_case("resource") { &n[8..] } else { n };
    const KIND: &[&str] = &[
        "ib", "vb", "buf", "buffer", "diffuse", "diff", "lightmap", "lm", "materialmap", "mm", "normalmap", "nm", "normal", "map", "tex", "texture",
        "texcoord", "position", "pos", "blend", "dds", "png", "glow", "glowmap", "mask", "lod",
    ];
    let mut words: Vec<String> = Vec::new();
    for part in n.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut w = String::new();
        let mut prev: Option<char> = None;
        let cs: Vec<char> = part.chars().collect();
        for (i, &c) in cs.iter().enumerate() {
            // a new word at a capital after a small letter or a digit, or at the last capital of a run before a
            // small letter ("IBJacket" -> IB Jacket, "P0Diff" -> P0 Diff)
            let next_low = cs.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if c.is_ascii_uppercase() && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit() || (p.is_ascii_uppercase() && next_low)) {
                words.push(std::mem::take(&mut w));
            }
            w.push(c);
            prev = Some(c);
        }
        words.push(w);
    }
    // a kind numbered ("Diffuse2", "Map3") or lettered as the part's index buffer is ("AIB" of BodyAIB) is a kind too
    let kind = |w: &str| {
        let l = w.to_lowercase();
        let bare = l.trim_end_matches(|c: char| c.is_ascii_digit());
        KIND.contains(&bare) || (l.len() == 3 && l.ends_with("ib") && l.starts_with(|c: char| ('a'..='h').contains(&c)))
    };
    words.retain(|w| !w.is_empty() && !kind(w) && !w.chars().all(|c| c.is_ascii_digit()));
    words
}

/// "SwapJacket_2" -> "Swap Jacket 2".
fn pretty(s: &str) -> String {
    let mut o = String::new();
    let mut prev: Option<char> = None;
    for c in s.chars() {
        if c == '_' || c == '-' {
            o.push(' ');
        } else {
            if c.is_uppercase() && prev.is_some_and(|p| p.is_lowercase()) {
                o.push(' ');
            }
            o.push(c);
        }
        prev = Some(c);
    }
    let o = o.split_whitespace().collect::<Vec<_>>().join(" ");
    if o.is_empty() { "Look".into() } else { o }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggles_take_the_modders_notes() {
        let ini = Ini::parse(
            "[Constants]\n;Jacket [0 = Default] [1 = Off] [2 = Pulchra]\nglobal persist $jacket = 0\nglobal $helpVisible = 0\n\
             [Present]\nif $helpVisible == 1\nendif\n[KeySwapMenu]\nkey = H\n$helpVisible = 0,1\nrun = CommandListHelp\n\
             [CommandListHelp]\nif $helpVisible == 0\n; Turn off help\nendif\n[KeySwap1]\nkey = CTRL 1\n$jacket = 0,1,2\n\
             [TextureOverrideBody]\nhash = 1\nrun = CommandListBody\n[CommandListBody]\nif $jacket == 0\nendif\n",
        );
        let t = ini.toggles();
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!(t[0].label, "Jacket");
        assert_eq!(t[0].names, ["Default", "Off", "Pulchra"]);
        assert_eq!(var_note("Legs: 0 = Default, 1 = Stockings").1, [(0.0, "Default".into()), (1.0, "Stockings".into())]);
        assert_eq!(var_note("0 Original, 1 Huohuo Blonde, 2 Dark Blue").1.len(), 3);
        assert_eq!(var_note("ROBOT master toggle (0=normal, 1=robot-only)"), (Some("ROBOT master toggle".into()), vec![(0.0, "normal".into()), (1.0, "robot-only".into())]));
        let k = Ini::parse("[KeySwapEyes]\nkey = 4\n$eyes = 0,1\n; 0 Original, 1 Red\n[TextureOverrideA]\nif $eyes == 1\nendif\n").toggles();
        assert_eq!(k[0].names, ["Original", "Red"]);
        assert!(generic_key("Swap UP") && generic_key("Swap=") && generic_key("Swap A1") && !generic_key("Swap Jacket"));
    }

    #[test]
    fn two_looks_that_each_draw_their_own_parts_are_named_after_them() {
        // value 0 draws the scooter, value 1 the sleigh: not an on and an off
        let ini = Ini::parse(
            "[Constants]\nglobal persist $ride = 0\nglobal persist $hat = 0\n[KeyRide]\nkey = alt VK_RIGHT\ntype = cycle\n$ride = 0,1\n\
             [TextureOverrideScooterA]\nhash = 651f4fd5\nmatch_first_index = 0\n\
             ; ScooterA_1_Platform (4548)\nif $ride == 0\ndrawindexed = 13455, 5970, 0\nendif\n\
             ; ScooterA_2_Sleigh (8984)\nif $ride == 1\ndrawindexed = 35880, 19425, 0\nendif\n\
             [TextureOverrideHat]\nhash = 11111111\nmatch_first_index = 0\n; Hat (12)\nif $hat == 1\ndrawindexed = 3,0,0\nendif\n\
             [KeyHat]\nkey = H\ntype = cycle\n$hat = 0,1\n",
        );
        let t = ini.toggles();
        let by = |v: &str| t.iter().find(|x| x.var == v).unwrap_or_else(|| panic!("{v} in {t:?}"));
        let ride = by("ride");
        assert_eq!(ride.names.len(), 2);
        assert!(ride.names[0].contains("Platform") && ride.names[1].contains("Sleigh"), "{:?}", ride.names);
        // one value drawing a thing, the other nothing: still an on and an off
        assert_eq!(by("hat").names, ["Off", "On"]);
        // the toggle named after one of the two (bare legs or socks): an on and off of the socks
        let socks = Ini::parse(
            "[Constants]\nglobal persist $socks = 1\n[KeySocks]\nkey = S\ntype = cycle\n$socks = 0,1\n\
             [TextureOverrideLegs]\nhash = 22222222\nmatch_first_index = 0\n; Legs (9)\nif $socks == 0\ndrawindexed = 9,0,0\nendif\n\
             ; Socks (9)\nif $socks == 1\ndrawindexed = 9,9,0\nendif\n",
        )
        .toggles();
        assert_eq!(socks[0].names, ["Off", "On"]);
        // a word of the toggle's name inside one look's name is not enough: "Top" is a shirt or a leotard top
        let top = Ini::parse(
            "[Constants]\nglobal persist $top = 0\n[KeyTop]\nkey = T\ntype = cycle\n$top = 0,1\n\
             [TextureOverrideBody]\nhash = 33333333\nmatch_first_index = 0\n; Shirt (9)\nif $top == 0\ndrawindexed = 9,0,0\nendif\n\
             ; LeotardTop (9)\nif $top == 1\ndrawindexed = 9,9,0\nendif\n",
        )
        .toggles();
        assert!(top[0].names[0].contains("Shirt") && top[0].names[1].contains("Leotard"), "{:?}", top[0].names);
        // one look is the other with the thing the toggle is named after: an on and off of it
        let charm = Ini::parse(
            "[Constants]\nglobal persist $charm = 0\n[KeyCharm]\nkey = C\ntype = cycle\n$charm = 0,1\n\
             [TextureOverrideSword]\nhash = 44444444\nmatch_first_index = 0\n; SwordBlade (9)\nif $charm == 0\ndrawindexed = 9,0,0\nendif\n\
             ; SwordBladeCharm (9)\nif $charm == 1\ndrawindexed = 9,9,0\nendif\n",
        )
        .toggles();
        assert_eq!(charm[0].names, ["Off", "On"]);
    }

    #[test]
    fn key_list_in_the_notes_names_toggles() {
        // keys named only by the mod and a row number; the modder's list of keys at the top says what each does
        let ini = Ini::parse(
            "; Controls:\n;   Alt + H : Toggle GUI Panel\n;   Alt + . : Cycle Stockings (20D Black / Torn / Bare)\n\
             ;   Alt + ] : Toggle Twin Streamers (Shown / Hidden)\n;   Alt+; - Spear Banner\n\
             [Constants]\nglobal persist $stocking = 0\nglobal persist $streamers = 0\nglobal persist $flag_mode = 0\nglobal persist $gloves = 0\n\
             [KeyMyModGui]\nkey = no_ctrl alt H\n$gui = 0,1\n\
             [KeyMyModRow0]\nkey = no_ctrl no_shift alt VK_OEM_PERIOD\ntype = cycle\n$stocking = 0,1,2\n\
             [KeyMyModRow1]\nkey = no_ctrl no_shift alt VK_OEM_6\ntype = cycle\n$streamers = 0,1\n\
             [KeyMyModRow2]\nkey = no_ctrl no_shift alt VK_OEM_1\ntype = cycle\n$flag_mode = 0,1\n\
             [KeyMyModRow3]\nkey = no_ctrl no_shift alt VK_OEM_4\ntype = cycle\n$gloves = 0,1\n\
             [TextureOverrideBody]\nhash = 1\nif $stocking == 1\nendif\nif $streamers == 0\ndrawindexed = 3,0,0\nendif\n\
             if $flag_mode == 1\nendif\nif $gloves == 1\ndrawindexed = 3,3,0\nendif\n",
        );
        let t = ini.toggles();
        let by = |v: &str| t.iter().find(|x| x.var == v).unwrap_or_else(|| panic!("{v} in {t:?}"));
        assert_eq!(by("stocking").label, "Stockings");
        assert_eq!(by("stocking").names, ["20D Black", "Torn", "Bare"]);
        assert_eq!(by("streamers").label, "Twin Streamers");
        assert_eq!(by("streamers").names, ["Shown", "Hidden"]);
        assert_eq!(by("flag_mode").label, "Spear Banner");
        assert_eq!(by("flag_mode").names, ["Off", "On"]);
        // nothing in the notes: the variable, and what it draws tells on from off
        assert_eq!(by("gloves").label, "Gloves");
        assert_eq!(by("gloves").names, ["Off", "On"]);
        assert_eq!(ini.key_label("KeyMyModRow0"), "Row0");
        assert!(generic_key("Row0") && generic_key("Option 3") && !generic_key("Rowing"));
        assert_eq!(key_said("Ctrl + Alt + 5: Hair", "ctrl alt 5").as_deref(), Some("Hair"));
        assert_eq!(key_said("Alt + 5: Hair", "ctrl alt 5"), None);
        assert_eq!(key_said("5 - Hair", "5").as_deref(), Some("Hair"));
        assert_eq!(key_said("Press 5 for 15 seconds", "5"), None);
        assert_eq!(key_said("F1: help", "VK_F10"), None);
        // numbered by the modder, with notes in square brackets; a key written as its own character
        let d = describe("Cycle Stocking Style  (0=Bare, 1=Sheer PH [default], 2=Banded PH)");
        assert_eq!(d.0.as_deref(), Some("Stocking Style"));
        assert_eq!(d.1, [(Some(0.0), "Bare".to_string()), (Some(1.0), "Sheer PH".to_string()), (Some(2.0), "Banded PH".to_string())]);
        assert_eq!(key_said("  ,        : Cycle Stocking Style", "no_modifiers ,").as_deref(), Some("Cycle Stocking Style"));
        assert_eq!(key_said("  [;] key  : Cycle Lace Panty Color", "no_modifiers VK_OEM_1").as_deref(), Some("Cycle Lace Panty Color"));
        // notes with characters wider than a byte (a Chinese mod's arrows)
        for k in ["VK_UP", "up", "1", "no_modifiers ,"] {
            key_said("\u{2191}\u{2191} \u{5207}\u{6362} , 1 up: x", k);
        }
        assert_eq!(key_said("\u{2191} ctrl+1\u{ff1a}\u{53d1}\u{578b}", "ctrl 1").as_deref(), Some("\u{53d1}\u{578b}"));
    }

    #[test]
    fn toggle_labels_are_tidied() {
        let mut t = Toggle { var: "__0_swapvartop".into(), label: "Swapswapvar Top".into(), start: 0.0, values: vec![0.0, 1.0, 2.0], names: vec!["UMC_PRESENCE_BEGIN".into(), "a".into(), "a".into()] };
        tidy(&mut t);
        assert_eq!(t.label, "Top");
        assert_eq!(t.names, ["Option 1", "Option 2", "Option 3"]);
        let mut t = Toggle { var: "__0_short".into(), label: "0 short".into(), start: 0.0, values: vec![], names: vec![] };
        tidy(&mut t);
        assert_eq!(t.label, "Short");
        let mut t = Toggle { var: "socks".into(), label: "$Socks".into(), start: 0.0, values: vec![], names: vec![] };
        tidy(&mut t);
        assert_eq!(t.label, "Socks");
        let mut t = Toggle { var: "tattoo".into(), label: "MARK:Constants".into(), start: 0.0, values: vec![], names: vec![] };
        tidy(&mut t);
        assert_eq!(t.label, "Tattoo");
    }

    #[test]
    fn parses_sections_and_conditions() {
        let ini = Ini::parse("\u{feff}; head\n[Constants]\nglobal persist $swap = 1\n[TextureOverrideA]\nhash = abc\n; Jacket (10)\nif $swap == 1\ndrawindexed = 3, 0, 0\nelse if $swap == 0\nelse\nendif\n");
        assert_eq!(ini.sections.len(), 2);
        assert_eq!(ini.get("textureoverridea", "HASH"), Some("abc"));
        let s = ini.section("TextureOverrideA").unwrap();
        assert_eq!(s.lines[1], Line::Comment("Jacket (10)".into()));
        assert_eq!(s.lines[2], Line::If("$swap == 1".into()));
        assert_eq!(s.lines[4], Line::ElseIf("$swap == 0".into()));
        assert_eq!(s.lines[5], Line::Else);
        assert_eq!(ini.constants().get("swap"), Some(&1.0));
    }

    #[test]
    fn looks_from_keys() {
        let ini = Ini::parse("[Constants]\nglobal persist $jacket = 1\nglobal persist $unused = 0\n[KeySwapJacket]\nkey = VK_DOWN\ntype = cycle\n$jacket = 0,1,2\n[KeyOther]\n$unused = 0,1\n[TextureOverrideA]\nif $jacket == 0\n; Coat\ndrawindexed = 3, 0, 0\nelse if $jacket == 1\n; Jacket (10)\ndrawindexed = 3, 3, 0\nendif\n");
        let t = ini.toggles();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].var, "jacket");
        assert_eq!(t[0].label, "Jacket");
        assert_eq!(t[0].start, 1.0);
        assert_eq!(t[0].values, vec![0.0, 1.0, 2.0]);
        assert_eq!(t[0].names, vec!["Coat", "Jacket", "Option 3"]);
    }

    #[test]
    fn object_names() {
        assert_eq!(object_name("Jacket (1234)").as_deref(), Some("Jacket"));
        assert_eq!(object_name("[sleeves] [53d3f4e5-1.004]  (28450)").as_deref(), Some("sleeves"));
        assert_eq!(object_name("[TextureOverrideErenBodyALightMap.LOD1]"), None);
        assert_eq!(object_name("Resources -------------------------"), None);
        assert_eq!(object_name("hash = 5c33833e"), None);
        assert_eq!(object_name("Add slot check here to compatible with ZZMI if you manually add more ps slot"), None);
        assert_eq!(object_name("Add slot check here to compatible with ZZMI if you manually add more ps slot replace."), None);
        assert_eq!(object_name("Modding Studio: end"), None);
        assert_eq!(object_name("Belt.001").as_deref(), Some("Belt.001"));
        assert_eq!(object_name("CaesarHairA-vb0=6de24342.txt.001 (1490)").as_deref(), Some("CaesarHairA"));
    }

    #[test]
    fn key_comment_names_a_toggle() {
        let ini = Ini::parse("[Constants]\nglobal persist $swapkey0 = 1\n[KeySwap0]\nkey = 1\n$swapkey0 = 1,0\n;sleeves\n[CommandListA]\nif $swapkey0 == 1\n; [sleeves] [53d3f4e5-1.004]  (28450)\ndrawindexed = 3,0,0\nendif\n");
        let t = ini.toggles();
        assert_eq!(t[0].label, "Sleeves");
        assert_eq!(t[0].names, vec!["Off", "sleeves"]);
    }

    #[test]
    fn a_comment_above_the_next_key_is_not_this_keys() {
        let ini = Ini::parse("[KeySwapEars]\nkey = 1\n$ears = 0,1\n[KeySwapTail]\nkey = 2\n$tail = 0,1\n; Hold U to scroll forward\n[KeyHoldForward]\nkey = U\ntype = hold\n$fwd = 1\n");
        assert_eq!(ini.key_label("KeySwapTail"), "Swap Tail");
        // and not the key after's either: a heading over the keys ("; Keys for Toggles") reads the same
        assert_eq!(ini.key_label("KeyHoldForward"), "Hold Forward");
        let ini = Ini::parse("[KeyAccBows]\nkey = 8\n$acc_bows = 1,0\n; =====\n; Frame update\n; =====\n[Present]\nrun = CommandListUpdate\n");
        assert_eq!(ini.key_label("KeyAccBows"), "Acc Bows");
    }

    #[test]
    fn frame_flags_hold_while_drawn() {
        let ini = Ini::parse("[Constants]\nglobal $seen = 0\nglobal $stage = 0\nglobal persist $body = 1\nglobal $once = 0\nglobal $skinned = 0\n[Present]\npost $seen = 0\npost $stage = 0\npost $skinned = 0\n[KeyBody]\n$body = 0,1\n[TextureOverrideBlend]\nhash = 1\nif DRAW_TYPE == 1 && vs-t0 !== null\n$seen = 1\n$once = 1\nendif\n[TextureOverrideBody]\nhash = 2\n$skinned = 0\nif $engaged\n$skinned = 1\nendif\n[CommandListA]\nif ps-t3 == 5\n$stage = 7\nelse\n$stage = 9\nendif\n");
        let f = ini.frame_flags();
        // reset every frame and set to one value while drawn
        assert_eq!(f.get("seen"), Some(&1.0));
        // two values: which one holds is the game's to say
        assert_eq!(f.get("stage"), None);
        // cleared and set again by the draw itself: worked out there, not held
        assert_eq!(f.get("skinned"), None);
        // never put back: not a per-frame flag
        assert_eq!(f.get("once"), None);
        assert_eq!(f.get("body"), None);
    }

    #[test]
    fn conditions() {
        let vars: HashMap<String, f64> = [("a".to_string(), 1.0), ("b".to_string(), 0.0)].into();
        assert_eq!(eval("$a == 1", &vars), Some(true));
        assert_eq!(eval("$a == 1 && $b == 1", &vars), Some(false));
        assert_eq!(eval("($a + 1) >= 2 || $b", &vars), Some(true));
        assert_eq!(eval("!$b", &vars), Some(true));
        assert_eq!(eval("DRAW_TYPE == 1", &vars), None);
        assert_eq!(eval("$\\other\\x == 1", &vars), None);
        // a key the modder took out: 0, as in game
        assert_eq!(eval("$swapkey1 == 1", &vars), Some(false));
    }
}
