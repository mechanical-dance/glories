//! What went wrong, one JSON line each in `errors.jsonl` next to the database. Not in the database, because
//! the database may be what's in trouble. Only errors: glories saying no to something isn't one.

use std::cell::RefCell;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const KINDS: [&str; 8] = ["database", "files", "mission", "backup", "calendar", "words", "metrics", "crash"];
/// The file starts over at this size, and the one before it is kept.
const FULL: u64 = 1 << 20;

thread_local! {
    static PLACE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static LAST: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
}

pub fn keep_in(dir: &Path) { PLACE.set(Some(dir.into())) }

/// Put an error on record. The same one again within a minute counts once: glories looks every second.
pub fn note(kind: &str, what: &str) {
    let Some(dir) = PLACE.with_borrow(Clone::clone) else { return };
    let this = format!("{kind} {what}");
    let again = LAST.with_borrow_mut(|last| {
        if last.as_ref().is_some_and(|l| l.0 == this && l.1.elapsed() < Duration::from_secs(60)) { return true }
        *last = Some((this, Instant::now()));
        false
    });
    if again { return }
    let file = dir.join("errors.jsonl");
    if fs::metadata(&file).is_ok_and(|m| m.len() > FULL) { let _ = fs::rename(&file, dir.join("errors.old.jsonl")); }
    let line = serde_json::json!({ "time": chrono::Local::now().to_rfc3339(), "kind": kind, "message": what });
    // One write per line, so two programs can't mix theirs. There's nowhere left to complain if this fails.
    let _ = fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()));
}

/// How many of each kind are on record. Lines from before 0.3.0 call a mission a card.
pub fn count(dir: &Path) -> Vec<(&'static str, usize)> {
    let text = ["errors.old.jsonl", "errors.jsonl"].map(|f| fs::read(dir.join(f)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default()).concat();
    let kinds: Vec<String> = text.lines().filter_map(|l| Some(serde_json::from_str::<serde_json::Value>(l).ok()?["kind"].as_str()?.to_string())).collect();
    KINDS.iter().map(|k| (*k, kinds.iter().filter(|o| o == k || (*k == "mission" && *o == "card")).count())).collect()
}
