//! Finding and reading a game's thumbnail template (thumbtemplate.js load): the PSD's cache under
//! `%LOCALAPPDATA%\SkinShot Studio\thumb\<game>\<key>\` (key = sha1(`psd|size|mtimeMs|2`)[0:12], the same folder
//! 1.2.7 uses, so its caches are read as they are), read from the PSD when there is no cache, else the template
//! bundled with the app (`templates/thumbnail[-deadlock]`).

use crate::image::{read_png, Rgba};
use crate::model::Model;
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where things are.
#[derive(Debug, Clone)]
pub struct Paths {
    /// The After Effects templates folder (TEMPLATES).
    pub templates: PathBuf,
    /// The app's own `templates` folder (bundled thumbnail templates and `fonts`).
    pub app_templates: PathBuf,
    /// `%LOCALAPPDATA%\SkinShot Studio\thumb`.
    pub cache_root: PathBuf,
    /// Copy a newly read template into the app's folder (as 1.2.7 does; failures are ignored).
    pub bundle: bool,
}

impl Paths {
    /// The paths as 1.2.7 finds them (localpaths.js): SKINSHOT_TEMPLATES, else paths.json's `templates`, else
    /// `%APPDATA%\SkinShot Studio\Templates`.
    pub fn from_env(app_templates: PathBuf) -> Paths {
        let appdata = std::env::var("APPDATA").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(".")).join("SkinShot Studio");
        let saved = std::fs::read_to_string(appdata.join("paths.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.get("templates").and_then(|t| t.as_str()).map(String::from))
            .filter(|s| !s.is_empty());
        let templates = std::env::var("SKINSHOT_TEMPLATES").ok().filter(|s| !s.is_empty()).or(saved).map(PathBuf::from).unwrap_or_else(|| appdata.join("Templates"));
        let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        Paths { templates, app_templates, cache_root: local.join("SkinShot Studio").join("thumb"), bundle: true }
    }
    pub fn game(g: &str) -> &'static str {
        if g == "deadlock" { "deadlock" } else { "league" }
    }
    /// The game's PSD (SKINSHOT_THUMB_PSD / SKINSHOT_THUMB_PSD_DEADLOCK override).
    pub fn psd(&self, game: &str) -> PathBuf {
        if Self::game(game) == "deadlock" {
            std::env::var("SKINSHOT_THUMB_PSD_DEADLOCK").map(PathBuf::from).unwrap_or_else(|_| self.templates.join("Deadlock Template").join("Deadlock Thumbnail Template.psd"))
        } else {
            std::env::var("SKINSHOT_THUMB_PSD").map(PathBuf::from).unwrap_or_else(|_| self.templates.join("Spotlight Template").join("Spotlight Template.psd"))
        }
    }
    pub fn bundled(&self, game: &str) -> PathBuf {
        self.app_templates.join(if Self::game(game) == "deadlock" { "thumbnail-deadlock" } else { "thumbnail" })
    }
    pub fn fonts(&self) -> PathBuf {
        self.app_templates.join("fonts")
    }
}

/// A template, read.
pub struct Template {
    pub game: String,
    /// The cache key, or "bundled".
    pub key: String,
    /// The folder its pictures are in.
    pub dir: PathBuf,
    pub model: Model,
    /// Pictures by file name (images, masks, text refs).
    pub images: HashMap<String, Rgba>,
}

/// JS Number to string (shortest round trip; integers without a point), for the cache key.
fn js_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e21 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

/// Node's stat mtimeMs: seconds × 1000 + nanoseconds / 1e6.
pub fn mtime_ms(meta: &std::fs::Metadata) -> f64 {
    let t = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
    t.as_secs() as f64 * 1000.0 + t.subsec_nanos() as f64 / 1e6
}

/// The cache key of a PSD (sha1(`path|size|mtimeMs|2`)[0:12]).
pub fn cache_key(psd: &Path) -> std::io::Result<String> {
    let st = std::fs::metadata(psd)?;
    let s = format!("{}|{}|{}|2", psd.display(), st.len(), js_number(mtime_ms(&st)));
    let h = Sha1::digest(s.as_bytes());
    Ok(h.iter().map(|b| format!("{b:02x}")).collect::<String>()[..12].to_string())
}

fn read_model(dir: &Path) -> Result<Model, String> {
    let s = std::fs::read_to_string(dir.join("model.json")).map_err(|e| format!("{}: {e}", dir.display()))?;
    serde_json::from_str(&s).map_err(|e| format!("model.json: {e}"))
}

fn read_images(dir: &Path, model: &Model) -> HashMap<String, Rgba> {
    let mut out = HashMap::new();
    for f in model.files() {
        // a name is a plain file name in the folder (path.basename as the JS server serves it)
        let name = Path::new(&f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Ok(img) = read_png(&dir.join(&name)) {
            out.insert(f, img);
        }
    }
    out
}

/// Reads a game's template ("league" or "deadlock"; anything else is league).
pub fn load(game: &str, paths: &Paths) -> Result<Template, String> {
    let game = Paths::game(game).to_string();
    let psd = paths.psd(&game);
    let bundled = paths.bundled(&game);
    if !psd.exists() {
        if !bundled.join("model.json").exists() {
            return Err(format!("The {} thumbnail template is missing from the app folder.", if game == "deadlock" { "Deadlock" } else { "League" }));
        }
        let model = read_model(&bundled)?;
        let images = read_images(&bundled, &model);
        return Ok(Template { game, key: "bundled".into(), dir: bundled, model, images });
    }
    let key = cache_key(&psd).map_err(|e| e.to_string())?;
    let cache = paths.cache_root.join(&game);
    let dir = cache.join(&key);
    if dir.join("model.json").exists() {
        if let Ok(model) = read_model(&dir) {
            let images = read_images(&dir, &model);
            let t = Template { game, key, dir, model, images };
            if paths.bundle {
                bundle(&t, &bundled);
            }
            return Ok(t);
        }
    }
    let bytes = std::fs::read(&psd).map_err(|e| format!("{}: {e}", psd.display()))?;
    let name = psd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ex = crate::psd::extract(&bytes, &name)?;
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut images = HashMap::new();
    for (f, img) in ex.files {
        std::fs::write(dir.join(&f), img.to_png()).map_err(|e| e.to_string())?;
        if f != "composite.png" {
            images.insert(f, img);
        }
    }
    std::fs::write(dir.join("model.json"), serde_json::to_string(&ex.model).unwrap()).map_err(|e| e.to_string())?;
    // older caches go
    if let Ok(rd) = std::fs::read_dir(&cache) {
        for d in rd.flatten() {
            if d.file_name().to_string_lossy() != key.as_str() {
                let _ = std::fs::remove_dir_all(d.path());
            }
        }
    }
    let t = Template { game, key, dir, model: ex.model, images };
    if paths.bundle {
        bundle(&t, &bundled);
    }
    Ok(t)
}

/// Copies a newly read template into the app's folder (without composite.png), model.json carrying its key.
fn bundle(t: &Template, bundled: &Path) {
    let run = || -> std::io::Result<()> {
        if let Ok(m) = read_model(bundled) {
            if m.key.as_deref() == Some(t.key.as_str()) {
                return Ok(());
            }
        }
        let tmp = PathBuf::from(format!("{}.new", bundled.display()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp)?;
        for e in std::fs::read_dir(&t.dir)?.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n != "composite.png" && n != "model.json" {
                std::fs::copy(e.path(), tmp.join(&n))?;
            }
        }
        let mut m = t.model.clone();
        m.psd = Path::new(&m.psd).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        m.key = Some(t.key.clone());
        std::fs::write(tmp.join("model.json"), serde_json::to_string(&m).unwrap())?;
        let _ = std::fs::remove_dir_all(bundled);
        std::fs::rename(&tmp, bundled)
    };
    if let Err(e) = run() {
        eprintln!("thumbnail template not copied into the app: {e}");
    }
}
