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
                if let Some(s) = ini.sections.last_mut() {
                    s.lines.push(Line::Comment(c.trim().to_string()));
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
            Tok::Var(name) => self.vars.get(name.trim_start_matches('$')).copied(),
            Tok::Op(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn conditions() {
        let vars: HashMap<String, f64> = [("a".to_string(), 1.0), ("b".to_string(), 0.0)].into();
        assert_eq!(eval("$a == 1", &vars), Some(true));
        assert_eq!(eval("$a == 1 && $b == 1", &vars), Some(false));
        assert_eq!(eval("($a + 1) >= 2 || $b", &vars), Some(true));
        assert_eq!(eval("!$b", &vars), Some(true));
        assert_eq!(eval("DRAW_TYPE == 1", &vars), None);
        assert_eq!(eval("$\\other\\x == 1", &vars), None);
    }
}
