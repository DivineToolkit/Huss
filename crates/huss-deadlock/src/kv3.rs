//! A reader for Valve's KV3 text format (what Source 2 Viewer writes for decompiled particles, materials and
//! models, and for `-b DATA` block dumps): `{ key = value ... }`, `[ a, b, ]`, `"strings"`, `"""multi-line"""`,
//! numbers, true/false/null, and typed values like `resource:"path"`. A port of 1.2.7's kv3.js, except that
//! integers keep every bit (mesh group masks are full 64-bit values, which JavaScript numbers could not hold).

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    /// Integers past i64::MAX (64-bit masks such as 18446744073709551615).
    UInt(u64),
    Float(f64),
    Str(String),
    Arr(Vec<Value>),
    /// Keys in file order.
    Obj(Vec<(String, Value)>),
}

#[derive(Debug, Clone)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(o) => o.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Arr(a) => Some(a),
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Value::Int(i) => Some(i as f64),
            Value::UInt(u) => Some(u as f64),
            Value::Float(f) => Some(f),
            _ => None,
        }
    }
    /// The value as an unsigned 64-bit integer (negative integers wrap like a C cast).
    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Value::Int(i) => Some(i as u64),
            Value::UInt(u) => Some(u),
            Value::Float(f) if f.fract() == 0.0 && f.is_finite() => Some(f as i64 as u64),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Value::Bool(b) => Some(b),
            _ => None,
        }
    }

    /// Depth-first, in file order: the first value stored under `key` anywhere in the tree.
    pub fn find(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(o) => {
                for (k, v) in o {
                    if k == key {
                        return Some(v);
                    }
                    if let Some(f) = v.find(key) {
                        return Some(f);
                    }
                }
                None
            }
            Value::Arr(a) => a.iter().find_map(|v| v.find(key)),
            _ => None,
        }
    }

    /// Every string in the tree, depth-first in file order.
    pub fn strings<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Value::Str(s) => out.push(s),
            Value::Arr(a) => a.iter().for_each(|v| v.strings(out)),
            Value::Obj(o) => o.iter().for_each(|(_, v)| v.strings(out)),
            _ => {}
        }
    }

    /// As JSON, the way 1.2.7 stored it (JSON.stringify of the parsed object): NaN and infinities become null.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as J;
        match self {
            Value::Null => J::Null,
            Value::Bool(b) => J::Bool(*b),
            Value::Int(i) => J::from(*i),
            Value::UInt(u) => J::from(*u),
            // whole numbers as JSON.stringify writes them (1, not 1.0)
            Value::Float(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15 => J::from(*f as i64),
            Value::Float(f) => serde_json::Number::from_f64(*f).map(J::Number).unwrap_or(J::Null),
            Value::Str(s) => J::String(s.clone()),
            Value::Arr(a) => J::Array(a.iter().map(|v| v.to_json()).collect()),
            Value::Obj(o) => {
                // JS objects keep the last value of a repeated key, at the first key's place
                let mut m = serde_json::Map::new();
                for (k, v) in o {
                    m.insert(k.clone(), v.to_json());
                }
                J::Object(m)
            }
        }
    }
}

struct P<'a> {
    t: &'a [u8],
    s: &'a str,
    i: usize,
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)
}

impl<'a> P<'a> {
    fn starts(&self, pat: &str) -> bool {
        self.t[self.i.min(self.t.len())..].starts_with(pat.as_bytes())
    }
    fn at(&self) -> Option<u8> {
        self.t.get(self.i).copied()
    }
    fn ws(&mut self) {
        let n = self.t.len();
        loop {
            while self.i < n && is_ws(self.t[self.i]) {
                self.i += 1;
            }
            if self.starts("//") {
                while self.i < n && self.t[self.i] != b'\n' {
                    self.i += 1;
                }
                continue;
            }
            if self.starts("/*") {
                self.i = match find(self.t, b"*/", self.i) {
                    Some(e) => e + 2,
                    None => n,
                };
                continue;
            }
            break;
        }
    }
    fn str(&mut self) -> Result<String, Error> {
        if self.starts("\"\"\"") {
            let e = find(self.t, b"\"\"\"", self.i + 3).ok_or_else(|| Error("KV3: unterminated string".into()))?;
            let s = self.s[self.i + 3..e].to_string();
            self.i = e + 3;
            return Ok(s);
        }
        self.i += 1;
        let n = self.t.len();
        let mut out: Vec<u8> = Vec::new();
        while self.i < n && self.t[self.i] != b'"' {
            if self.t[self.i] == b'\\' {
                // as kv3.js: the backslash goes, the next character is kept as it is
                if let Some(&c) = self.t.get(self.i + 1) {
                    out.push(c);
                }
                self.i += 2;
            } else {
                out.push(self.t[self.i]);
                self.i += 1;
            }
        }
        self.i += 1;
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
    fn snippet(&self) -> String {
        let s = self.i.min(self.t.len());
        let e = (s + 20).min(self.t.len());
        format!("{:?}", String::from_utf8_lossy(&self.t[s..e]))
    }
    fn value(&mut self) -> Result<Value, Error> {
        self.ws();
        let n = self.t.len();
        match self.at() {
            Some(b'{') => {
                self.i += 1;
                let mut o = Vec::new();
                loop {
                    self.ws();
                    if self.i >= n {
                        return Err(Error("KV3: the file ends inside { }".into()));
                    }
                    if self.t[self.i] == b'}' {
                        self.i += 1;
                        return Ok(Value::Obj(o));
                    }
                    let at = self.i;
                    let key = if self.t[self.i] == b'"' {
                        self.str()?
                    } else {
                        let s = self.i;
                        while self.i < n && (self.t[self.i].is_ascii_alphanumeric() || self.t[self.i] == b'_' || self.t[self.i] == b'.') {
                            self.i += 1;
                        }
                        self.s[s..self.i].to_string()
                    };
                    self.ws();
                    if self.at() == Some(b'=') {
                        self.i += 1;
                    }
                    let v = self.value()?;
                    o.push((key, v));
                    self.ws();
                    if self.at() == Some(b',') {
                        self.i += 1;
                    }
                    if self.i == at {
                        return Err(Error(format!("KV3: cannot read {}", self.snippet())));
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    self.ws();
                    if self.i >= n {
                        return Err(Error("KV3: the file ends inside [ ]".into()));
                    }
                    if self.t[self.i] == b']' {
                        self.i += 1;
                        return Ok(Value::Arr(a));
                    }
                    let at = self.i;
                    a.push(self.value()?);
                    self.ws();
                    if self.at() == Some(b',') {
                        self.i += 1;
                    }
                    if self.i == at {
                        return Err(Error(format!("KV3: cannot read {}", self.snippet())));
                    }
                }
            }
            Some(b'"') => Ok(Value::Str(self.str()?)),
            _ => {
                // a bare word: a number, true/false/null, or a typed value (resource:"...", soundevent:"...")
                let s = self.i;
                while self.i < n && (self.t[self.i].is_ascii_alphanumeric() || b"_.+-:".contains(&self.t[self.i])) {
                    self.i += 1;
                }
                let word = &self.s[s..self.i];
                if word.ends_with(':') && self.at() == Some(b'"') {
                    return Ok(Value::Str(self.str()?));
                }
                Ok(match word {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    "null" => Value::Null,
                    _ => number(word).unwrap_or_else(|| Value::Str(word.to_string())),
                })
            }
        }
    }
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from > hay.len() {
        return None;
    }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// A bare word as JavaScript's Number() reads it; None when it is not a number.
fn number(w: &str) -> Option<Value> {
    if w.is_empty() {
        // Number('') is 0: the caller then sees nothing was read and reports it
        return Some(Value::Int(0));
    }
    if let Ok(i) = w.parse::<i64>() {
        return Some(Value::Int(i));
    }
    if let Ok(u) = w.parse::<u64>() {
        return Some(Value::UInt(u));
    }
    let (sign, body) = match w.as_bytes()[0] {
        b'-' => (-1.0, &w[1..]),
        b'+' => (1.0, &w[1..]),
        _ => (1.0, w),
    };
    if body == "Infinity" {
        return Some(Value::Float(sign * f64::INFINITY));
    }
    if let Some(h) = w.strip_prefix("0x").or_else(|| w.strip_prefix("0X")) {
        return u64::from_str_radix(h, 16).ok().map(Value::UInt);
    }
    // only what Number() accepts: digits, one point, an exponent (Rust would also take "inf" and "nan")
    if !body.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-')) || !body.bytes().any(|c| c.is_ascii_digit()) {
        return None;
    }
    w.parse::<f64>().ok().map(Value::Float)
}

/// Parses KV3 text: the first `{ }` after an optional `<!-- kv3 ... -->` header.
pub fn parse(text: &str) -> Result<Value, Error> {
    let t = text.as_bytes();
    let mut i = find(t, b"{", 0).unwrap_or(t.len());
    if text.starts_with("<!--") {
        let h = find(t, b"-->", 0).unwrap_or(0);
        i = find(t, b"{", h).unwrap_or(t.len());
    }
    let mut p = P { t, s: text, i };
    p.value()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kv3() {
        let text = r#"<!-- kv3 encoding:text:version{e21c7f3c} format:generic:version{7412167c} -->
{
	m_name = "models/a.vmdl" // a comment
	/* block
	   comment */
	m_list = [ 1, -2, 3.5, 18446744073709551615, ]
	m_flag = true
	m_none = null
	m_ref = resource:"materials/x.vmat"
	m_text = """
line "one"
"""
	"quoted key" = "esc\"aped\n"
	m_bare = SOME_ENUM
	m_obj = { a = 1, b = [ { c = 2 } ] }
	m_exp = 1e-3
}"#;
        let v = parse(text).unwrap();
        assert_eq!(v.get("m_name").unwrap().as_str(), Some("models/a.vmdl"));
        let l = v.get("m_list").unwrap().as_array().unwrap();
        assert_eq!(l[0], Value::Int(1));
        assert_eq!(l[1], Value::Int(-2));
        assert_eq!(l[2], Value::Float(3.5));
        assert_eq!(l[3], Value::UInt(u64::MAX));
        assert_eq!(v.get("m_flag"), Some(&Value::Bool(true)));
        assert_eq!(v.get("m_none"), Some(&Value::Null));
        assert_eq!(v.get("m_ref").unwrap().as_str(), Some("materials/x.vmat"));
        assert_eq!(v.get("m_text").unwrap().as_str(), Some("\nline \"one\"\n"));
        assert_eq!(v.get("quoted key").unwrap().as_str(), Some("esc\"apedn"));
        assert_eq!(v.get("m_bare").unwrap().as_str(), Some("SOME_ENUM"));
        assert_eq!(v.find("c"), Some(&Value::Int(2)));
        assert_eq!(v.get("m_exp"), Some(&Value::Float(0.001)));
        let j = v.to_json();
        assert_eq!(j["m_obj"]["b"][0]["c"], 2);
    }

    #[test]
    fn errors() {
        assert!(parse("{ a = 1").is_err());
        assert!(parse("{ a = [ 1, 2 }").is_err());
        assert!(parse("{ a = \"\"\"never ends }").is_err());
    }

    #[test]
    fn numbers_like_js() {
        assert_eq!(number("inf"), None);
        assert_eq!(number("nan"), None);
        assert_eq!(number("-Infinity"), Some(Value::Float(f64::NEG_INFINITY)));
        assert_eq!(number(".5"), Some(Value::Float(0.5)));
        assert_eq!(number("5."), Some(Value::Float(5.0)));
        assert_eq!(number("abc"), None);
    }
}
