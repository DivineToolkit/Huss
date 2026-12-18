//! Text engine data (ag-psd engineData.js parseEngineData) and the part of text.js decodeEngineData the
//! thumbnail model keeps: the words, the font, size, caps, tracking, fill colour and justification.

use serde_json::{Map, Value};

fn ws(c: u8) -> bool {
    c == 32 || c == 10 || c == 13 || c == 9
}
fn numch(c: u8) -> bool {
    c.is_ascii_digit() || c == b'.' || c == b'-'
}

/// JS parseFloat of a run of [0-9.-]: the longest prefix that is a number, NaN when none.
fn parse_float(s: &str) -> f64 {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - ds;
    if i < b.len() && b[i] == b'.' {
        let j = i + 1;
        let mut k = j;
        while k < b.len() && b[k].is_ascii_digit() {
            k += 1;
        }
        digits += k - j;
        if digits > 0 {
            i = k;
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    s[..i].parse::<f64>().unwrap_or(f64::NAN)
}

enum Top {
    Val(Value),
    Key(String),
}

pub fn parse(data: &[u8]) -> Result<Value, String> {
    let mut i = 0usize;
    let mut stack: Vec<Top> = Vec::new();
    let mut root: Option<Value> = None;

    // A finished container is attached to its parent when it is popped (values are built bottom-up here,
    // unlike ag-psd's shared references; the result is the same tree).
    fn attach(stack: &mut Vec<Top>, root: &mut Option<Value>, v: Value) -> Result<(), String> {
        match stack.last_mut() {
            None => {
                *root = Some(v);
                Ok(())
            }
            Some(Top::Key(_)) => {
                let k = match stack.pop() {
                    Some(Top::Key(k)) => k,
                    _ => unreachable!(),
                };
                match stack.last_mut() {
                    Some(Top::Val(Value::Object(m))) => {
                        m.insert(k, v);
                        Ok(())
                    }
                    _ => Err("Invalid data".into()),
                }
            }
            Some(Top::Val(Value::Array(a))) => {
                a.push(v);
                Ok(())
            }
            _ => Err("Invalid data".into()),
        }
    }
    fn get_text(data: &[u8], i: &mut usize) -> String {
        let byte = |i: &mut usize| -> u8 {
            let mut b = data.get(*i).copied().unwrap_or(0);
            *i += 1;
            if b == 92 {
                b = data.get(*i).copied().unwrap_or(0);
                *i += 1;
            }
            b
        };
        if data.get(*i) == Some(&41) {
            *i += 1;
            return String::new();
        }
        if data.get(*i) != Some(&0xFE) || data.get(*i + 1) != Some(&0xFF) {
            let mut s = String::new();
            while *i < data.len() && data[*i] != 41 {
                s.push(byte(i) as char);
            }
            *i += 1;
            return s;
        }
        *i += 2;
        let mut units = Vec::new();
        while *i < data.len() && data[*i] != 41 {
            let hi = byte(i) as u16;
            let lo = byte(i) as u16;
            units.push((hi << 8) | lo);
        }
        *i += 1;
        String::from_utf16_lossy(&units)
    }

    while i < data.len() && ws(data[i]) {
        i += 1;
    }
    let mut len = data.len();
    while len > 0 && data[len - 1] == 0 {
        len -= 1;
    }
    while i < len {
        let c = data[i];
        let at = |k: usize| data.get(i + k).copied().unwrap_or(0);
        if c == b'<' && at(1) == b'<' {
            i += 2;
            stack.push(Top::Val(Value::Object(Map::new())));
        } else if c == b'>' && at(1) == b'>' {
            i += 2;
            close(&mut stack, &mut root)?;
        } else if c == b'/' {
            i += 1;
            let s = i;
            while i < data.len() && !ws(data[i]) {
                i += 1;
            }
            let name: String = data[s..i].iter().map(|&b| b as char).collect();
            if stack.is_empty() {
                stack.push(Top::Val(Value::Object(Map::new())));
            }
            match stack.last() {
                Some(Top::Key(_)) | Some(Top::Val(Value::Array(_))) => {
                    let v = if name == "nil" { Value::Null } else { Value::String(format!("/{name}")) };
                    attach(&mut stack, &mut root, v)?;
                }
                Some(Top::Val(Value::Object(_))) => stack.push(Top::Key(name)),
                _ => return Err("Invalid data".into()),
            }
        } else if c == b'(' {
            i += 1;
            let t = get_text(data, &mut i);
            attach(&mut stack, &mut root, Value::String(t))?;
        } else if c == b'[' {
            i += 1;
            stack.push(Top::Val(Value::Array(Vec::new())));
        } else if c == b']' {
            i += 1;
            close(&mut stack, &mut root)?;
        } else if c == b'n' && at(1) == b'u' && at(2) == b'l' && at(3) == b'l' {
            i += 4;
            attach(&mut stack, &mut root, Value::Null)?;
        } else if c == b't' && at(1) == b'r' && at(2) == b'u' && at(3) == b'e' {
            i += 4;
            attach(&mut stack, &mut root, Value::Bool(true))?;
        } else if c == b'f' && at(1) == b'a' && at(2) == b'l' && at(3) == b's' && at(4) == b'e' {
            i += 5;
            attach(&mut stack, &mut root, Value::Bool(false))?;
        } else if numch(c) {
            let s = i;
            while i < data.len() && numch(data[i]) {
                i += 1;
            }
            let txt: String = data[s..i].iter().map(|&b| b as char).collect();
            let v = serde_json::Number::from_f64(parse_float(&txt)).map(Value::Number).unwrap_or(Value::Null);
            attach(&mut stack, &mut root, v)?;
        } else {
            i += 1;
        }
        while i < data.len() && ws(data[i]) {
            i += 1;
        }
    }
    // containers left open (a truncated file) still count
    while !stack.is_empty() {
        if matches!(stack.last(), Some(Top::Key(_))) {
            stack.pop();
            continue;
        }
        close(&mut stack, &mut root)?;
    }
    return root.ok_or_else(|| "empty engine data".to_string());

    fn close(stack: &mut Vec<Top>, root: &mut Option<Value>) -> Result<(), String> {
        match stack.pop() {
            Some(Top::Val(v)) => attach(stack, root, v),
            // a key without a value: dropped
            Some(Top::Key(_)) => Ok(()),
            None => Err("Invalid data".into()),
        }
    }
}

/// What the thumbnail model reads from a text layer's engine data.
#[derive(Debug, Default, Clone)]
pub struct TextInfo {
    pub text: String,
    pub font: Option<String>,
    pub font_size: Option<f64>,
    pub font_caps: Option<f64>,
    pub tracking: Option<f64>,
    pub fill_color: Option<[f64; 3]>,
    pub justification: Option<String>,
}

const JUSTIFICATION: [&str; 7] = ["left", "right", "center", "justify-left", "justify-right", "justify-center", "justify-all"];

fn num(v: Option<&Value>) -> Option<f64> {
    v.and_then(|v| v.as_f64())
}
/// JS `x | 0` of a JSON value (numbers truncated, anything else 0).
fn int(v: Option<&Value>) -> i64 {
    num(v).map(|f| if f.is_finite() { f.trunc() as i64 } else { 0 }).unwrap_or(0)
}

#[derive(Clone, PartialEq, Debug)]
struct Font {
    name: Value,
    script: Value,
    ty: Value,
    synthetic: Value,
}

fn decode_color(v: &Value) -> Result<Value, String> {
    let c = v.get("Values").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let f = |i: usize| c.get(i).and_then(|x| x.as_f64()).unwrap_or(f64::NAN) * 255.0;
    match int(v.get("Type")) {
        0 => Ok(serde_json::json!({ "k": f(1) })),
        1 => {
            if c.first().and_then(|x| x.as_f64()) == Some(1.0) {
                Ok(serde_json::json!({ "r": f(1), "g": f(2), "b": f(3) }))
            } else {
                Ok(serde_json::json!({ "r": f(1), "g": f(2), "b": f(3), "a": f(0) }))
            }
        }
        2 => Ok(serde_json::json!({ "c": f(1), "m": f(2), "y": f(3), "k": f(4) })),
        _ => Err("Unknown color type in text layer".into()),
    }
}

/// text.js decodeEngineData, reduced to the kept keys (values kept only when every run agrees, as
/// deduplicateValues puts them into `style` / `paragraphStyle`).
pub fn decode(engine: &Value) -> Result<TextInfo, String> {
    let ed = engine.get("EngineDict").ok_or("no EngineDict")?;
    let rd = engine.get("ResourceDict").ok_or("no ResourceDict")?;
    let fonts: Vec<Font> = rd
        .get("FontSet")
        .and_then(|f| f.as_array())
        .map(|a| {
            a.iter()
                .map(|f| Font {
                    name: f.get("Name").cloned().unwrap_or(Value::Null),
                    script: f.get("Script").cloned().unwrap_or(Value::Null),
                    ty: f.get("FontType").cloned().unwrap_or(Value::Null),
                    synthetic: f.get("Synthetic").cloned().unwrap_or(Value::Null),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut text = ed.get("Editor").and_then(|e| e.get("Text")).and_then(|t| t.as_str()).unwrap_or("").replace('\r', "\n");
    let mut removed = 0;
    if text.ends_with('\n') {
        text.pop();
        removed = 1;
    }
    let mut info = TextInfo { text, ..Default::default() };

    // paragraphs
    let pr = ed.get("ParagraphRun");
    let runs = pr.and_then(|p| p.get("RunArray")).and_then(|r| r.as_array()).cloned().unwrap_or_default();
    let lens = pr.and_then(|p| p.get("RunLengthArray")).and_then(|r| r.as_array()).cloned().unwrap_or_default();
    let mut pruns: Vec<(f64, Option<String>)> = runs
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let props = r.get("ParagraphSheet").and_then(|p| p.get("Properties"));
            let j = props.and_then(|p| p.get("Justification")).map(|v| JUSTIFICATION.get(int(Some(v)) as usize).copied().unwrap_or("left").to_string());
            (num(lens.get(i)).unwrap_or(f64::NAN), j)
        })
        .collect();
    let mut counter = removed;
    while !pruns.is_empty() && counter > 0 {
        let last = pruns.len() - 1;
        pruns[last].0 -= 1.0;
        if pruns[last].0 == 0.0 && pruns.len() == 1 {
            pruns.pop();
        }
        counter -= 1;
    }
    if let Some(first) = pruns.first().and_then(|r| r.1.clone()) {
        if pruns.iter().all(|r| r.1.as_deref() == Some(first.as_str())) {
            info.justification = Some(first);
        }
    }

    // styles
    let sheets = rd.get("StyleSheetSet").and_then(|s| s.as_array()).cloned().unwrap_or_default();
    let normal_idx = num(rd.get("TheNormalStyleSheet")).unwrap_or(0.0);
    let normal_sheet = if normal_idx >= 0.0 && normal_idx.fract() == 0.0 { sheets.get(normal_idx as usize).and_then(|s| s.get("StyleSheetData")) } else { None };
    let font_at = |v: Option<&Value>| -> Option<Font> {
        let f = num(v)?;
        if f >= 0.0 && f.fract() == 0.0 { fonts.get(f as usize).cloned() } else { None }
    };
    let normal_font = font_at(normal_sheet.and_then(|s| s.get("Font"))).or_else(|| fonts.first().cloned());
    let sr = ed.get("StyleRun");
    let runs = sr.and_then(|p| p.get("RunArray")).and_then(|r| r.as_array()).cloned().unwrap_or_default();
    let lens = sr.and_then(|p| p.get("RunLengthArray")).and_then(|r| r.as_array()).cloned().unwrap_or_default();
    struct S {
        len: f64,
        font: Option<Font>,
        size: Option<Value>,
        caps: Option<Value>,
        tracking: Option<Value>,
        fill: Option<Value>,
    }
    let mut sruns = Vec::new();
    for (i, r) in runs.iter().enumerate() {
        let d = r.get("StyleSheet").and_then(|s| s.get("StyleSheetData"));
        let g = |k: &str| d.and_then(|d| d.get(k)).filter(|v| !v.is_null()).cloned();
        let mut font = d.and_then(|d| d.get("Font")).and_then(|f| {
            let i = int(Some(f));
            if i >= 0 { fonts.get(i as usize).cloned() } else { None }
        });
        if font.is_none() {
            font = normal_font.clone();
        }
        let fill = match d.and_then(|d| d.get("FillColor")) {
            Some(c) if !c.is_null() => Some(decode_color(c)?),
            _ => None,
        };
        sruns.push(S { len: num(lens.get(i)).unwrap_or(f64::NAN), font, size: g("FontSize"), caps: g("FontCaps"), tracking: g("Tracking"), fill });
    }
    let mut counter = removed;
    while !sruns.is_empty() && counter > 0 {
        let last = sruns.len() - 1;
        sruns[last].len -= 1.0;
        if sruns[last].len == 0.0 {
            sruns.pop();
        }
        counter -= 1;
    }
    fn same<T: PartialEq + Clone>(runs: &[S], f: impl Fn(&S) -> &Option<T>) -> Option<T> {
        let first = f(runs.first()?).clone()?;
        runs.iter().all(|r| f(r).as_ref() == Some(&first)).then_some(first)
    }
    info.font = same(&sruns, |s| &s.font).and_then(|f| f.name.as_str().map(|s| s.to_string()));
    info.font_size = same(&sruns, |s| &s.size).and_then(|v| v.as_f64());
    info.font_caps = same(&sruns, |s| &s.caps).and_then(|v| v.as_f64());
    info.tracking = same(&sruns, |s| &s.tracking).and_then(|v| v.as_f64());
    info.fill_color = same(&sruns, |s| &s.fill).and_then(|v| {
        Some([v.get("r")?.as_f64()?, v.get("g")?.as_f64()?, v.get("b")?.as_f64()?])
    });
    Ok(info)
}
