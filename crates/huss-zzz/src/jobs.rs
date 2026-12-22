//! Slow one-time work on its own thread, so it overlaps the rest of a load: pulling an agent's rig out of the game
//! starts as soon as a mod's character is known, while the mod's textures are read and the original's files come
//! in. The load that needs the result waits for it then, showing its progress lines. One job per key at a time: a
//! second load of the same agent waits on the first's job instead of starting its own.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

pub(crate) struct Job {
    /// The last progress line.
    text: Mutex<String>,
    result: Mutex<Option<Result<PathBuf, String>>>,
}

fn jobs() -> &'static Mutex<HashMap<String, Arc<Job>>> {
    static J: OnceLock<Mutex<HashMap<String, Arc<Job>>>> = OnceLock::new();
    J.get_or_init(Default::default)
}

/// The job running under `key`, else `work` started under it on a new thread (it gets a progress callback).
pub(crate) fn start(key: &str, work: impl FnOnce(&dyn Fn(&str)) -> Result<PathBuf, String> + Send + 'static) -> Arc<Job> {
    let mut map = jobs().lock().unwrap();
    if let Some(j) = map.get(key) {
        return j.clone();
    }
    let job = Arc::new(Job { text: Mutex::new(String::new()), result: Mutex::new(None) });
    map.insert(key.to_string(), job.clone());
    let (j, k) = (job.clone(), key.to_string());
    std::thread::spawn(move || {
        let say = |s: &str| *j.text.lock().unwrap() = s.to_string();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&say))).unwrap_or_else(|_| Err("Reading the game files stopped unexpectedly.".into()));
        // off the list first: a later start runs afresh (after a failure, it tries again)
        jobs().lock().unwrap().remove(&k);
        *j.result.lock().unwrap() = Some(r);
    });
    job
}

/// Waits for `job`, passing its progress lines to `step`.
pub(crate) fn join(job: &Job, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    let mut shown = String::new();
    loop {
        if let Some(r) = job.result.lock().unwrap().clone() {
            return r;
        }
        let t = job.text.lock().unwrap().clone();
        if !t.is_empty() && t != shown {
            step(&t);
            shown = t;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn rig_job(agent: &str) -> Arc<Job> {
    let a = agent.to_string();
    start(&format!("rig:{agent}"), move |say| crate::extract::extract(&a, say))
}

/// Starts pulling `agent`'s rig out of the game in the background when it will be needed (not extracted yet and
/// the game is here), as `mesh::Builder::finish` would.
pub(crate) fn warm_rig(agent: &str) {
    if crate::gamerig::find(agent).is_none() && std::env::var_os("HUSS_NO_GAME_RIG").is_none() && crate::extract::can_extract(agent) {
        rig_job(agent);
    }
}

/// `agent`'s rig pulled out of the game: joins the background job when one runs, else runs it now.
pub(crate) fn rig(agent: &str, step: &dyn Fn(&str)) -> Result<PathBuf, String> {
    join(&rig_job(agent), step)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_per_key_and_its_lines() {
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let g = gate.clone();
        let a = start("test:a", move |say| {
            say("half way");
            let _w = g.lock().unwrap();
            Ok(PathBuf::from("done"))
        });
        // the same key while it runs: the same job
        let b = start("test:a", |_| Ok(PathBuf::from("other")));
        assert!(Arc::ptr_eq(&a, &b));
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(held);
        let lines = Mutex::new(Vec::new());
        assert_eq!(join(&b, &|s| lines.lock().unwrap().push(s.to_string())).unwrap(), PathBuf::from("done"));
        // finished: a new start runs again
        let c = start("test:a", |_| Err("again".into()));
        assert_eq!(join(&c, &|_| {}), Err("again".into()));
    }
}
