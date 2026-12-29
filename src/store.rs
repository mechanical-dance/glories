//! The database, and keeping it and the missions in step.
//!
//! Every change is one SQLite transaction that looks at what's there now before it writes, so two programs
//! can't act on something that has just changed under them. A mission is merged from three versions: the one both
//! sides last agreed on (`base`), the file, and the database.

use crate::jump::Known;
use crate::mission::{merge, one_line, pick, Mission, MissionHead, Lost, Part, Glory};
use crate::data::{self, Day};
use crate::source::{Change, Source};
use crate::{trouble, words};
use chrono::{DateTime, Local, NaiveDate, TimeDelta, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type Res<T> = Result<T, String>;
/// Something the database wouldn't do. That's never your doing, so it goes on record.
fn say(e: rusqlite::Error) -> String { let e = e.to_string(); trouble::note("database", &e); e }
/// The same for files.
fn disk(e: std::io::Error) -> String { let e = e.to_string(); trouble::note("files", &e); e }

/// How long finished glories stay on a mission.
const KEEP_DAYS: i64 = 14;
/// A file younger than this may still be half written.
const SETTLE: Duration = Duration::from_millis(300);

const SCHEMA: &str = "
CREATE TABLE missions (
  id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, name TEXT NOT NULL, types TEXT NOT NULL, status TEXT NOT NULL,
  now TEXT NOT NULL, about TEXT NOT NULL, worked TEXT, last_glory INTEGER NOT NULL DEFAULT 0, closed_at INTEGER,
  held REAL NOT NULL DEFAULT 0, held_day TEXT, changed_at INTEGER NOT NULL DEFAULT 0,
  file TEXT NOT NULL, base TEXT, stamp TEXT, dirty INTEGER NOT NULL DEFAULT 0, missing INTEGER NOT NULL DEFAULT 0,
  created TEXT, repo TEXT);
CREATE TABLE glories (
  id INTEGER PRIMARY KEY, mission INTEGER NOT NULL REFERENCES missions, n INTEGER NOT NULL, text TEXT NOT NULL,
  detail TEXT NOT NULL DEFAULT '', mins INTEGER, agent INTEGER NOT NULL DEFAULT 0, due TEXT, done_at INTEGER,
  rank INTEGER NOT NULL DEFAULT 0, gone TEXT, changed_at INTEGER NOT NULL DEFAULT 0, UNIQUE (mission, n));
CREATE TABLE steps (
  id INTEGER PRIMARY KEY, glory INTEGER NOT NULL REFERENCES glories, text TEXT NOT NULL, done_at INTEGER, rank INTEGER NOT NULL);
CREATE TABLE history (
  id INTEGER PRIMARY KEY, at INTEGER NOT NULL, who TEXT NOT NULL, mission INTEGER, n INTEGER, what TEXT NOT NULL,
  before TEXT, after TEXT);
CREATE INDEX history_mission ON history (mission, n);
CREATE TABLE hidden (mission INTEGER NOT NULL, day TEXT NOT NULL, PRIMARY KEY (mission, day));
CREATE TABLE outline (id INTEGER PRIMARY KEY CHECK (id = 1), text TEXT NOT NULL);
INSERT INTO outline VALUES (1, '');
PRAGMA user_version = 2;";

/// A session's name: the glory it's on, short enough for a tab or a list.
pub fn name(key: &str, n: u32, text: &str) -> String {
    let all = format!("{key}-{n} {}", text.replace('`', ""));
    if all.chars().count() <= 60 { all } else { format!("{}…", all.chars().take(59).collect::<String>().trim_end()) }
}

pub struct Store {
    db: Connection,
    missions: PathBuf,
    /// Who the changes are by, for the history.
    who: String,
    /// What the database and the day looked like at the last look.
    seen: Cell<(i64, NaiveDate)>,
    /// Our own change turned up someone else's on the mission.
    more: Cell<bool>,
    /// Trouble with missions, by file; and what still has to be said about it.
    trouble: RefCell<Vec<(String, String)>>,
    unsaid: RefCell<Vec<String>>,
    /// The notes as last loaded, to notice lines added elsewhere.
    notes: RefCell<Vec<String>>,
}

struct MissionRow { id: i64, key: String, name: String, status: String, now: String, about: String, types: String, worked: Option<String>, last_glory: u32, changed: i64, file: String, base: Option<String> }
struct KeptGlory { id: i64, glory: Glory, at: Option<i64>, declined_at: Option<i64>, gone: bool, changed: i64 }

/// The planner's day starts at 4:30, unless the settings file says otherwise.
static DAY_START: AtomicI64 = AtomicI64::new(270);
pub fn day_start() -> i64 { DAY_START.load(Ordering::Relaxed) }
pub fn set_day_start(min: i64) { DAY_START.store(min, Ordering::Relaxed) }
/// `H:MM` or `HH:MM` on a 24-hour clock, 0:00 to 23:59.
pub fn parse_day_start(s: &str) -> Option<i64> {
    let (h, m) = s.trim().split_once(':')?;
    if h.is_empty() || h.len() > 2 || !h.chars().all(|c| c.is_ascii_digit()) || m.len() != 2 || !m.chars().all(|c| c.is_ascii_digit()) { return None }
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    (h < 24 && m < 60).then(|| h * 60 + m)
}
/// The `day starts:` line of the profile's settings, or 4:30.
pub fn day_start_from(dir: &Path) -> i64 {
    std::fs::read_to_string(dir.join("settings")).ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("day starts:")).map(|l| l.trim().to_string()))
        .and_then(|l| parse_day_start(&l))
        .unwrap_or(270)
}
pub fn day_of_at(t: DateTime<Local>, start: i64) -> NaiveDate { (t - TimeDelta::minutes(start)).date_naive() }
pub fn day_of(t: DateTime<Local>) -> NaiveDate { day_of_at(t, day_start()) }
fn ms(t: SystemTime) -> i64 { t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }
fn date(at: i64) -> NaiveDate { Local.timestamp_opt(at, 0).single().map_or(NaiveDate::MIN, |t| t.date_naive()) }
fn stamp(path: &Path) -> Option<(String, SystemTime)> {
    let m = fs::metadata(path).ok()?;
    let at = m.modified().ok()?;
    Some((format!("{}:{}", at.duration_since(UNIX_EPOCH).ok()?.as_nanos(), m.len()), at))
}
/// `radio-1` or `#radio-1`.
fn reference(r: &str) -> Res<(String, u32)> {
    let bad = || format!("“{r}” isn't a glory. They look like radio-1.");
    let (k, n) = r.trim_start_matches('#').rsplit_once('-').ok_or_else(bad)?;
    Ok((k.into(), n.parse().map_err(|_| bad())?))
}
/// A key from a mission's name: lowercase, words joined with `-`, accents folded. `Radio 2` gives `radio2`, which
/// can't be read as glory 2 of `radio`. A name with nothing usable (only Japanese, say) needs a key of its own.
pub fn key_for(name: &str) -> Res<String> {
    let mut key = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() { key.push(c) }
        else if c.is_ascii_whitespace() || c.is_ascii_punctuation() { if !key.is_empty() && !key.ends_with('-') { key.push('-') } }
        else if let Some(plain) = plain(c) { key.push_str(plain) }
    }
    while key.ends_with('-') { key.pop(); }
    while let Some((head, tail)) = key.rsplit_once('-') && tail.bytes().all(|b| b.is_ascii_digit()) { key = format!("{head}{tail}") }
    if key.is_empty() { return Err(format!("“{name}” has no letters or numbers to make a key from. Give one with --key.")) }
    Ok(key)
}
/// The plain letter for an accented one, so `Café` is `cafe`. Other characters give nothing.
fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' => "a", 'ç' | 'ć' | 'č' => "c", 'ď' => "d", 'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ě' => "e",
        'ğ' => "g", 'ì' | 'í' | 'î' | 'ï' | 'ı' => "i", 'ł' => "l", 'ñ' | 'ń' | 'ň' => "n", 'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő' => "o",
        'ř' => "r", 'ś' | 'š' | 'ş' => "s", 'ß' => "ss", 'ť' => "t", 'ù' | 'ú' | 'û' | 'ü' | 'ů' | 'ű' => "u", 'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z", 'æ' => "ae", 'œ' => "oe", _ => return None,
    })
}
/// Keys are lowercase letters, digits and single hyphens. One that ends in `-<number>` is refused, because
/// `radio-2` would be read as glory 2 of `radio`.
pub fn check_key(key: &str) -> Res<()> {
    let plain = !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !key.starts_with('-') && !key.ends_with('-') && !key.contains("--");
    if !plain { return Err(format!("“{key}” isn't a key. Keys are lowercase letters, digits and hyphens, like radio or hi-fi.")) }
    if let Some((head, tail)) = key.rsplit_once('-') && tail.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("“{key}” looks like glory {tail} of {head}. Try {head}{tail}, or another key."))
    }
    Ok(())
}
/// A new mission: the frontmatter and a Glory section, and only what was given. No tagline is made up.
fn mission_text(name: &str, key: &str, types: &[String], status: &str, repo: Option<&str>, about: Option<&str>) -> String {
    let mut s = format!("---\nname: {}\nkey: {key}\nstatus: {status}\n", one_line(name));
    if !types.is_empty() { s += &format!("types: [{}]\n", types.join(", ")) }
    if let Some(r) = repo { s += &format!("repo: {}\n", one_line(r)) }
    s += "---\n";
    if let Some(a) = about { s += &format!("## What\n{}\n\n", one_line(a)) }
    s + "## Work\n"
}
fn share(glories: &[&Glory]) -> f64 {
    // Declined work doesn't count either way: it's neither progress nor something still owed.
    let glories: Vec<&&Glory> = glories.iter().filter(|w| w.declined.is_none()).collect();
    let done: f64 = glories.iter().map(|w| if w.done.is_some() { 1.0 } else {
        0.9 * w.steps.iter().filter(|s| s.1).count() as f64 / w.steps.len().max(1) as f64
    }).sum();
    done / glories.len().max(1) as f64
}
/// The word a mission uses for a status on screen. Missions tell `parked` from `stalled`; the screen doesn't.
fn word(status: &str) -> &str {
    match status { "waiting" => "blocked", "resting" => "parked", "someday" => "idea", other => other }
}
fn status(word: &str) -> usize {
    match word { "blocked" => 1, "parked" | "stalled" => 2, "idea" => 3, "done" => 4, _ => 0 }
}

/// Swap in a new version of a file, but only if it still says `old`. Whatever was there at the very moment of
/// the swap is checked too, so a write that slips in between isn't lost.
fn replace(path: &Path, old: &str, new: &str) -> std::io::Result<bool> {
    let path = &fs::canonicalize(path)?;
    let temp = path.with_file_name(format!(".{}.{}.glories", path.file_name().unwrap().to_string_lossy(), std::process::id()));
    let mut f = fs::File::create(&temp)?;
    f.write_all(new.as_bytes())?;
    f.set_permissions(fs::metadata(path)?.permissions())?;
    f.sync_all()?;
    drop(f);
    let same = |p: &Path, s: &str| fs::read(p).is_ok_and(|b| b == s.as_bytes());
    let ok = same(path, old) && {
        swap(&temp, path)?;
        // `temp` now holds what the swap took out.
        let ok = same(&temp, old) || !temp.exists();
        if !ok { swap(&temp, path)? }
        ok
    };
    let _ = fs::remove_file(&temp);
    Ok(ok)
}
#[cfg(target_os = "macos")]
fn swap(a: &Path, b: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(std::io::Error::other);
    let (a, b) = (c(a)?, c(b)?);
    // SAFETY: both are valid, NUL-terminated paths that live past the call.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}
#[cfg(not(target_os = "macos"))]
fn swap(a: &Path, b: &Path) -> std::io::Result<()> { fs::rename(a, b) }

/// Before 0.3.0 missions were projects or cards, and glories were items. Give what's stored the new names, all of it
/// or nothing, after a copy of the database and the files to `backups/before-0.3.0`.
fn rename(dir: &Path, missions: &Path) -> Res<()> {
    let (old, file) = (dir.join("cards"), dir.join("glories.db"));
    let version = |db: &Connection| db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    let moved = || -> Res<bool> {
        if !old.is_dir() { return Ok(false) }
        // Only an empty folder may be in the way.
        if missions.exists() { fs::remove_dir(missions).map_err(|_| format!("there are files in both {} and {}; put them together in the second", old.display(), missions.display()))? }
        fs::rename(&old, missions).map(|_| true).map_err(disk)
    };
    if !file.exists() { return moved().map(|_| ()) }
    let db = Connection::open(&file).map_err(say)?;
    db.busy_timeout(Duration::from_secs(5)).map_err(say)?;
    if version(&db).map_err(say)? != 1 { return Ok(()) }
    // Nobody else can write from here on, so the copy and what gets renamed are the same.
    db.execute_batch("BEGIN IMMEDIATE").map_err(say)?;
    let work = || -> Res<bool> {
        // Another glories may have been first.
        if version(&db).map_err(say)? != 1 { return Ok(false) }
        copy(dir, &file, if old.is_dir() { &old } else { missions })?;
        let count = |tables: [&str; 6]| tables.iter().map(|t| db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0))).collect::<rusqlite::Result<Vec<_>>>().map_err(say);
        // The first versions had no sessions yet.
        db.execute_batch("CREATE TABLE IF NOT EXISTS sessions (project INTEGER NOT NULL, n INTEGER NOT NULL, agent TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL,
            PRIMARY KEY (project, n, agent, id))").map_err(say)?;
        let before = count(["projects", "items", "steps", "history", "hidden", "sessions"])?;
        db.execute_batch("
            ALTER TABLE projects RENAME TO missions;
            ALTER TABLE missions RENAME COLUMN last_item TO last_glory;
            ALTER TABLE items RENAME TO glories;
            ALTER TABLE glories RENAME COLUMN project TO mission;
            ALTER TABLE steps RENAME COLUMN item TO glory;
            ALTER TABLE history RENAME COLUMN project TO mission;
            ALTER TABLE hidden RENAME COLUMN project TO mission;
            ALTER TABLE sessions RENAME COLUMN project TO mission;
            DROP INDEX IF EXISTS history_project;
            CREATE INDEX history_mission ON history (mission, n);
            UPDATE history SET who = 'file' WHERE who = 'card';
            UPDATE missions SET dirty = 1;
            PRAGMA user_version = 2;").map_err(say)?;
        let sound: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0)).map_err(say)?;
        let loose: i64 = db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| r.get(0)).map_err(say)?;
        if before != count(["missions", "glories", "steps", "history", "hidden", "sessions"])? || sound != "ok" || loose > 0 { return Err("the new names didn't fit the database".into()) }
        moved()
    };
    let done = work().and_then(|m| db.execute_batch("COMMIT").map(|_| ()).map_err(|e| { if m { let _ = fs::rename(missions, &old); } say(e) }));
    if done.is_err() { let _ = db.execute_batch("ROLLBACK"); }
    done.map_err(|e| format!("couldn't move to the new names, so nothing was changed: {e}"))
}
/// The database and the mission files as they are now, in `backups/before-0.3.0`.
fn copy(dir: &Path, file: &Path, files: &Path) -> Res<()> {
    let to = dir.join("backups/before-0.3.0");
    let half = dir.join("backups/.before-0.3.0");
    for d in [&to, &half] { if d.exists() { fs::remove_dir_all(d).map_err(disk)? } }
    fs::create_dir_all(half.join("cards")).map_err(disk)?;
    // A second connection: copying isn't possible inside the change that waits for it.
    let db = Connection::open(file).map_err(say)?;
    db.execute("VACUUM INTO ?", [half.join("glories.db").to_string_lossy()]).map_err(say)?;
    if files.is_dir() {
        for f in fs::read_dir(files).map_err(disk)? {
            let f = f.map_err(disk)?;
            if f.path().is_file() { fs::copy(f.path(), half.join("cards").join(f.file_name())).map_err(disk)?; }
        }
    }
    fs::rename(&half, &to).map_err(disk)
}

impl Store {
    /// `dir` holds `glories.db`; the missions are in `missions`.
    pub fn open(dir: &Path, missions: &Path, who: &str) -> Res<Store> {
        rename(dir, missions)?;
        if !missions.is_dir() { return Err(format!("there are no mission files at {}", missions.display())) }
        fs::create_dir_all(dir).map_err(disk)?;
        trouble::keep_in(dir);
        let db = Connection::open(dir.join("glories.db")).map_err(say)?;
        db.busy_timeout(Duration::from_secs(5)).map_err(say)?;
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;").map_err(say)?;
        let store = Store {
            db, missions: missions.into(), who: who.into(), seen: Cell::new((0, day_of(Local::now()))), more: Cell::new(false),
            trouble: RefCell::default(), unsaid: RefCell::default(), notes: RefCell::default(),
        };
        store.whole(|| {
            match store.one::<i64>("PRAGMA user_version", [])? {
                0 => store.db.execute_batch(SCHEMA).map_err(say),
                2 => Ok(()),
                n => Err(format!("this database is from a newer glories (version {n})")),
            }?;
            // The local model's answer for each of the last days.
            store.db.execute_batch("CREATE TABLE IF NOT EXISTS words (day TEXT PRIMARY KEY, text TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS sessions (mission INTEGER NOT NULL, n INTEGER NOT NULL, agent TEXT NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL,
                    PRIMARY KEY (mission, n, agent, id))").map_err(say)?;
            // The day a mission was added. For one from before this was kept, the first day in its history.
            if store.one::<i64>("SELECT count(*) FROM pragma_table_info('missions') WHERE name = 'created'", [])? == 0 {
                store.db.execute_batch("ALTER TABLE missions ADD COLUMN created TEXT").map_err(say)?;
                let mut q = store.db.prepare("SELECT p.id, min(h.at) FROM missions p LEFT JOIN history h ON h.mission = p.id GROUP BY p.id").map_err(say)?;
                let first: Vec<(i64, Option<i64>)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).and_then(Iterator::collect).map_err(say)?;
                for (id, at) in first {
                    let day = day_of(at.and_then(|a| Local.timestamp_opt(a, 0).single()).unwrap_or_else(Local::now));
                    store.run("UPDATE missions SET created = ? WHERE id = ?", params![day.to_string(), id])?;
                }
            }
            // How big a glory was when it was finished, and whose: changing the glory later doesn't change what was done.
            if store.one::<i64>("SELECT count(*) FROM pragma_table_info('history') WHERE name = 'mins'", [])? == 0 {
                store.db.execute_batch("ALTER TABLE history ADD COLUMN mins INTEGER; ALTER TABLE history ADD COLUMN agent INTEGER;").map_err(say)?;
            }
            // Whether a glory was declined instead of finished, and when.
            if store.one::<i64>("SELECT count(*) FROM pragma_table_info('glories') WHERE name = 'declined_at'", [])? == 0 {
                store.db.execute_batch("ALTER TABLE glories ADD COLUMN declined_at INTEGER;").map_err(say)?;
            }
            // Which step of a glory a session is on, by its text, so its place on the mission can shift under it. Empty for none.
            if store.one::<i64>("SELECT count(*) FROM pragma_table_info('sessions') WHERE name = 'step'", [])? == 0 {
                store.db.execute_batch("ALTER TABLE sessions ADD COLUMN step TEXT NOT NULL DEFAULT '';").map_err(say)?;
            }
            // Where a mission's work lives, as its `repo:` line says.
            if store.one::<i64>("SELECT count(*) FROM pragma_table_info('missions') WHERE name = 'repo'", [])? == 0 {
                store.db.execute_batch("ALTER TABLE missions ADD COLUMN repo TEXT;").map_err(say)?;
            }
            store.weigh()
        })?;
        store.back_up(dir)?;
        store.sync()?;
        store.seen.set((store.version()?, day_of(Local::now())));
        Ok(store)
    }

    /// Note the size and the owner of whatever was finished, on its line in the history.
    fn weigh(&self) -> Res<()> {
        self.run("UPDATE history SET (mins, agent) = (SELECT coalesce(i.mins, 0), i.agent FROM glories i WHERE i.mission = history.mission AND i.n = history.n)
            WHERE what = 'finished' AND agent IS NULL", []).map(|_| ())
    }

    /// A copy of the database from the start of each day it's opened, for two weeks.
    fn back_up(&self, dir: &Path) -> Res<()> {
        if self.one::<i64>("SELECT count(*) FROM missions", [])? == 0 { return Ok(()) }
        let dir = dir.join("backups");
        let to = dir.join(format!("glories-{}.db", day_of(Local::now())));
        if to.exists() { return Ok(()) }
        fs::create_dir_all(&dir).map_err(disk)?;
        // Written under another name first, so a copy is either whole or not there.
        let half = dir.join(format!(".half-{}-{}", std::process::id(), Local::now().timestamp_nanos_opt().unwrap_or(0) ^ self as *const Store as i64));
        self.run("VACUUM INTO ?", [half.to_string_lossy()])?;
        fs::rename(&half, &to).map_err(disk)?;
        let mut old: Vec<PathBuf> = fs::read_dir(&dir).map_err(disk)?.filter_map(|f| Some(f.ok()?.path()))
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("glories-"))).collect();
        old.sort();
        for p in old.iter().rev().skip(14) { let _ = fs::remove_file(p); }
        Ok(())
    }

    /// Run something as one step: all of it happens, or none.
    fn whole<T>(&self, f: impl FnOnce() -> Res<T>) -> Res<T> {
        self.db.execute_batch("BEGIN IMMEDIATE").map_err(say)?;
        let out = f().and_then(|v| self.db.execute_batch("COMMIT").map_err(say).map(|_| v));
        if out.is_err() { let _ = self.db.execute_batch("ROLLBACK"); }
        out
    }
    fn one<T: rusqlite::types::FromSql>(&self, sql: &str, p: impl rusqlite::Params) -> Res<T> { self.db.query_row(sql, p, |r| r.get(0)).map_err(say) }
    fn run(&self, sql: &str, p: impl rusqlite::Params) -> Res<usize> { self.db.execute(sql, p).map_err(say) }
    fn version(&self) -> Res<i64> { self.one("PRAGMA data_version", []) }

    fn log(&self, who: &str, mission: i64, n: Option<u32>, what: &str, before: Option<&str>, after: Option<&str>) -> Res<()> {
        self.run("INSERT INTO history (at, who, mission, n, what, before, after) VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![Local::now().timestamp(), who, mission, n, what, before, after]).map(|_| ())
    }

    fn row(&self, key: &str) -> Res<Option<MissionRow>> {
        self.db.query_row("SELECT id, key, name, status, now, about, types, worked, last_glory, changed_at, file, base FROM missions WHERE key = ?", [key], |r| Ok(MissionRow {
            id: r.get(0)?, key: r.get(1)?, name: r.get(2)?, status: r.get(3)?, now: r.get(4)?, about: r.get(5)?, types: r.get(6)?,
            worked: r.get(7)?, last_glory: r.get(8)?, changed: r.get(9)?, file: r.get(10)?, base: r.get(11)?,
        })).optional().map_err(say)
    }
    fn mission(&self, key: &str) -> Res<MissionRow> { self.row(key)?.ok_or_else(|| format!("there's no mission called {key}. Make one with glories new mission \"{key}\".")) }

    /// Every glory a mission ever had, in mission order.
    fn kept(&self, mission: i64) -> Res<Vec<KeptGlory>> {
        let mut q = self.db.prepare_cached("SELECT id, n, text, detail, mins, agent, due, done_at, gone, changed_at, declined_at FROM glories WHERE mission = ? ORDER BY rank, n").map_err(say)?;
        let mut out = q.query_map([mission], |r| {
            let at: Option<i64> = r.get(7)?;
            let dat: Option<i64> = r.get(10)?;
            Ok(KeptGlory {
                id: r.get(0)?, at, declined_at: dat, gone: r.get::<_, Option<String>>(8)?.is_some(), changed: r.get(9)?,
                glory: Glory {
                    n: r.get(1)?, text: r.get(2)?, detail: r.get::<_, String>(3)?.lines().map(String::from).collect(), mins: r.get(4)?,
                    agent: r.get(5)?, due: r.get::<_, Option<String>>(6)?.and_then(|d| d.parse().ok()), done: at.map(date), declined: dat.map(date), steps: vec![],
                },
            })
        }).and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>).map_err(say)?;
        let mut q = self.db.prepare_cached("SELECT text, done_at IS NOT NULL FROM steps WHERE glory = ? ORDER BY rank, id").map_err(say)?;
        for k in &mut out {
            k.glory.steps = q.query_map([k.id], |r| Ok((r.get(0)?, r.get(1)?))).and_then(Iterator::collect).map_err(say)?;
        }
        Ok(out)
    }

    /// Write one glory, keeping the times of what was already done. Says whether anything was different.
    fn put(&self, who: &str, mission: i64, was: Option<&KeptGlory>, w: &Glory, at: i64, rank: usize) -> Res<bool> {
        let keep = |d: Option<NaiveDate>, t: Option<i64>| match (d, t) {
            (None, _) => None,
            (Some(d), Some(t)) if date(t) == d => Some(t),
            (Some(d), _) if date(at) == d => Some(at),
            // All we know is the day.
            (Some(d), _) => d.and_hms_opt(12, 0, 0).and_then(|t| Local.from_local_datetime(&t).earliest()).map(|t| t.timestamp()),
        };
        let done_at = keep(w.done, was.and_then(|k| k.at));
        let declined_at = keep(w.declined, was.and_then(|k| k.declined_at));
        let same = was.is_some_and(|k| !k.gone && k.glory == *w);
        let detail = w.detail.join("\n");
        self.run("INSERT INTO glories (mission, n, text, detail, mins, agent, due, done_at, rank, changed_at, declined_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?12)
            ON CONFLICT (mission, n) DO UPDATE SET text = ?3, detail = ?4, mins = ?5, agent = ?6, due = ?7, done_at = ?8, rank = ?9, gone = NULL, declined_at = ?12,
            changed_at = CASE WHEN ?11 THEN changed_at ELSE ?10 END",
            params![mission, w.n, w.text, detail, w.mins, w.agent, w.due.map(|d| d.to_string()), done_at, rank as i64, at * 1000, same, declined_at])?;
        if same { return Ok(false) }
        let id: i64 = self.one("SELECT id FROM glories WHERE mission = ? AND n = ?", params![mission, w.n])?;
        if was.is_none_or(|k| k.glory.steps != w.steps) {
            let mut q = self.db.prepare("SELECT text, done_at FROM steps WHERE glory = ?").map_err(say)?;
            let times: Vec<(String, Option<i64>)> = q.query_map([id], |r| Ok((r.get(0)?, r.get(1)?))).and_then(Iterator::collect).map_err(say)?;
            self.run("DELETE FROM steps WHERE glory = ?", [id])?;
            for (rank, (text, done)) in w.steps.iter().enumerate() {
                let t = times.iter().find(|t| t.0 == *text).and_then(|t| t.1);
                self.run("INSERT INTO steps (glory, text, done_at, rank) VALUES (?, ?, ?, ?)", params![id, text, done.then(|| t.unwrap_or(at)), rank as i64])?;
            }
        }
        match was {
            None => self.log(who, mission, Some(w.n), "added", None, Some(&w.text))?,
            Some(k) => {
                let o = &k.glory;
                if k.gone { self.log(who, mission, Some(w.n), "came back", None, Some(&w.text))? }
                if o.text != w.text { self.log(who, mission, Some(w.n), "reworded", Some(&o.text), Some(&w.text))? }
                match (o.done, w.done) {
                    (None, Some(_)) => { self.log(who, mission, Some(w.n), "finished", None, Some(&w.text))?; self.weigh()? }
                    // Declining a finished glory already logged "declined"; don't also say "reopened".
                    (Some(_), None) if w.declined.is_none() => self.log(who, mission, Some(w.n), "reopened", None, Some(&w.text))?,
                    _ => {}
                }
                match (o.declined, w.declined) {
                    (None, Some(_)) => self.log(who, mission, Some(w.n), "declined", None, Some(&w.text))?,
                    // Finishing a declined glory already logged "finished"; don't also say "reopened".
                    (Some(_), None) if w.done.is_none() => self.log(who, mission, Some(w.n), "reopened", None, Some(&w.text))?,
                    _ => {}
                }
                let has = |l: &[(String, bool)], t: &str| l.iter().find(|s| s.0 == t).map(|s| s.1);
                for (t, done) in &w.steps {
                    let what = match (has(&o.steps, t), done) {
                        (None, _) => "step added", (Some(false), true) => "step finished", (Some(true), false) => "step reopened", _ => continue,
                    };
                    self.log(who, mission, Some(w.n), what, None, Some(t))?;
                }
                for (t, _) in &o.steps { if has(&w.steps, t).is_none() { self.log(who, mission, Some(w.n), "step removed", Some(t), None)? } }
                let facts = |w: &Glory| Glory { n: 1, due: w.due, mins: w.mins, agent: w.agent, ..Glory::default() }.lines("")[0].split_once("-1 ").map_or(String::new(), |l| l.1.trim().to_string());
                if facts(o) != facts(w) { self.log(who, mission, Some(w.n), "changed", Some(&facts(o)), Some(&facts(w)))? }
                if o.detail != w.detail { self.log(who, mission, Some(w.n), "detail", Some(&o.detail.join(" ")), Some(&w.detail.join(" ")))? }
            }
        }
        Ok(true)
    }

    /// Keep the furthest a top line got today. Only taking something back lets it shorten.
    fn hold(&self, mission: i64, back: bool) -> Res<()> {
        let kept = self.kept(mission)?;
        let now = share(&kept.iter().filter(|k| !k.gone).map(|k| &k.glory).collect::<Vec<_>>());
        let today = day_of(Local::now()).to_string();
        self.run("UPDATE missions SET held = CASE WHEN held_day = ?2 AND NOT ?4 THEN max(held, ?3) ELSE ?3 END, held_day = ?2 WHERE id = ?1", params![mission, today, now, back]).map(|_| ())
    }

    /// A new mission from nothing. It's written as a new file and read in like any other mission, so the
    /// database row comes from the same place. Nothing is overwritten: a key or a file name already in use is refused.
    pub fn new_mission(&self, name: &str, key: &str, types: &[String], status: &str, repo: Option<&str>, about: Option<&str>) -> Res<()> {
        let name = one_line(name);
        if name.is_empty() { return Err("a mission needs a name".into()) }
        check_key(key)?;
        if !["active", "blocked", "parked", "stalled", "idea"].contains(&status) { return Err(format!("a new mission can't be “{status}”")) }
        if types.iter().any(|t| t.is_empty() || t.contains([',', '[', ']'])) { return Err("types are single words, like dev or music".into()) }
        if self.row(key)?.is_some() { return Err(format!("there's already a mission called {key} (open, closed or missing); nothing was changed")) }
        let file = format!("{key}.md");
        let path = self.missions.join(&file);
        // Creating the file is the claim: of two at once, only one gets it.
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists => format!("there's already a mission called {file}; nothing was changed"),
            _ => disk(e),
        })?;
        if let Err(e) = f.write_all(mission_text(&name, key, types, status, repo, about).as_bytes()) {
            drop(f);
            let _ = fs::remove_file(&path);
            return Err(disk(e));
        }
        Ok(())
    }

    /// Say when a mission really began. It isn't in the history, because that would count as work on it today.
    pub fn since(&self, key: &str, day: &str) -> Res<String> {
        let day = NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|_| format!("“{day}” isn't a date like 2026-09-14"))?;
        if day > day_of(Local::now()) { return Err(format!("{day} is still to come")) }
        self.whole(|| {
            let id = self.mission(key)?.id;
            let old = self.one::<Option<String>>("SELECT created FROM missions WHERE id = ?", [id])?;
            self.run("UPDATE missions SET created = ? WHERE id = ?", params![day.to_string(), id])?;
            Ok(format!("{key} is from {day}{}", old.map_or(String::new(), |o| format!(", it was {o}"))))
        })
    }

    // ── Missions ──────────────────────────────────────────────────────────────

    /// Bring every mission and the database in step. Says whether anything here changed.
    pub fn sync(&self) -> Res<bool> {
        let mut files: Vec<String> = fs::read_dir(&self.missions).map_err(disk)?.filter_map(|f| f.ok()?.file_name().into_string().ok())
            .filter(|f| f.ends_with(".md") && f != "README.md" && !f.starts_with('.')).collect();
        files.sort();
        let mut changed = false;
        let mut trouble = vec![];
        for f in &files {
            match self.sync_mission(f) {
                Ok((c, t)) => { changed |= c; trouble.extend(t.map(|t| (f.clone(), t))) }
                Err(e) => trouble.push((f.clone(), e)),
            }
        }
        // A mission whose file isn't there leaves the screen, but nothing is thrown away.
        let mut q = self.db.prepare_cached("SELECT id, file, missing FROM missions").map_err(say)?;
        let rows: Vec<(i64, String, bool)> = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).and_then(Iterator::collect).map_err(say)?;
        for (id, file, was) in rows {
            let missing = !files.contains(&file);
            if missing != was { self.run("UPDATE missions SET missing = ? WHERE id = ?", params![missing, id])?; changed = true }
        }
        let old = self.trouble.replace(trouble.clone());
        for t in trouble { if !old.contains(&t) { let t = format!("{}: {}", t.0, t.1); trouble::note("mission", &t); self.unsaid.borrow_mut().push(t) } }
        Ok(changed)
    }

    fn sync_mission(&self, file: &str) -> Res<(bool, Option<String>)> {
        let path = self.missions.join(file);
        for _ in 0..5 {
            let Some((mark, at)) = stamp(&path) else { return Ok((false, None)) };
            let known: Option<(Option<String>, bool)> = self.db.query_row("SELECT stamp, dirty FROM missions WHERE file = ?", [file],
                |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(say)?;
            // Trouble is worked out again each time, so it goes away as soon as the mission is fixed.
            let had = self.trouble.borrow().iter().any(|t| t.0 == file);
            let ours = known.as_ref().is_some_and(|k| k.0.as_deref() == Some(&mark));
            if ours && known.is_some_and(|k| !k.1) && !had { return Ok((false, None)) }
            // Unless it's as we left it, it may still be half written. The next look is soon enough.
            if !ours && at.elapsed().is_ok_and(|e| e < SETTLE) { return Ok((false, self.trouble.borrow().iter().find(|t| t.0 == file).map(|t| t.1.clone()))) }
            let text = fs::read_to_string(&path).map_err(disk)?;
            if text.trim().is_empty() { return Err("it's empty, so I left everything as it was".into()) }
            if stamp(&path).is_none_or(|s| s.0 != mark) { continue }
            let mut retry = false;
            let out = self.whole(|| {
                let (new, changed, trouble) = self.merge_mission(file, &text, at)?;
                if new != text && !replace(&path, &text, &new).map_err(|e| format!("couldn't save it: {e}"))? {
                    retry = true;
                    return Err(String::new());
                }
                let now = stamp(&path).map(|s| s.0);
                // The file goes first. If we stop between the two, the next look finds the same change in it.
                self.run("UPDATE missions SET stamp = ? WHERE file = ?", params![now, file])?;
                Ok((changed, trouble))
            });
            if !retry { return out }
        }
        Err("someone keeps writing to it; I'll try again".into())
    }

    /// Merge a mission's text into the database. Returns the text the mission should have.
    fn merge_mission(&self, file: &str, text: &str, at: SystemTime) -> Res<(String, bool, Option<String>)> {
        let slug = file.trim_end_matches(".md");
        let mtime = ms(at);
        let mut mission = Mission::parse(text, slug, date(mtime / 1000))?;
        let key = mission.head.key.clone();
        let old = self.row(&key)?;
        if let Some(r) = &old && r.file != file && self.missions.join(&r.file).exists() {
            return Err(format!("{} already uses the name {key}", r.file));
        }
        let fresh = old.is_none();
        let row = match old {
            Some(r) => r,
            None => {
                let h = &mission.head;
                self.run("INSERT INTO missions (key, name, types, status, now, about, file, created) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    params![key, h.name, h.types.join(","), h.status, h.now, h.about, file, day_of(Local::now()).to_string()])?;
                self.mission(&key)?
            }
        };
        let base = row.base.as_deref().and_then(|b| Mission::parse(b, slug, date(mtime / 1000)).ok());
        if !mission.has_work && base.as_ref().is_some_and(|b| b.has_work) { return Err("its Work section is gone, so I left everything as it was".into()) }
        let mut changed = fresh;

        // Glories finished a while ago leave the mission. The database keeps them.
        self.run("UPDATE glories SET gone = 'old' WHERE mission = ? AND gone IS NULL AND (done_at < ?2 OR declined_at < ?2)",
            params![row.id, Local::now().timestamp() - KEEP_DAYS * 86400])?;
        let kept = self.kept(row.id)?;
        let in_base = |n: u32| base.as_ref().and_then(|b| b.glories().find(|w| w.n == n));

        // Number what has none, and what took a number that belongs to something else.
        let mut last = mission.head.last_glory.max(row.last_glory).max(kept.iter().map(|k| k.glory.n).max().unwrap_or(0));
        let numbers: Vec<(u32, String)> = mission.glories().map(|w| (w.n, w.text.clone())).collect();
        let mut taken = BTreeSet::new();
        for p in &mut mission.parts {
            let Part::Glory(w, _, tidy) = p else { continue };
            let known = in_base(w.n).map(|b| b.text.clone());
            let twin = numbers.iter().filter(|o| o.0 == w.n).count() > 1 && known.as_ref().is_some_and(|t| *t != w.text && numbers.contains(&(w.n, t.clone())));
            let clash = known.is_none() && kept.iter().any(|k| !k.gone && k.glory.n == w.n && k.glory.text != w.text);
            if w.n == 0 || taken.contains(&w.n) || twin || (clash && mission.problems.is_empty()) { last += 1; w.n = last; *tidy = false }
            taken.insert(w.n);
        }

        // A glory we can't find while there's a line we can't read is probably that line. Leave it be.
        let numbered = |l: &str| kept.iter().map(|k| k.glory.n).find(|n| l.contains(&format!("#{key}-{n} ")));
        let vague = mission.problems.iter().any(|l| numbered(l).is_none());
        let frozen = |n: u32| !taken.contains(&n) && (vague || mission.problems.iter().any(|l| numbered(l) == Some(n)));

        let mut order: Vec<u32> = mission.glories().map(|w| w.n).collect();
        order.extend(kept.iter().map(|k| k.glory.n).filter(|n| !taken.contains(n)));
        let mut glories: Vec<Glory> = vec![];
        let mut said = vec![];
        for n in order {
            if frozen(n) { continue }
            let was = kept.iter().find(|k| k.glory.n == n);
            let live = was.filter(|k| !k.gone).map(|k| &k.glory);
            let in_file = mission.glories().find(|w| w.n == n);
            let mut lost: Vec<Lost> = vec![];
            match merge(in_base(n), in_file, live, was.is_none_or(|k| mtime > k.changed), &mut lost) {
                Some(w) => {
                    // The first time a mission is read isn't news.
                    let who = if fresh { "import" } else { "file" };
                    changed |= self.put(who, row.id, was, &w, mtime / 1000, glories.len())?;
                    glories.push(w);
                }
                None => if let Some(k) = was && !k.gone {
                    self.run("UPDATE glories SET gone = 'removed', changed_at = ? WHERE id = ?", params![mtime, k.id])?;
                    self.log("file", row.id, Some(n), "removed", Some(&k.glory.text), None)?;
                    changed = true;
                },
            }
            for (what, text) in lost {
                self.log("both", row.id, Some(n), &format!("{what} set aside"), Some(&text), None)?;
                if what == "done" { said.push(format!("#{key}-{n} is still open: {text}")) }
            }
        }

        // The mission itself.
        let f = &mission.head;
        let b = base.as_ref().map(|b| &b.head);
        let newer = mtime > row.changed;
        let mut lost = vec![];
        let mut head = MissionHead {
            status: pick("status", b.map(|b| &b.status), &f.status, &row.status, newer, &mut lost),
            now: pick("now", b.map(|b| &b.now), &f.now, &row.now, newer, &mut lost),
            about: pick("about", b.map(|b| &b.about), &f.about, &row.about, newer, &mut lost),
            last_glory: last, ..f.clone()
        };
        for (what, text) in lost { self.log("both", row.id, None, &format!("{what} set aside"), Some(&text), None)? }
        // A mission with open work isn't done, whichever of the two came first. Declined work doesn't hold it back.
        if head.status == "done" && let Some(w) = glories.iter().find(|w| w.done.is_none() && w.declined.is_none()) {
            head.status = b.map(|b| b.status.clone()).filter(|s| s != "done").unwrap_or("active".into());
            said.push(format!("{} stays open: “{}” isn't done", f.name, w.text));
        }
        // `next` follows the top glory, unless whoever wrote the mission set it themselves.
        let top = |i: &[Glory]| i.iter().find(|w| w.done.is_none() && w.declined.is_none()).map(|w| w.text.clone());
        if let Some(b) = &base && !f.next.is_empty() && f.next == b.head.next {
            let (was, now) = (top(&b.glories().cloned().collect::<Vec<_>>()), top(&glories));
            if let Some(now) = now && Some(&now) != was.as_ref() {
                let from_next = head.now == head.next;
                head.next = now;
                if from_next { head.now = head.next.clone() }
            }
        }
        let new = mission.render(&head, &glories);
        let types = head.types.join(",");
        let worked = head.worked.map(|d| d.to_string());
        let differs = head.status != row.status || head.now != row.now || head.about != row.about || head.name != row.name || types != row.types || worked != row.worked;
        if head.status != row.status { self.log("file", row.id, None, "status", Some(&row.status), Some(&head.status))? }
        if head.now != row.now { self.log("file", row.id, None, "now", Some(&row.now), Some(&head.now))? }
        self.run("UPDATE missions SET name = ?, types = ?, status = ?, now = ?, about = ?, worked = ?, last_glory = ?, base = ?, file = ?, dirty = 0, missing = 0,
            closed_at = CASE WHEN ?3 = 'done' THEN coalesce(closed_at, ?10) END, repo = ?12 WHERE id = ?11",
            params![head.name, types, head.status, head.now, head.about, worked, last, new, file, mtime / 1000, row.id, head.repo])?;
        changed |= differs;
        if changed { self.hold(row.id, false)? }
        let trouble = match mission.problems.len() {
            0 => None,
            n => Some(format!("I can't read {}: {}", if n == 1 { "a line".into() } else { format!("{n} lines") }, mission.problems[0].trim())),
        };
        self.unsaid.borrow_mut().extend(said);
        Ok((new, changed, trouble))
    }

    // ── Changes ────────────────────────────────────────────────────────────

    /// Make one change, then bring its mission up to date. Returns the number of a glory that was added.
    pub fn change(&self, c: &Change) -> Res<Option<u32>> {
        let out = self.whole(|| self.apply(c))?;
        if self.sync()? { self.more.set(true) }
        Ok(out)
    }

    /// Remember which agent session works on what: a glory like `radio-1`, or a whole mission; `step` is that
    /// glory's step, by its own text, so it still finds it once steps are added or removed around it.
    pub fn link(&self, what: &str, step: Option<&str>, agent: &str, id: &str, on: bool) -> Res<()> {
        let what = what.trim_start_matches('#');
        let (key, n) = match self.row(what)? { Some(_) => (what.to_string(), 0), None => reference(what)? };
        let p = self.mission(&key)?;
        let step = if n == 0 { None } else { step };
        if n > 0 {
            let kept = self.kept(p.id)?;
            let w = kept.iter().find(|k| k.glory.n == n).ok_or_else(|| format!("there's no #{key}-{n}"))?;
            if let Some(s) = step && !w.glory.steps.iter().any(|st| st.0 == s) { return Err(format!("#{key}-{n} has no step like that.")) }
        }
        let step = step.unwrap_or("");
        if on { self.run("INSERT OR REPLACE INTO sessions (mission, n, agent, id, at, step) VALUES (?, ?, ?, ?, ?, ?)", params![p.id, n, agent, id, Local::now().timestamp(), step])?; }
        else { self.run("DELETE FROM sessions WHERE mission = ? AND n = ? AND agent = ? AND id = ? AND step = ?", params![p.id, n, agent, id, step])?; }
        Ok(())
    }
    /// Every session glories remembers, with its mission; the latest first.
    pub fn linked(&self) -> Res<Vec<(String, Known)>> {
        let mut q = self.db.prepare_cached("SELECT p.key, s.n, s.step, s.agent, s.id FROM sessions s JOIN missions p ON p.id = s.mission ORDER BY s.at DESC, s.rowid DESC").map_err(say)?;
        q.query_map([], |r| { let step: String = r.get(2)?; Ok((r.get(0)?, (r.get(1)?, (!step.is_empty()).then_some(step), r.get(3)?, r.get(4)?))) }).and_then(Iterator::collect).map_err(say)
    }
    /// What a session is on, the latest first: which glory or step, whether it's done, and what it says. For glory that
    /// isn't a glory, it's the mission's name and no text.
    pub fn on(&self, agent: &str, id: &str) -> Res<Vec<(String, bool, String)>> {
        let mut out = vec![];
        for (key, (n, step, a, i)) in self.linked()? {
            if a != agent || i != id { continue }
            if n == 0 { out.push((key, false, String::new())); continue }
            let p = self.mission(&key)?;
            out.extend(self.kept(p.id)?.into_iter().find(|k| k.glory.n == n).map(|k| match step {
                Some(s) => { let done = k.glory.steps.iter().any(|st| st.0 == s && st.1); (format!("{key}-{n}"), done, s) }
                None => (format!("{key}-{n}"), k.glory.done.is_some(), k.glory.text),
            }));
        }
        Ok(out)
    }
    /// What a session should be called: the last glory or step it went to work on.
    pub fn title(&self, agent: &str, id: &str) -> Res<Option<String>> {
        let Some((key, (n, step, ..))) = self.linked()?.into_iter().find(|(_, (n, _, a, i))| *n > 0 && a == agent && i == id) else { return Ok(None) };
        let p = self.mission(&key)?;
        Ok(self.kept(p.id)?.into_iter().find(|k| k.glory.n == n).map(|k| name(&key, n, step.as_deref().unwrap_or(&k.glory.text))))
    }

    /// Change a glory in place, whether or not someone took it off the mission meanwhile.
    fn glory(&self, r: &str, f: impl FnOnce(&mut Glory) -> Res<()>) -> Res<()> {
        let (key, n) = reference(r)?;
        let p = self.mission(&key)?;
        let kept = self.kept(p.id)?;
        let (rank, was) = kept.iter().enumerate().find(|(_, k)| k.glory.n == n).ok_or_else(|| format!("there's no #{key}-{n}"))?;
        let mut w = was.glory.clone();
        f(&mut w)?;
        let back = (was.glory.done.is_some() && w.done.is_none()) || (was.glory.declined.is_some() && w.declined.is_none())
            || was.glory.steps.iter().any(|s| s.1 && w.steps.contains(&(s.0.clone(), false)));
        if self.put(&self.who, p.id, Some(was), &w, Local::now().timestamp(), rank)? { self.touch(&p, w.done.is_none() && w.declined.is_none(), back)? }
        Ok(())
    }
    /// A mission changed. An open glory on a closed mission opens it again.
    fn touch(&self, p: &MissionRow, open: bool, back: bool) -> Res<()> {
        self.run("UPDATE missions SET dirty = 1 WHERE id = ?", [p.id])?;
        if open && p.status == "done" { self.set_status(p, "active")? }
        self.hold(p.id, back)
    }
    fn set_status(&self, p: &MissionRow, to: &str) -> Res<()> {
        // `resting` covers two words; don't turn one into the other.
        if p.status == to || (status(&p.status) == status(to) && status(to) != 0) { return Ok(()) }
        let now = Local::now();
        self.log(&self.who, p.id, None, "status", Some(&p.status), Some(to))?;
        self.run("UPDATE missions SET status = ?1, changed_at = ?2, dirty = 1, closed_at = CASE WHEN ?1 = 'done' THEN ?3 END WHERE id = ?4",
            params![to, now.timestamp_millis(), now.timestamp(), p.id]).map(|_| ())
    }
    fn set_text(&self, key: &str, what: &'static str, to: &str) -> Res<()> {
        let p = self.mission(key)?;
        let (was, to) = (if what == "now" { &p.now } else { &p.about }, one_line(to));
        if *was == to { return Ok(()) }
        self.log(&self.who, p.id, None, what, Some(was), Some(&to))?;
        self.run(&format!("UPDATE missions SET {what} = ?, changed_at = ?, dirty = 1 WHERE id = ?"), params![to, Local::now().timestamp_millis(), p.id]).map(|_| ())
    }

    fn apply(&self, c: &Change) -> Res<Option<u32>> {
        let today = Local::now().date_naive();
        match c {
            Change::Closed(r, seen) => self.glory(r, |w| {
                // Finishing covers the steps you could see, not one that arrived a moment ago.
                if let (Some(seen), None) = (seen, w.done) && let Some(s) = w.steps.iter().find(|s| !s.1 && !seen.contains(&s.0)) {
                    return Err(format!("#{r} just got a new step: “{}”.", s.0));
                }
                w.done.get_or_insert(today);
                w.declined = None;
                w.steps.iter_mut().for_each(|s| s.1 = true);
                Ok(())
            })?,
            Change::Reopened(r, open) => self.glory(r, |w| {
                w.done = None;
                w.declined = None;
                w.steps.iter_mut().filter(|s| open.contains(&s.0)).for_each(|s| s.1 = false);
                Ok(())
            })?,
            // Declining leaves the steps as they are: it isn't finishing.
            Change::Declined(r) => self.glory(r, |w| { w.declined.get_or_insert(today); w.done = None; Ok(()) })?,
            Change::Reworded(r, text) => self.glory(r, |w| { w.text = one_line(text); Ok(()) })?,
            Change::Sized(r, mins) => self.glory(r, |w| { w.mins = Some(*mins); Ok(()) })?,
            Change::StepAdded(r, text) => self.glory(r, |w| {
                let text = one_line(text);
                if w.steps.iter().any(|s| s.0 == text) { return Err(format!("#{r} already has that step.")) }
                w.steps.push((text, false));
                w.done = None;
                Ok(())
            })?,
            Change::StepDone(r, text, done) => self.glory(r, |w| {
                match w.steps.iter_mut().find(|s| s.0 == *text) {
                    Some(s) => s.1 = *done,
                    None if *done => w.steps.push((text.clone(), true)),
                    None => return Err(format!("that step isn't on #{r} anymore.")),
                }
                if !done { w.done = None }
                Ok(())
            })?,
            Change::Detailed(r, was, text) => self.glory(r, |w| {
                let text = one_line(text);
                match w.detail.iter().position(|d| d == was) {
                    Some(k) if text.is_empty() => { w.detail.remove(k); }
                    Some(k) => w.detail[k] = text,
                    None if !text.is_empty() => w.detail.push(text),
                    None => {}
                }
                Ok(())
            })?,
            Change::StepReworded(r, was, text) => {
                self.glory(r, |w| {
                    let text = one_line(text);
                    if w.steps.iter().any(|s| s.0 == text && s.0 != *was) { return Err(format!("#{r} already has that step.")) }
                    match w.steps.iter_mut().find(|s| s.0 == *was) { Some(s) => s.0 = text, None => w.steps.push((text, false)) }
                    Ok(())
                })?;
                // A session linked to the step by its old wording follows it to the new one.
                let (key, n) = reference(r)?;
                let p = self.mission(&key)?;
                self.run("UPDATE sessions SET step = ? WHERE mission = ? AND n = ? AND step = ?", params![one_line(text), p.id, n, was])?;
            }
            Change::Removed(r) => {
                let (key, n) = reference(r)?;
                let p = self.mission(&key)?;
                let now = Local::now().timestamp_millis();
                if self.run("UPDATE glories SET gone = 'removed', changed_at = ? WHERE mission = ? AND n = ? AND gone IS NULL", params![now, p.id, n])? == 0 { return Err(format!("there's no #{key}-{n}")) }
                self.log(&self.who, p.id, Some(n), "removed", None, None)?;
                self.touch(&p, false, false)?;
            }
            Change::Restored(r) => self.glory(r, |_| Ok(()))?,
            Change::Added { mission, text, mins, agent } => {
                let p = self.mission(mission)?;
                let kept = self.kept(p.id)?;
                let n = p.last_glory.max(kept.iter().map(|k| k.glory.n).max().unwrap_or(0)) + 1;
                let w = Glory { n, text: one_line(text), mins: *mins, agent: *agent, ..Glory::default() };
                if w.text.is_empty() { return Err("it needs a few words".into()) }
                self.put(&self.who, p.id, None, &w, Local::now().timestamp(), kept.len())?;
                self.run("UPDATE missions SET last_glory = ? WHERE id = ?", params![n, p.id])?;
                self.touch(&p, true, false)?;
                return Ok(Some(n));
            }
            Change::Now(key, text) => self.set_text(key, "now", text)?,
            Change::About(key, text) => self.set_text(key, "about", text)?,
            Change::Status(key, to) => {
                let p = self.mission(key)?;
                let to = word(to);
                if !["active", "blocked", "parked", "stalled", "idea", "done"].contains(&to) { return Err(format!("“{to}” isn't a status")) }
                if to == "done" {
                    let open: Vec<Glory> = self.kept(p.id)?.into_iter().filter(|k| !k.gone && k.glory.done.is_none() && k.glory.declined.is_none()).map(|k| k.glory).collect();
                    if let Some(w) = open.first() {
                        let rest = match open.len() { 1 => " is open".into(), n => format!(" and {} more are open", n - 1) };
                        return Err(format!("{} can't close yet: “{}”{rest}.", p.name, w.text));
                    }
                }
                self.set_status(&p, to)?;
            }
            Change::Hidden(key, yes) => {
                let p = self.mission(key)?;
                let day = day_of(Local::now()).to_string();
                self.run("DELETE FROM hidden WHERE day < ? OR (mission = ? AND day = ?)", params![day, p.id, day])?;
                if *yes { self.run("INSERT INTO hidden VALUES (?, ?)", params![p.id, day])?; }
            }
            Change::Notes(lines) => {
                let text: String = self.one("SELECT text FROM outline", [])?;
                // Lines someone else added since we last looked stay.
                let seen = self.notes.borrow().clone();
                let mut all = lines.clone();
                all.extend(text.lines().filter(|l| !seen.iter().any(|s| s == l) && !lines.iter().any(|s| s == l)).map(String::from));
                let new = all.join("\n");
                if new != text {
                    self.run("INSERT INTO history (at, who, what, before) VALUES (?, ?, 'notes', ?)", params![Local::now().timestamp(), self.who, text])?;
                    self.run("UPDATE outline SET text = ?", [&new])?;
                }
                *self.notes.borrow_mut() = all;
            }
            Change::NewMission { name, key, types, status, repo, about } => {
                self.new_mission(name, key, types, status, repo.as_deref(), about.as_deref())?;
            }
        }
        Ok(None)
    }

    // ── For the command ────────────────────────────────────────────────────

    pub fn keys(&self) -> Res<Vec<(String, String, String)>> {
        let mut q = self.db.prepare("SELECT key, status, name FROM missions WHERE NOT missing ORDER BY key").map_err(say)?;
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).and_then(Iterator::collect).map_err(say)
    }
    /// A mission's glories as they stand in its file.
    pub fn show(&self, key: &str) -> Res<String> {
        let p = self.mission(key)?;
        let lines: Vec<String> = self.kept(p.id)?.iter().filter(|k| !k.gone).flat_map(|k| k.glory.lines(&p.key)).collect();
        Ok(format!("{} ({})\n{}\n\n{}", p.name, p.status, p.now, lines.join("\n")))
    }
    /// The steps of a glory, for picking one by its place.
    pub fn steps(&self, r: &str) -> Res<Vec<(String, bool)>> {
        let (key, n) = reference(r)?;
        let p = self.mission(&key)?;
        self.kept(p.id)?.into_iter().find(|k| k.glory.n == n).map(|k| k.glory.steps).ok_or_else(|| format!("there's no #{key}-{n}"))
    }
    /// What happened, oldest first. `about` is a mission, a glory, or empty for everything. Notes are private and left out.
    pub fn history(&self, about: &str) -> Res<Vec<String>> {
        let (key, n) = match reference(about) {
            Ok((k, n)) if self.row(about)?.is_none() => (k, Some(n)),
            _ => (about.to_string(), None),
        };
        if !key.is_empty() { self.mission(&key)?; }
        let mut q = self.db.prepare("SELECT h.at, h.who, p.key, h.n, h.what, h.before, h.after FROM history h JOIN missions p ON p.id = h.mission
            WHERE (?1 = '' OR p.key = ?1) AND (?2 IS NULL OR h.n = ?2) ORDER BY h.id").map_err(say)?;
        q.query_map(params![key, n], |r| {
            let at = Local.timestamp_opt(r.get(0)?, 0).single().map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M").to_string());
            let (who, key, n, what): (String, String, Option<u32>, String) = (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?);
            let (a, b): (Option<String>, Option<String>) = (r.get(5)?, r.get(6)?);
            let which = n.map_or(key.clone(), |n| format!("#{key}-{n}"));
            let text = [a, b].into_iter().flatten().map(|s| one_line(&s)).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" → ");
            Ok(format!("{at}  {who:8} {which} {what}  {text}").trim_end().to_string())
        }).and_then(Iterator::collect).map_err(say)
    }
    /// Sync, waiting for missions that were saved a moment ago.
    pub fn settle(&self) -> Res<()> {
        for _ in 0..10 {
            self.sync()?;
            let young = fs::read_dir(&self.missions).map_err(disk)?.filter_map(|f| f.ok()?.metadata().ok()?.modified().ok()).any(|t| t.elapsed().is_ok_and(|e| e < SETTLE));
            if !young { break }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.sync().map(|_| ())
    }

    fn day(&self) -> Res<Day> {
        let now = Local::now();
        let today = day_of(now);
        let ago = |at: i64| (at - now.timestamp()) as f32;
        let mut q = self.db.prepare("SELECT id, key, name, types, status, now, about, worked, closed_at, held, held_day,
            (SELECT max(at) FROM history h WHERE h.mission = p.id AND who <> 'import'), EXISTS (SELECT 1 FROM hidden WHERE mission = p.id AND day = ?), created, repo
            FROM missions p WHERE NOT missing").map_err(say)?;
        let mut rows = q.query_map([today.to_string()], |r| {
            let word: String = r.get(4)?;
            let last = r.get::<_, Option<i64>>(11)?.and_then(|t| Local.timestamp_opt(t, 0).single()).map(day_of);
            let last = last.max(r.get::<_, Option<String>>(7)?.and_then(|d| d.parse().ok()));
            let days = last.map(|d| (today - d).num_days().max(0));
            let status = status(&word);
            let moved = match (status, days) {
                (_, None) => String::new(),
                (_, Some(0)) => "moved today".into(),
                (2 | 3, Some(1)) => "napping since yesterday".into(),
                (2 | 3, Some(n)) => format!("napping for {n} days"),
                (_, Some(1)) => "moved yesterday".into(),
                (_, Some(n)) => format!("moved {n} days ago"),
            };
            Ok((r.get::<_, i64>(0)?, last, data::Mission {
                key: r.get(1)?, name: r.get(2)?, types: r.get::<_, String>(3)?.split(',').filter(|t| !t.is_empty()).map(String::from).collect(),
                status, moved, now: r.get(5)?, about: r.get(6)?, hidden: r.get(12)?, closed: r.get::<_, Option<i64>>(8)?.map(ago),
                held: if r.get::<_, Option<String>>(10)? == Some(today.to_string()) { r.get::<_, f64>(9)? as f32 } else { 0.0 },
                created: r.get(13)?, repo: r.get(14)?,
            }))
        }).and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>).map_err(say)?;
        // What's moving first, then what moved last.
        rows.sort_by(|a, b| (a.2.status, std::cmp::Reverse(a.1), &a.2.key).cmp(&(b.2.status, std::cmp::Reverse(b.1), &b.2.key)));
        let mut glories = vec![];
        let ending = crate::jump::ending(&self.linked()?);
        for (mission, (id, _, about)) in rows.iter().enumerate() {
            for k in self.kept(*id)?.into_iter().filter(|k| !k.gone) {
                let done = k.at.map(ago);
                let w = k.glory;
                let declined = w.declined.is_some();
                // The last session on it is worth picking up before it's gone, so that counts as a date too.
                let fades = ending.iter().find(|e| e.0 == about.key && e.1 == w.n).map(|e| e.2);
                let left = if done.is_some() || declined { None } else { w.due.map(|d| (d - today).num_days()).into_iter().chain(fades).min() };
                glories.push(data::Glory {
                    mission, n: w.n, text: w.text, detail: w.detail, done_name: None, mins: w.mins.unwrap_or(0), yours: !w.agent,
                    quick: w.agent || w.mins.is_some_and(|m| m <= crate::QUICK), done, declined,
                    steps: w.steps.into_iter().map(|(text, d)| data::Step { text, done: d.then_some(done.unwrap_or(-60.0)) }).collect(), left,
                });
            }
        }
        let notes: Vec<String> = self.one::<String>("SELECT text FROM outline", [])?.lines().map(String::from).collect();
        *self.notes.borrow_mut() = notes.clone();
        let mut day = Day {
            missions: rows.into_iter().map(|r| r.2).collect(), glories, notes, week: vec![(vec![], String::new()); 7], ..Day::default()
        };
        if let Some(answer) = self.words(today)? { words::apply(&answer, &mut day, today) }
        Ok(day)
    }
    fn words(&self, day: NaiveDate) -> Res<Option<String>> {
        self.db.query_row("SELECT text FROM words WHERE day = ?", [day.to_string()], |r| r.get(0)).optional().map_err(say)
    }
    /// What to ask for today. Anything that came up in the last four days gets a rest.
    fn question(&self) -> Res<Option<String>> {
        let today = day_of(Local::now());
        if self.words(today)?.is_some() { return Ok(None) }
        let mut lately = vec![];
        for n in 1..=4 { if let Some(w) = self.words(today - chrono::Days::new(n))? { lately.extend(words::glories(&w)) } }
        Ok(words::question(&self.day()?, today, &lately))
    }
}

impl Source for Store {
    fn load(&self) -> Day {
        self.day().unwrap_or_else(|e| {
            self.unsaid.borrow_mut().push(format!("couldn't read the database: {e}"));
            Day::default()
        })
    }
    fn send(&self, c: &Change) -> Res<Option<u32>> { self.change(c) }
    fn settle(&self) { let _ = Store::settle(self); }
    fn live(&self) -> bool { true }
    fn news(&self) -> (bool, bool) {
        let synced = self.sync().unwrap_or_else(|e| { let e = format!("couldn't read the mission files: {e}"); if !self.unsaid.borrow().contains(&e) { self.unsaid.borrow_mut().push(e) } false });
        let now = (self.version().unwrap_or(0), day_of(Local::now()));
        let was = self.seen.replace(now);
        if was.1 != now.1 && let Some(dir) = self.db.path().and_then(|p| Path::new(p).parent()) && let Err(e) = self.back_up(dir) { trouble::note("backup", &e); self.unsaid.borrow_mut().push(format!("no backup today: {e}")) }
        (self.more.take() || synced || was != now, was.1 != now.1)
    }
    fn sessions(&self, key: &str) -> Vec<Known> { self.linked().unwrap_or_default().into_iter().filter(|l| l.0 == key).map(|l| l.1).collect() }
    fn history(&self, key: &str) -> Vec<String> { Store::history(self, key).unwrap_or_default() }
    fn link(&self, key: &str, n: u32, step: Option<&str>, agent: &str, id: &str, on: bool) -> Res<()> { Store::link(self, &if n > 0 { format!("{key}-{n}") } else { key.into() }, step, agent, id, on) }
    fn wants_words(&self) -> Option<String> { self.question().ok().flatten() }
    fn keep_words(&self, answer: &str) {
        let today = day_of(Local::now());
        let _ = self.run("INSERT OR REPLACE INTO words VALUES (?, ?)", [today.to_string(), answer.into()]);
        let _ = self.run("DELETE FROM words WHERE day < ?", [(today - chrono::Days::new(14)).to_string()]);
    }
    fn trouble(&self) -> Option<String> {
        let all = self.unsaid.take();
        if all.is_empty() { None } else { Some(all.join("  ")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    const MISSION_TEXT: &str = "---\ntitle: Radio\nslug: radio\nstatus: active\ntypes: [dev, music]\nnext: Sign in\nlast_glory: 2\n---\n## What\nA player.\n\n## Work\n- [ ] #radio-1 Sign in (3h)\n  - [ ] Warn first\n- [ ] #radio-2 Index errors (agent)\n\n## Links\n- here\n";

    struct Place(PathBuf);
    impl Place {
        fn new() -> Place {
            static N: AtomicU32 = AtomicU32::new(0);
            let p = std::env::temp_dir().join(format!("glories-test-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            fs::create_dir_all(p.join("missions")).unwrap();
            let p = Place(p);
            p.write(MISSION_TEXT);
            p
        }
        fn path(&self) -> PathBuf { self.0.join("missions/radio.md") }
        /// Save the mission as if a second ago, so it counts as settled.
        fn write(&self, s: &str) { self.write_at(s, SystemTime::now() - Duration::from_secs(1)) }
        fn write_at(&self, s: &str, t: SystemTime) {
            fs::write(self.path(), s).unwrap();
            fs::File::options().write(true).open(self.path()).unwrap().set_modified(t).unwrap();
        }
        fn read(&self) -> String { fs::read_to_string(self.path()).unwrap() }
        fn edit(&self, a: &str, b: &str) {
            let s = self.read();
            assert!(s.contains(a), "{a} isn't in:\n{s}");
            self.write(&s.replace(a, b));
        }
        fn open(&self, who: &str) -> Store { Store::open(&self.0, &self.0.join("missions"), who).unwrap() }
    }
    impl Drop for Place { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    /// A planner as 0.2.0 left it, with some of everything in it.
    fn before(p: &Place) {
        let s = p.open("you");
        s.change(&done("radio-1")).unwrap();
        s.link("radio-2", None, "omp", "aa-1", true).unwrap();
        s.change(&Change::Hidden("radio".into(), true)).unwrap();
        drop(s);
        p.edit("last_glory:", "last_item:");
        fs::rename(p.0.join("missions"), p.0.join("cards")).unwrap();
        let _ = fs::remove_dir_all(p.0.join("backups"));
        let db = Connection::open(p.0.join("glories.db")).unwrap();
        db.execute_batch("ALTER TABLE missions RENAME TO projects; ALTER TABLE projects RENAME COLUMN last_glory TO last_item;
            ALTER TABLE glories RENAME TO items; ALTER TABLE items RENAME COLUMN mission TO project; ALTER TABLE items DROP COLUMN declined_at; ALTER TABLE steps RENAME COLUMN glory TO item;
            ALTER TABLE history RENAME COLUMN mission TO project; ALTER TABLE hidden RENAME COLUMN mission TO project; ALTER TABLE sessions RENAME COLUMN mission TO project;
            DROP INDEX history_mission; CREATE INDEX history_project ON history (project, n); INSERT INTO history (at, who, project, n, what) VALUES (1, 'card', 1, 2, 'reworded');
            PRAGMA user_version = 1;").unwrap();
    }
    #[test]
    fn an_older_planner_gets_the_new_names() {
        let p = Place::new();
        before(&p);
        let s = p.open("you");
        assert!(!p.0.join("cards").exists() && p.read().contains("last_glory: 2\n") && !p.read().contains("last_item"), "{}", p.read());
        assert!(p.read().contains("- [x] #radio-1 Sign in"));
        assert_eq!(s.on("omp", "aa-1").unwrap(), [("radio-2".to_string(), false, "Index errors".to_string())]);
        assert!(s.history("").unwrap().iter().any(|l| l.contains("file") && l.contains("reworded")));
        assert_eq!(s.one::<i64>("SELECT count(*) FROM hidden WHERE mission = 1", []).unwrap(), 1);
        s.change(&add("Buy a knob")).unwrap();
        assert!(p.read().contains("#radio-3 Buy a knob"));
        // The copy is the old one, whole.
        let kept = p.0.join("backups/before-0.3.0");
        assert!(fs::read_to_string(kept.join("cards/radio.md")).unwrap().contains("last_item: 2"));
        let db = Connection::open(kept.join("glories.db")).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM items", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        drop(s);
        p.open("you");
    }
    #[test]
    fn new_names_come_all_at_once_or_not_at_all() {
        let p = Place::new();
        before(&p);
        // Files in both folders: it can't tell which ones count.
        fs::create_dir(p.0.join("missions")).unwrap();
        fs::write(p.0.join("missions/tv.md"), "---\nkey: tv\n---\n").unwrap();
        let e = Store::open(&p.0, &p.0.join("missions"), "you").err().unwrap();
        assert!(e.contains("nothing was changed"), "{e}");
        let db = Connection::open(p.0.join("glories.db")).unwrap();
        assert_eq!(db.query_row("SELECT count(*) FROM projects WHERE dirty", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        assert!(p.0.join("cards/radio.md").exists());
        // Stopped between moving the files and the database: the next time finishes it.
        fs::remove_dir_all(p.0.join("missions")).unwrap();
        fs::rename(p.0.join("cards"), p.0.join("missions")).unwrap();
        let s = p.open("you");
        assert_eq!(s.keys().unwrap().len(), 1);
        assert!(p.read().contains("last_glory: 2"));
    }

    fn done(r: &str) -> Change { Change::Closed(r.into(), None) }
    fn add(text: &str) -> Change { Change::Added { mission: "radio".into(), text: text.into(), mins: Some(10), agent: false } }
    /// Pretend the last look at the mission was a while ago, as after our own write.
    fn age(p: &Place) { let s = p.read(); p.write(&s) }

    #[test]
    fn reading_a_mission_leaves_it_alone() {
        let p = Place::new();
        let s = p.open("you");
        assert_eq!(p.read(), MISSION_TEXT);
        assert!(!s.sync().unwrap());
        let d = s.load();
        assert_eq!((d.missions.len(), d.glories.len(), d.glories[0].mins, d.glories[1].quick), (1, 2, 180, true));
        assert!(s.history("").unwrap().iter().all(|l| l.contains("import")));
    }

    #[test]
    fn words_are_asked_for_once_a_day() {
        let p = Place::new();
        let s = p.open("you");
        assert!(s.wants_words().unwrap().contains("radio-1: Sign in"));
        s.keep_words("{\"evening\":\"The owls are early.\",\"reminder\":{\"glory\":\"radio-2\",\"text\":\"Those index errors are still around.\"}}");
        assert!(s.wants_words().is_none() && p.open("me").wants_words().is_none());
        let d = s.load();
        assert_eq!((d.hellos[2].as_deref(), d.reminder.map(|r| r.0)), (Some("The owls are early."), Some(1)));
        assert_eq!(p.read(), MISSION_TEXT);
        // What came up yesterday rests today.
        s.run("UPDATE words SET day = ?", [(day_of(Local::now()) - chrono::Days::new(1)).to_string()]).unwrap();
        let q = s.wants_words().unwrap();
        assert!(q.contains("radio-1:") && !q.contains("radio-2:") && s.load().reminder.is_none());
    }

    #[test]
    fn sessions_belong_to_glories() {
        let p = Place::new();
        let s = p.open("you");
        assert_eq!(s.title("omp", "a").unwrap(), None);
        s.link("#radio-1", None, "omp", "a", true).unwrap();
        s.link("radio", None, "claude", "b", true).unwrap();
        assert!(s.link("radio-9", None, "omp", "a", true).is_err() && s.link("tv-1", None, "omp", "a", true).is_err());
        assert_eq!(s.title("omp", "a").unwrap().unwrap(), "radio-1 Sign in");
        assert_eq!(s.title("claude", "b").unwrap(), None);
        // Going to glory on something else changes the name; the first glory keeps its session.
        s.link("radio-2", None, "omp", "a", true).unwrap();
        assert_eq!(s.title("omp", "a").unwrap().unwrap(), "radio-2 Index errors");
        assert_eq!(s.on("omp", "a").unwrap()[0], ("radio-2".into(), false, "Index errors".into()));
        assert!(s.on("omp", "nobody").unwrap().is_empty());
        assert_eq!(s.on("claude", "b").unwrap(), [("radio".into(), false, String::new())], "work that isn't a glory");
        let mut known = Source::sessions(&s, "radio");
        known.sort();
        assert_eq!(known, [(0, None, "claude".into(), "b".into()), (1, None, "omp".into(), "a".into()), (2, None, "omp".into(), "a".into())]);
        s.link("radio-2", None, "omp", "a", false).unwrap();
        assert_eq!(s.title("omp", "a").unwrap().unwrap(), "radio-1 Sign in");
        // A step, by its text, so its own place on the mission shifting doesn't lose the link.
        s.link("radio-1", Some("Warn first"), "omp", "c", true).unwrap();
        assert_eq!(s.title("omp", "c").unwrap().unwrap(), "radio-1 Warn first");
        assert_eq!(s.on("omp", "c").unwrap(), [("radio-1".into(), false, "Warn first".into())]);
        assert!(s.link("radio-1", Some("no such step"), "omp", "c", true).is_err());
        assert!(name("radio", 1, &"long ".repeat(30)).chars().count() <= 60);
    }

    #[test]
    fn a_reworded_step_keeps_its_session() {
        let p = Place::new();
        let s = p.open("you");
        s.link("radio-1", Some("Warn first"), "omp", "d", true).unwrap();
        s.change(&Change::StepReworded("radio-1".into(), "Warn first".into(), "Warn loudly first".into())).unwrap();
        assert_eq!(s.title("omp", "d").unwrap().unwrap(), "radio-1 Warn loudly first");
        assert_eq!(s.on("omp", "d").unwrap(), [("radio-1".into(), false, "Warn loudly first".into())]);
    }

    #[test]
    fn changes_go_both_ways() {
        let p = Place::new();
        let s = p.open("you");
        s.change(&done("radio-2")).unwrap();
        assert!(p.read().contains("- [x] #radio-2 Index errors (agent, done "));
        assert_eq!(s.change(&add("Buy a hub")).unwrap(), Some(3));
        assert!(p.read().contains(")\n- [ ] #radio-3 Buy a hub (10m)\n\n## Links") && p.read().contains("last_glory: 3"));
        // Someone writes a new glory without a number, and finishes the first.
        p.edit("- [ ] #radio-1 Sign in (3h)", "- [ ] Think about playlists\n- [x] #radio-1 Sign in (3h)");
        assert!(s.sync().unwrap());
        let now = p.read();
        assert!(now.contains("- [ ] #radio-4 Think about playlists\n- [x] #radio-1 Sign in (3h, done ") && now.contains("  - [x] Warn first"), "{now}");
        assert!(now.contains("next: Think about playlists\n"));
        assert!(!s.sync().unwrap(), "once is enough");
        let h = s.history("radio-1").unwrap();
        assert!(h.iter().any(|l| l.contains("file") && l.contains("-1 finished")) && h.iter().any(|l| l.ends_with("step finished  Warn first")), "{h:?}");
        s.change(&Change::Sized("radio-1".into(), 60)).unwrap();
        assert!(s.history("radio-1").unwrap().last().unwrap().ends_with("changed  (3h) → (1h)"));
    }

    #[test]
    fn finishing_removed_glories_brings_it_back() {
        let p = Place::new();
        let (you, agent) = (p.open("you"), p.open("agent"));
        agent.change(&Change::Removed("radio-2".into())).unwrap();
        assert!(!p.read().contains("radio-2"));
        assert!(you.news().0, "the app hears about it");
        assert_eq!(you.load().glories.len(), 1);
        you.change(&done("radio-2")).unwrap();
        assert!(p.read().contains("- [x] #radio-2"));
        // The same when the line is deleted from the mission while you finish it.
        p.edit("- [ ] #radio-1 Sign in (3h)\n  - [ ] Warn first\n", "");
        you.whole(|| you.apply(&done("radio-1"))).unwrap();
        you.sync().unwrap();
        assert!(p.read().contains("- [x] #radio-1 Sign in"));
    }

    #[test]
    fn a_mission_with_new_glories_does_not_close() {
        let p = Place::new();
        let (you, agent) = (p.open("you"), p.open("agent"));
        let close = Change::Status("radio".into(), "done".into());
        you.change(&done("radio-1")).unwrap();
        you.change(&done("radio-2")).unwrap();
        agent.change(&add("One more thing")).unwrap();
        assert!(you.change(&close).unwrap_err().contains("One more thing"));
        agent.change(&done("radio-3")).unwrap();
        you.change(&close).unwrap();
        assert!(p.read().contains("status: done"));
        // Glory added after it closed opens it again, from the command or from the mission.
        agent.change(&add("Late")).unwrap();
        assert!(p.read().contains("status: active"));
        you.change(&done("radio-4")).unwrap();
        you.change(&close).unwrap();
        p.edit("\n\n## Links", "\n- [ ] Even later\n\n## Links");
        you.sync().unwrap();
        assert!(p.read().contains("status: active") && p.read().contains("#radio-5 Even later"));
    }

    #[test]
    fn declined_work_does_not_count_as_finished_but_still_lets_a_mission_close() {
        let p = Place::new();
        let s = p.open("you");
        s.change(&Change::Declined("radio-1".into())).unwrap();
        assert!(p.read().contains("- [-] #radio-1 Sign in (3h, declined "), "{}", p.read());
        assert!(s.history("radio-1").unwrap().last().unwrap().contains("declined"));
        // It's neither open nor finished: the step underneath is left exactly as it was.
        assert!(p.read().contains("  - [ ] Warn first"));
        // A mission can close once what's left is done or declined.
        let close = Change::Status("radio".into(), "done".into());
        assert!(s.change(&close).unwrap_err().contains("Index errors"));
        s.change(&done("radio-2")).unwrap();
        s.change(&close).unwrap();
        assert!(p.read().contains("status: done"));
        // Reopening takes it back, mutually exclusive with done.
        s.change(&Change::Reopened("radio-1".into(), vec![])).unwrap();
        assert!(p.read().contains("- [ ] #radio-1 Sign in (3h)"));
        assert!(s.history("radio-1").unwrap().last().unwrap().contains("reopened"));
    }

    #[test]
    fn a_step_you_have_not_seen_stops_the_finish() {
        let p = Place::new();
        let (you, agent) = (p.open("you"), p.open("agent"));
        agent.change(&Change::StepAdded("radio-1".into(), "Test it".into())).unwrap();
        let finish = Change::Closed("radio-1".into(), Some(vec!["Warn first".into()]));
        assert!(you.change(&finish).unwrap_err().contains("Test it"));
        assert!(p.read().contains("- [ ] #radio-1"));
    }

    #[test]
    fn the_same_number_twice_gets_sorted_out() {
        let p = Place::new();
        let s = p.open("you");
        // The app and an agent both add number 3 before either sees the other.
        s.whole(|| s.apply(&add("From the app"))).unwrap();
        p.edit("(agent)\n", "(agent)\n- [ ] #radio-3 From the agent\n");
        s.sync().unwrap();
        let now = p.read();
        assert!(now.contains("#radio-3 From the app") && now.contains("#radio-4 From the agent"), "{now}");
        p.edit("#radio-4 From the agent\n", "#radio-4 From the agent\n- [ ] #radio-4 Copied line\n");
        s.sync().unwrap();
        assert!(p.read().contains("#radio-4 From the agent\n- [ ] #radio-5 Copied line"));
        assert_eq!(s.load().glories.len(), 5);
    }

    #[test]
    fn the_newest_wording_wins_and_the_other_is_kept() {
        let p = Place::new();
        let s = p.open("you");
        s.whole(|| s.apply(&Change::Reworded("radio-2".into(), "From the app".into()))).unwrap();
        let old = p.read().replace("Index errors", "Older, from the mission");
        p.write_at(&old, SystemTime::now() - Duration::from_secs(60));
        s.sync().unwrap();
        assert!(p.read().contains("#radio-2 From the app"));
        assert!(s.history("radio-2").unwrap().iter().any(|l| l.contains("set aside") && l.contains("Older, from the mission")));
    }

    #[test]
    fn a_broken_line_is_left_alone() {
        let p = Place::new();
        let s = p.open("you");
        for broken in ["- [?] #radio-2 Index errors (agent)", "- [ ] #radi-2 Index errors (agent)"] {
            p.edit("- [ ] #radio-2 Index errors (agent)", broken);
            s.sync().unwrap();
            s.sync().unwrap();
            s.change(&Change::Sized("radio-1".into(), 60)).unwrap();
            assert!(s.trouble().unwrap().contains(broken));
            assert!(p.read().contains(broken) && !p.read().contains("- [ ] #radio-2"));
            assert_eq!(s.load().glories.len(), 2, "nothing is lost");
            p.edit(broken, "- [ ] #radio-2 Index errors (agent)");
            s.sync().unwrap();
            s.change(&Change::Sized("radio-1".into(), 180)).unwrap();
            assert!(s.trouble().is_none() && s.load().glories.len() == 2);
            assert_eq!(p.read().matches("#radio-2").count(), 1);
        }
        // Nor does a mission that lost its glory, or everything, take the glory with it.
        for gone in ["", "---\nslug: radio\n---\nnothing\n"] {
            p.write(gone);
            s.sync().unwrap();
            assert_eq!((p.read().as_str(), s.load().glories.len()), (gone, 2));
        }
        fs::remove_file(p.path()).unwrap();
        s.sync().unwrap();
        assert!(s.load().missions.is_empty());
        p.write(MISSION_TEXT);
        s.sync().unwrap();
        assert_eq!(s.load().glories.len(), 2);
    }

    #[test]
    fn a_mission_still_being_written_waits() {
        let p = Place::new();
        let s = p.open("you");
        p.write_at("---\nslug: radio\n---\n## Work\n- [ ] #rad", SystemTime::now());
        assert!(!s.sync().unwrap() && s.load().glories.len() == 2);
        assert!(s.trouble().is_none());
    }

    #[test]
    fn a_write_that_slips_in_is_not_lost() {
        let p = Place::new();
        assert!(!replace(&p.path(), "something else", "new").unwrap());
        assert_eq!(p.read(), MISSION_TEXT);
        assert!(replace(&p.path(), MISSION_TEXT, "new").unwrap());
        assert_eq!(p.read(), "new");
        assert_eq!(fs::read_dir(p.0.join("missions")).unwrap().count(), 1, "no leftovers");
    }

    #[test]
    fn everyone_at_once() {
        let p = Place::new();
        drop(p.open("you"));
        std::thread::scope(|t| {
            for a in 0..4 {
                let p = &p;
                t.spawn(move || {
                    let s = p.open(&format!("agent {a}"));
                    for i in 0..15 { s.change(&add(&format!("thing {a}.{i}"))).unwrap(); }
                });
            }
            // And someone editing the mission by hand, the way an agent's edit tool does.
            t.spawn(|| for i in 0..10 {
                let s = p.read();
                fs::write(p.path(), s.replace("- here\n", &format!("- here\n- link {i}\n"))).unwrap();
                std::thread::sleep(Duration::from_millis(20));
            });
        });
        age(&p);
        let s = p.open("you");
        s.settle().unwrap();
        let (day, mission) = (s.load(), p.read());
        assert_eq!(day.glories.len(), 62);
        let numbers: BTreeSet<u32> = day.glories.iter().map(|i| i.n).collect();
        assert_eq!(numbers.len(), 62);
        assert_eq!(mission.matches("- [ ] #radio-").count(), 62);
        assert!(s.trouble().is_none());
    }

    #[test]
    fn old_finished_glories_leave_the_mission() {
        let p = Place::new();
        p.edit("- [ ] #radio-2 Index errors (agent)", "- [x] #radio-2 Index errors (agent, done 2026-01-02)");
        let s = p.open("you");
        s.change(&Change::Sized("radio-1".into(), 60)).unwrap();
        s.sync().unwrap();
        assert!(!p.read().contains("radio-2") && s.load().glories.len() == 1);
        assert!(s.steps("radio-2").is_ok(), "the database still has it");
        assert_eq!(s.change(&add("Next")).unwrap(), Some(3));
    }

    #[test]
    fn the_line_only_shortens_when_something_is_taken_back() {
        let p = Place::new();
        let s = p.open("you");
        s.change(&done("radio-2")).unwrap();
        s.change(&add("More")).unwrap();
        assert_eq!(s.load().missions[0].held, 0.5);
        s.change(&Change::Reopened("radio-2".into(), vec![])).unwrap();
        assert_eq!(s.load().missions[0].held, 0.0);
    }

    #[test]
    fn notes_from_two_places_are_both_kept() {
        let p = Place::new();
        let (a, b) = (p.open("you"), p.open("you"));
        (a.load(), b.load());
        a.change(&Change::Notes(vec!["one".into()])).unwrap();
        b.change(&Change::Notes(vec!["two".into(), "  under two".into()])).unwrap();
        assert_eq!(a.load().notes, ["two", "  under two", "one"]);
        assert!(!p.read().contains("two") && a.history("").unwrap().iter().all(|l| !l.contains("one")));
    }

    #[test]
    fn there_is_a_copy_from_each_day() {
        let p = Place::new();
        drop(p.open("you"));
        let backups = p.0.join("backups");
        fs::create_dir_all(&backups).unwrap();
        for d in 1..=20 { fs::write(backups.join(format!("glories-2026-01-{d:02}.db")), "").unwrap() }
        let s = p.open("you");
        s.change(&done("radio-1")).unwrap();
        let today = backups.join(format!("glories-{}.db", day_of(Local::now())));
        let copy = Connection::open(&today).unwrap();
        assert_eq!(copy.query_row("SELECT count(*) FROM glories WHERE done_at IS NULL", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 14);
        assert!(backups.join("glories-2026-01-20.db").exists() && !backups.join("glories-2026-01-02.db").exists());
    }

    #[test]
    fn day_start_parsing() {
        assert_eq!(parse_day_start("4:30"), Some(270));
        assert_eq!(parse_day_start("6:00"), Some(360));
        assert_eq!(parse_day_start("0:00"), Some(0));
        assert_eq!(parse_day_start("23:59"), Some(1439));
        assert_eq!(parse_day_start("25:00"), None);
        assert_eq!(parse_day_start("4:75"), None);
        assert_eq!(parse_day_start("soon"), None);
        assert_eq!(parse_day_start(""), None);
        assert_eq!(parse_day_start("4:3"), None);
    }

    #[test]
    fn day_start_from_settings() {
        let p = std::env::temp_dir().join(format!("glories-daystart-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&p).unwrap();
        assert_eq!(day_start_from(&p), 270);
        fs::write(p.join("settings"), "links: /tmp\nday starts: 6:00\n").unwrap();
        assert_eq!(day_start_from(&p), 360);
        fs::write(p.join("settings"), "day starts: 25:00\n").unwrap();
        assert_eq!(day_start_from(&p), 270);
        fs::remove_dir_all(&p).ok();
    }

    #[test]
    fn day_arithmetic_around_custom_start() {
        let at = |h: u32, m: u32| Local.with_ymd_and_hms(2026, 3, 10, h, m, 0).unwrap();
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();
        // Just before and just after a 6:00 start.
        assert_eq!(day_of_at(at(5, 59), 360), day("2026-03-09"));
        assert_eq!(day_of_at(at(6, 0), 360), day("2026-03-10"));
        assert_eq!(day_of_at(at(0, 0), 0), day("2026-03-10"));
        assert_eq!(day_of_at(at(23, 59), 0), day("2026-03-10"));
    }

    #[test]
    fn put_away_until_tomorrow() {
        let p = Place::new();
        let s = p.open("you");
        s.change(&Change::Hidden("radio".into(), true)).unwrap();
        assert!(s.load().missions[0].hidden);
        s.change(&Change::Hidden("radio".into(), false)).unwrap();
        assert!(!s.load().missions[0].hidden);
    }

    #[test]
    fn a_new_mission_gets_todays_date() {
        let p = Place::new();
        let s = p.open("you");
        let today = day_of(Local::now()).to_string();
        assert_eq!(s.load().missions[0].created.as_deref(), Some(today.as_str()));
        s.change(&done("radio-2")).unwrap();
        assert_eq!(s.load().missions[0].created.as_deref(), Some(today.as_str()));
        drop(s);
        assert_eq!(p.open("you").load().missions[0].created.as_deref(), Some(today.as_str()));
    }

    #[test]
    fn an_older_database_gets_the_earliest_history_day() {
        let p = Place::new();
        let s = p.open("you");
        let today = day_of(Local::now());
        let old = today - chrono::Days::new(5);
        s.run("INSERT INTO history (at, who, mission, n, what) VALUES (?, 'you', 1, 1, 'added')",
            [old.and_hms_opt(12, 0, 0).unwrap().and_local_timezone(Local).single().unwrap().timestamp()]).unwrap();
        drop(s);
        Connection::open(p.0.join("glories.db")).unwrap().execute_batch("ALTER TABLE missions DROP COLUMN created").unwrap();
        let s = p.open("you");
        let d = s.load();
        assert_eq!(d.missions.len(), 1);
        assert_eq!(d.missions[0].created.as_deref(), Some(old.to_string().as_str()));
        assert!(s.history("").unwrap().iter().any(|l| l.contains("added")));
    }

    #[test]
    fn an_older_database_without_history_gets_today() {
        let p = Place::new();
        let s = p.open("you");
        s.run("DELETE FROM history", []).unwrap();
        drop(s);
        Connection::open(p.0.join("glories.db")).unwrap().execute_batch("ALTER TABLE missions DROP COLUMN created").unwrap();
        let today = day_of(Local::now()).to_string();
        assert_eq!(p.open("you").load().missions[0].created.as_deref(), Some(today.as_str()));
    }

    #[test]
    fn a_mission_can_be_older_than_its_file() {
        let p = Place::new();
        let s = p.open("you");
        let moved = s.load().missions[0].moved.clone();
        assert!(s.since("radio", "2026-01-05").unwrap().starts_with("radio is from 2026-01-05, it was "));
        let now = s.load();
        assert_eq!((now.missions[0].created.as_deref(), &now.missions[0].moved), (Some("2026-01-05"), &moved));
        for bad in ["soon", "2026-13-01", "9999-01-01"] { assert!(s.since("radio", bad).is_err(), "{bad}") }
        assert!(s.since("nope", "2026-01-05").is_err());
        drop(s);
        assert_eq!(p.open("you").load().missions[0].created.as_deref(), Some("2026-01-05"));
    }

    fn keys(name: &str) -> String { key_for(name).unwrap_or_default() }
    #[test]
    fn keys_come_from_names() {
        assert_eq!(keys("Radio repairs"), "radio-repairs");
        assert_eq!(keys("  Café Música!  "), "cafe-musica");
        assert_eq!(keys("Año nuevo"), "ano-nuevo");
        assert_eq!(keys("Straße & Æther"), "strasse-aether");
        assert_eq!(keys("Hi-Fi"), "hi-fi");
        assert_eq!(keys("Radio 2"), "radio2");
        assert_eq!(keys("Radio 2 3"), "radio23");
        assert_eq!(keys("Radio 東京"), "radio");
        assert!(key_for("東京").unwrap_err().contains("--key"));
        assert!(key_for("!!!").is_err());
    }
    #[test]
    fn given_keys_are_checked() {
        for k in ["radio", "radio2", "hi-fi", "hi-fi-x", "2024"] { assert!(check_key(k).is_ok(), "{k}") }
        for k in ["", "Radio", "radio 2", "-radio", "radio-", "radio--x", "radio-2", "hi-fi-10"] { assert!(check_key(k).is_err(), "{k}") }
        assert!(check_key("radio-2").unwrap_err().contains("radio2"));
    }
    #[test]
    fn a_mission_comes_from_nothing() {
        let p = Place::new();
        fs::remove_file(p.path()).unwrap();
        let s = p.open("you");
        assert!(s.keys().unwrap().is_empty());
        s.new_mission("Radio repairs", "radio", &["dev".into(), "music".into()], "idea", Some("~/code/radio"), Some("Fixing the old set.")).unwrap();
        assert_eq!(p.read(), "---\nname: Radio repairs\nkey: radio\nstatus: idea\ntypes: [dev, music]\nrepo: ~/code/radio\n---\n## What\nFixing the old set.\n\n## Work\n");
        s.settle().unwrap();
        assert_eq!(s.keys().unwrap(), vec![("radio".into(), "idea".into(), "Radio repairs".into())]);
        assert!(s.show("radio").unwrap().starts_with("Radio repairs (idea)"));
        let n = s.change(&add("First bit")).unwrap();
        assert_eq!(n, Some(1));
        s.change(&Change::StepAdded("radio-1".into(), "Test it".into())).unwrap();
        assert!(p.read().contains("  - [ ] Test it"));
    }
    #[test]
    fn a_bare_mission_invents_nothing() {
        let p = Place::new();
        fs::remove_file(p.path()).unwrap();
        let s = p.open("you");
        s.new_mission("Radio", "radio", &[], "active", None, None).unwrap();
        assert_eq!(p.read(), "---\nname: Radio\nkey: radio\nstatus: active\n---\n## Work\n");
    }
    #[test]
    fn a_mission_is_never_overwritten() {
        let p = Place::new();
        let s = p.open("you");
        // The key is taken, open.
        assert!(s.new_mission("Radio again", "radio", &[], "active", None, None).unwrap_err().contains("already a mission called radio"));
        // Closed, and the mission still says so.
        p.edit("status: active", "status: done");
        s.settle().unwrap();
        assert!(s.new_mission("Radio again", "radio", &[], "active", None, None).unwrap_err().contains("already a mission called radio"));
        // Missing: the mission is gone but the database still has it.
        fs::remove_file(p.path()).unwrap();
        s.settle().unwrap();
        assert!(s.new_mission("Radio again", "radio", &[], "active", None, None).unwrap_err().contains("already a mission called radio"));
        // A file of that name, under another key.
        fs::write(p.0.join("missions/spare.md"), "---\nkey: other\n---\n## Work\n").unwrap();
        assert!(s.new_mission("Spare", "spare", &[], "active", None, None).unwrap_err().contains("already a mission called spare.md"));
        assert_eq!(fs::read_to_string(p.0.join("missions/spare.md")).unwrap(), "---\nkey: other\n---\n## Work\n");
    }
    #[test]
    fn two_creating_the_same_mission_at_once() {
        let p = Place::new();
        fs::remove_file(p.path()).unwrap();
        drop(p.open("you"));
        let results: Vec<Res<()>> = std::thread::scope(|t| {
            let hs: Vec<_> = (0..2).map(|a| {
                let p = &p;
                t.spawn(move || p.open(&format!("me {a}")).new_mission("Radio", "radio", &[], "active", None, None))
            }).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
        assert!(results.iter().any(|r| r.as_ref().is_err_and(|e| e.contains("already"))));
    }
    #[test]
    fn an_unknown_mission_says_how_to_make_one() {
        let p = Place::new();
        let s = p.open("you");
        let e = s.change(&Change::Added { mission: "nope".into(), text: "Thing".into(), mins: None, agent: false }).unwrap_err();
        assert!(e.contains("glories new mission"), "{e}");
    }
}
