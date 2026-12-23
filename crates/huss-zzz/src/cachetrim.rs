//! Keeps Huss's ZZZ cache (`library::cache_dir`) to a size: archives unpacked (`unpacked`), the asset repo's agent
//! files (`agents`, fetched again when needed), the game rigs read from the install (`rigs`, read again when
//! needed) and the replay's captures (`replay`, see `replay::trim_cache`). Each holds a budget; over it, its least
//! recently used entries go first. An entry's last use is the date of its `.used` stamp (`touch`) or unpack marker, else of
//! the entry itself. Entries used in the last few minutes always stay. `trim_all` runs once when Huss starts, off the window's
//! thread, and `trim_soon` after an unpack or an agent fetch, so a long session stays inside the budgets too. `HUSS_ZZZ_CACHE_MB` scales every budget (the default is the sum below, about 12 GB).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// (folder, budget in MB).
const BUDGETS: &[(&str, u64)] = &[("unpacked", 4096), ("agents", 4096), ("rigs", 3072)];

/// Marks an entry of the cache as used now.
pub(crate) fn touch(entry: &Path) {
    let _ = std::fs::write(entry.join(".used"), b"");
}

pub(crate) fn dir_size(d: &Path) -> u64 {
    std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

fn last_used(p: &Path) -> SystemTime {
    let at = |q: PathBuf| std::fs::metadata(q).and_then(|m| m.modified()).ok();
    // a stamp when there is one: the folder's own date moves whenever a file inside is added or removed
    let stamps = [at(p.join(".used")), at(p.join(crate::source::UNPACKED_MARK))].into_iter().flatten().max();
    stamps.or_else(|| at(p.to_path_buf())).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Removes the least recently used entries (folders or files) of each of `dirs` until their total is at most
/// `budget` bytes. Returns the bytes freed.
pub(crate) fn trim(dirs: &[PathBuf], budget: u64) -> u64 {
    let mut units: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for d in dirs {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            let size = if p.is_dir() { dir_size(&p) } else { e.metadata().map_or(0, |m| m.len()) };
            units.push((last_used(&p), size, p));
        }
    }
    let mut total: u64 = units.iter().map(|u| u.1).sum();
    if total <= budget {
        return 0;
    }
    units.sort_by_key(|u| u.0);
    let mut freed = 0;
    for (_, size, p) in units {
        if total <= budget {
            break;
        }
        // in use now (opened since the list was made, or in the last few minutes)
        if last_used(&p).elapsed().is_ok_and(|age| age < Duration::from_secs(300)) {
            continue;
        }
        let gone = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        if gone.is_ok() {
            total -= size;
            freed += size;
        }
    }
    freed
}

fn scale() -> f64 {
    let full: u64 = BUDGETS.iter().map(|b| b.1).sum::<u64>() + crate::replay::BUDGET_MB;
    std::env::var("HUSS_ZZZ_CACHE_MB").ok().and_then(|v| v.parse::<f64>().ok()).map_or(1.0, |mb| (mb / full as f64).max(0.0))
}

/// Trims one part of the cache (`unpacked`, `agents` or `rigs`) to its budget on its own thread, at most once a minute:
/// called after the part grows, so a long session stays inside it and not only from the next start.
pub(crate) fn trim_soon(part: &'static str) {
    use std::sync::Mutex;
    use std::time::Instant;
    // when each part was last trimmed
    static LAST: Mutex<Vec<(&str, Instant)>> = Mutex::new(Vec::new());
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        match last.iter_mut().find(|l| l.0 == part) {
            Some(l) if l.1.elapsed() < Duration::from_secs(60) => return,
            Some(l) => l.1 = Instant::now(),
            None => last.push((part, Instant::now())),
        }
    }
    let Some(&(_, mb)) = BUDGETS.iter().find(|b| b.0 == part) else { return };
    let budget = (mb as f64 * scale()) as u64 * (1 << 20);
    std::thread::spawn(move || {
        let freed = trim(&[crate::library::cache_dir().join(part)], budget);
        if freed > 0 {
            eprintln!("[zzz cache] {part}: {} MB removed (least recently used)", freed >> 20);
        }
    });
}

/// Trims every part of the cache to its budget.
pub fn trim_all() {
    let k = scale();
    let root = crate::library::cache_dir();
    for (dir, mb) in BUDGETS {
        let freed = trim(&[root.join(dir)], (*mb as f64 * k) as u64 * (1 << 20));
        if freed > 0 {
            eprintln!("[zzz cache] {dir}: {} MB removed (least recently used)", freed >> 20);
        }
    }
    crate::replay::trim_cache((crate::replay::BUDGET_MB as f64 * k) as u64 * (1 << 20));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_the_least_recently_used_first() {
        let d = std::env::temp_dir().join(format!("huss-trim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for (n, age) in [("old", 3000u64), ("mid", 2000), ("new", 1000)] {
            let e = d.join(n);
            std::fs::create_dir_all(&e).unwrap();
            std::fs::write(e.join("data"), vec![0u8; 1000]).unwrap();
            let f = std::fs::File::create(e.join(".used")).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        }
        let freed = trim(&[d.clone()], 2100);
        assert_eq!(freed, 1000);
        assert!(!d.join("old").exists() && d.join("mid").exists() && d.join("new").exists());
        std::fs::remove_dir_all(&d).ok();
    }
}
