//! Reading files out of VPK packages, and the search order Source 2 Viewer uses for a skin: the skin's own .vpk
//! first, then the game's packages in gameinfo.gi order (citadel/addons, citadel, core, each `pakNN_dir.vpk` by
//! number), then loose files in those folders. A port of the parts of ValvePak and VRF's GameFileLoader
//! (ValveResourceFormat, MIT) that the hero exporter needs.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

#[derive(Clone, Copy)]
struct Entry {
    archive: u16,
    offset: u32,
    length: u32,
    preload_at: u32,
    preload_len: u16,
}

/// One package: its directory (paths lower-cased) and where the data lives.
pub struct Package {
    path: PathBuf,
    /// The directory file's bytes from the end of the tree on (archive 0x7fff entries) start here.
    data_start: u64,
    tree: Vec<u8>,
    entries: HashMap<String, Entry>,
    handles: Mutex<HashMap<u16, File>>,
}

impl Package {
    pub fn open(path: &Path) -> io::Result<Package> {
        let mut f = File::open(path)?;
        let mut head = [0u8; 28];
        let got = f.read(&mut head)?;
        if got < 12 || u32::from_le_bytes(head[0..4].try_into().unwrap()) != 0x55aa_1234 {
            return Err(bad("not a VPK file"));
        }
        let version = u32::from_le_bytes(head[4..8].try_into().unwrap());
        let tree_size = u32::from_le_bytes(head[8..12].try_into().unwrap()) as usize;
        let header = if version == 2 { 28 } else { 12 };
        let mut tree = vec![0u8; tree_size];
        f.seek(SeekFrom::Start(header as u64))?;
        f.read_exact(&mut tree)?;
        let mut entries = HashMap::new();
        let mut o = 0usize;
        let str_at = |o: &mut usize| -> io::Result<String> {
            let e = tree[*o..].iter().position(|&b| b == 0).map(|p| p + *o).ok_or_else(|| bad("the VPK directory is cut short"))?;
            let s = String::from_utf8_lossy(&tree[*o..e]).into_owned();
            *o = e + 1;
            Ok(s)
        };
        loop {
            let ext = str_at(&mut o)?;
            if ext.is_empty() {
                break;
            }
            loop {
                let dir = str_at(&mut o)?;
                if dir.is_empty() {
                    break;
                }
                loop {
                    let name = str_at(&mut o)?;
                    if name.is_empty() {
                        break;
                    }
                    let e = tree.get(o..o + 18).ok_or_else(|| bad("the VPK directory is cut short"))?;
                    let preload_len = u16::from_le_bytes([e[4], e[5]]);
                    let entry = Entry {
                        archive: u16::from_le_bytes([e[6], e[7]]),
                        offset: u32::from_le_bytes(e[8..12].try_into().unwrap()),
                        length: u32::from_le_bytes(e[12..16].try_into().unwrap()),
                        preload_at: (o + 18) as u32,
                        preload_len,
                    };
                    o += 18 + preload_len as usize;
                    let full = if dir == " " { format!("{name}.{ext}") } else { format!("{dir}/{name}.{ext}") };
                    entries.insert(full.to_lowercase(), entry);
                }
            }
        }
        Ok(Package { path: path.to_path_buf(), data_start: (header + tree_size) as u64, tree, entries, handles: Mutex::new(HashMap::new()) })
    }

    pub fn contains(&self, file: &str) -> bool {
        self.entries.contains_key(&norm(file))
    }

    pub fn paths(&self) -> impl Iterator<Item = &String> {
        self.entries.keys()
    }

    /// A file's bytes, or None when the package does not hold it.
    pub fn read(&self, file: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(e) = self.entries.get(&norm(file)).copied() else { return Ok(None) };
        let mut out = Vec::with_capacity(e.preload_len as usize + e.length as usize);
        out.extend_from_slice(&self.tree[e.preload_at as usize..e.preload_at as usize + e.preload_len as usize]);
        if e.length > 0 {
            let mut handles = self.handles.lock().unwrap();
            let (f, at) = if e.archive == 0x7fff {
                if !handles.contains_key(&e.archive) {
                    handles.insert(e.archive, File::open(&self.path)?);
                }
                (handles.get_mut(&e.archive).unwrap(), self.data_start + e.offset as u64)
            } else {
                if !handles.contains_key(&e.archive) {
                    let name = self.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    let stem = name.strip_suffix("_dir.vpk").or_else(|| name.strip_suffix(".vpk")).unwrap_or(name);
                    let archive = self.path.with_file_name(format!("{stem}_{:03}.vpk", e.archive));
                    handles.insert(e.archive, File::open(&archive)?);
                }
                (handles.get_mut(&e.archive).unwrap(), e.offset as u64)
            };
            f.seek(SeekFrom::Start(at))?;
            let start = out.len();
            out.resize(start + e.length as usize, 0);
            f.read_exact(&mut out[start..])?;
        }
        Ok(Some(out))
    }
}

fn norm(file: &str) -> String {
    file.replace('\\', "/").trim_start_matches('/').to_lowercase()
}

/// The game's own packages and folders (shared by every skin: opened once).
pub struct Game {
    packages: Vec<Arc<Package>>,
    folders: Vec<PathBuf>,
}

/// `pakNN_dir.vpk` files in a folder, by number (VRF's PackageFileNames.EnumeratePakDirectoryFiles).
fn pak_dirs(folder: &Path) -> Vec<PathBuf> {
    let mut paks: Vec<(u32, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(folder) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_lowercase();
            if let Some(num) = n.strip_prefix("pak").and_then(|r| r.strip_suffix("_dir.vpk")).and_then(|d| d.parse::<u32>().ok()) {
                if num > 0 {
                    paks.push((num, e.path()));
                }
            }
        }
    }
    paks.sort_by_key(|p| p.0);
    paks.into_iter().map(|p| p.1).collect()
}

/// The `Game` search paths of a gameinfo.gi, in order, plus `core` (what VRF's HandleGameInfo mounts).
fn game_folders(citadel: &Path) -> Vec<PathBuf> {
    let root = citadel.parent().unwrap_or(citadel).to_path_buf();
    let mut out: Vec<PathBuf> = Vec::new();
    let add = |p: PathBuf, out: &mut Vec<PathBuf>| {
        let key = p.to_string_lossy().to_lowercase().replace('/', "\\");
        if !out.iter().any(|o| o.to_string_lossy().to_lowercase().replace('/', "\\") == key) {
            out.push(p);
        }
    };
    if let Ok(text) = std::fs::read_to_string(citadel.join("gameinfo.gi")) {
        if let Some(at) = text.find("SearchPaths") {
            let body = &text[at..];
            let body = &body[body.find('{').map(|i| i + 1).unwrap_or(0)..];
            let mut depth = 1;
            for line in body.lines() {
                let line = line.split("//").next().unwrap_or("").trim();
                if line.contains('{') {
                    depth += 1;
                }
                if line.contains('}') {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                let mut parts = line.split_whitespace();
                let (Some(key), Some(value)) = (parts.next(), parts.next()) else { continue };
                if key.eq_ignore_ascii_case("Game") {
                    add(root.join(value.trim_matches('"')), &mut out);
                }
            }
        }
    }
    if out.is_empty() {
        add(citadel.to_path_buf(), &mut out);
    }
    add(root.join("core"), &mut out);
    out
}

impl Game {
    /// The installed game's packages, opened once per process.
    /// Whether the game's own packages hold a file.
    pub fn contains(&self, file: &str) -> bool {
        self.packages.iter().any(|p| p.contains(file))
    }

    /// A file from the game's own packages (not a skin's), or None.
    pub fn read(&self, file: &str) -> Option<Vec<u8>> {
        self.packages.iter().find_map(|p| p.read(file).ok().flatten())
    }

    pub fn get(citadel: &Path) -> Result<Arc<Game>, String> {
        static GAMES: OnceLock<Mutex<HashMap<PathBuf, Arc<Game>>>> = OnceLock::new();
        let map = GAMES.get_or_init(|| Mutex::new(HashMap::new()));
        let mut m = map.lock().unwrap();
        if let Some(g) = m.get(citadel) {
            return Ok(g.clone());
        }
        let folders: Vec<PathBuf> = game_folders(citadel).into_iter().filter(|f| f.is_dir()).collect();
        let mut packages = Vec::new();
        for f in &folders {
            for vpk in pak_dirs(f) {
                packages.push(Arc::new(Package::open(&vpk).map_err(|e| format!("{}: {e}", vpk.display()))?));
            }
        }
        let g = Arc::new(Game { packages, folders });
        m.insert(citadel.to_path_buf(), g.clone());
        Ok(g)
    }
}

/// Files for one skin: its package first, then the game.
pub struct Loader {
    pub skin: Package,
    pub game: Arc<Game>,
}

impl Loader {
    pub fn new(skin_vpk: &Path, citadel: &Path) -> Result<Loader, String> {
        let skin = Package::open(skin_vpk).map_err(|e| format!("{}: {e}", skin_vpk.display()))?;
        Ok(Loader { skin, game: Game::get(citadel)? })
    }

    /// A file by its path inside the game (`models/x.vmdl_c`), or None when nothing holds it.
    pub fn read(&self, file: &str) -> Option<Vec<u8>> {
        if let Ok(Some(b)) = self.skin.read(file) {
            return Some(b);
        }
        for p in &self.game.packages {
            if let Ok(Some(b)) = p.read(file) {
                return Some(b);
            }
        }
        for f in &self.game.folders {
            let p = f.join(file.replace('/', std::path::MAIN_SEPARATOR_STR));
            if p.is_file() {
                if let Ok(b) = std::fs::read(&p) {
                    return Some(b);
                }
            }
        }
        None
    }

    /// A compiled resource (`path` + `_c`).
    pub fn read_compiled(&self, file: &str) -> Option<Vec<u8>> {
        self.read(&format!("{file}_c"))
    }
}
