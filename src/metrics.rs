//! `glories metrics`: what got done, what's open and how the database is, as text that Prometheus and
//! VictoriaMetrics read. Only numbers and names of missions; what glories say never leaves the database.
//!
//! It opens the database for reading only, each time anew, so it can't get in the way of glories.

use crate::trouble;
use rusqlite::{Connection, OpenFlags};
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const PORT: u16 = 9104;

type Labels<'a> = [(&'a str, String)];

struct Page(String);
impl Page {
    fn head(&mut self, name: &str, kind: &str, help: &str) { let _ = writeln!(self.0, "# HELP {name} {help}\n# TYPE {name} {kind}"); }
    fn line(&mut self, name: &str, labels: &Labels, value: f64) {
        let safe = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        let all = labels.iter().map(|(k, v)| format!("{k}=\"{}\"", safe(v))).collect::<Vec<_>>().join(",");
        let _ = if all.is_empty() { writeln!(self.0, "{name} {value}") } else { writeln!(self.0, "{name}{{{all}}} {value}") };
    }
    fn one(&mut self, name: &str, help: &str, value: f64) { self.head(name, "gauge", help); self.line(name, &[], value) }
    /// One line per row: the labels come first, the number last.
    fn rows(&mut self, db: &Connection, (name, kind, help): (&str, &str, &str), labels: &[&str], sql: &str) -> rusqlite::Result<()> {
        self.head(name, kind, help);
        let mut q = db.prepare(sql)?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let on = labels.iter().enumerate().map(|(i, l)| Ok((*l, r.get::<_, String>(i)?))).collect::<rusqlite::Result<Vec<_>>>()?;
            self.line(name, &on, r.get(labels.len())?);
        }
        Ok(())
    }
}

/// Who did it, without telling sessions apart: `claude:1a2b` is claude.
const BY: &str = "CASE WHEN instr(who, ':') > 0 THEN substr(who, 1, instr(who, ':') - 1) ELSE who END";
const OWNER: &str = "CASE WHEN agent THEN 'agent' ELSE 'you' END";

fn work(page: &mut Page, db: &Connection) -> rusqlite::Result<()> {
    page.rows(db, ("glories_changes_total", "counter", "Lines in the history: finished, added, reopened and so on."), &["mission", "what", "by"],
        &format!("SELECT coalesce(p.key, ''), h.what, {BY} AS name, count(*) FROM history h LEFT JOIN missions p ON p.id = h.mission GROUP BY 1, 2, 3"))?;
    for (name, what, help) in [
        ("glories_finished_total", "count(*)", "Glories finished. One that was reopened and finished again counts twice."),
        ("glories_finished_minutes_total", "sum(coalesce(mins, 0))", "Sizes of the finished glories, as they were when they got finished."),
    ] {
        // Lines without an owner are from an older glories, and get one the next time this one opens the database.
        page.rows(db, (name, "counter", help), &["mission", "owner", "by"],
            &format!("SELECT p.key, {OWNER}, {BY} AS name, {what} FROM history h JOIN missions p ON p.id = h.mission WHERE h.what = 'finished' AND h.agent IS NOT NULL GROUP BY 1, 2, 3"))?;
    }
    // Every mission has a line here, also with nothing open, so a finished one goes to 0 and doesn't just stop.
    // Declined glories are neither open nor finished: left out here as well as the finished counters above.
    let open = |what: &str| format!("WITH owners (agent) AS (VALUES (0), (1)) SELECT p.key, CASE WHEN o.agent THEN 'agent' ELSE 'you' END, {what} FROM missions p JOIN owners o
        LEFT JOIN glories i ON i.mission = p.id AND i.agent = o.agent AND i.done_at IS NULL AND i.declined_at IS NULL AND i.gone IS NULL WHERE NOT p.missing GROUP BY 1, 2");
    page.rows(db, ("glories_open_glories", "gauge", "Glories still open."), &["mission", "owner"], &open("count(i.id)"))?;
    page.rows(db, ("glories_open_minutes", "gauge", "Sizes of the open glories, where they have one."), &["mission", "owner"], &open("coalesce(sum(i.mins), 0)"))?;
    page.rows(db, ("glories_mission_info", "gauge", "Always 1, for joining a mission's status and types."), &["mission", "status", "types"],
        "SELECT key, status, types, 1 FROM missions WHERE NOT missing")?;
    page.rows(db, ("glories_mission_changed_timestamp_seconds", "gauge", "When something last happened on a mission."), &["mission"],
        "SELECT p.key, max(h.at) FROM history h JOIN missions p ON p.id = h.mission WHERE h.who <> 'import' GROUP BY 1")?;
    page.rows(db, ("glories_sessions", "gauge", "Agent sessions linked to a mission's glories."), &["mission", "agent"],
        "SELECT p.key, s.agent, count(DISTINCT s.id) FROM sessions s JOIN missions p ON p.id = s.mission GROUP BY 1, 2")?;
    page.rows(db, ("glories_missions_missing", "gauge", "Missions whose file is gone."), &[], "SELECT count(*) FROM missions WHERE missing")?;
    page.rows(db, ("glories_missions_unsaved", "gauge", "Missions with changes that aren't on their file yet."), &[], "SELECT count(*) FROM missions WHERE dirty AND NOT missing")
}

/// The whole page. Trouble with the database shows as `glories_up 0`; everything else is still there.
pub fn read(dir: &Path) -> String {
    crate::store::set_day_start(crate::store::day_start_from(dir));
    trouble::keep_in(dir);
    let file = dir.join("glories.db");
    let mut page = Page(String::new());
    let tried = (|| {
        let db = Connection::open_with_flags(&file, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(2))?;
        // One look for the whole page, so its numbers agree with each other.
        db.execute_batch("BEGIN")?;
        let mut work_page = Page(String::new());
        work(&mut work_page, &db)?;
        let sound: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
        Ok::<_, rusqlite::Error>((work_page.0, sound))
    })();
    let sound = match &tried {
        Ok((_, s)) if s == "ok" => true,
        Ok((_, s)) => { trouble::note("database", s); false }
        Err(e) => { trouble::note("database", &e.to_string()); false }
    };
    page.head("glories_build_info", "gauge", "Always 1, with the version of glories.");
    page.line("glories_build_info", &[("version", env!("CARGO_PKG_VERSION").into())], 1.0);
    page.one("glories_up", "Whether the database could be read.", tried.is_ok() as u8 as f64);
    page.one("glories_database_ok", "Whether SQLite finds the database sound.", sound as u8 as f64);
    let size = |f: &str| std::fs::metadata(dir.join(f)).map_or(0.0, |m| m.len() as f64);
    page.one("glories_database_bytes", "Size of the database.", size("glories.db"));
    page.one("glories_wal_bytes", "Size of what's not yet folded into the database file.", size("glories.db-wal"));
    let secs = |t: SystemTime| t.duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs() as f64);
    let backup = std::fs::read_dir(dir.join("backups")).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("glories-"))
        .filter_map(|f| f.metadata().ok()?.modified().ok()).max();
    page.one("glories_backup_timestamp_seconds", "When the latest backup was made; 0 if there's none.", backup.map_or(0.0, secs));
    page.head("glories_errors_total", "counter", "Errors in errors.jsonl.");
    for (kind, n) in trouble::count(dir) { page.line("glories_errors_total", &[("kind", kind.into())], n as f64) }
    if let Ok((work, _)) = tried { page.0 += &work }
    page.0
}

fn answer(mut to: TcpStream, dir: &Path) -> std::io::Result<()> {
    to.set_read_timeout(Some(Duration::from_secs(2)))?;
    to.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (mut asked, mut some) = (vec![], [0; 1024]);
    while !asked.windows(4).any(|w| w == b"\r\n\r\n") && asked.len() < 16 << 10 {
        match to.read(&mut some)? { 0 => break, n => asked.extend(&some[..n]) }
    }
    let asked = String::from_utf8_lossy(&asked).to_lowercase();
    // A website could point a name of its own at this address, so only the address itself will do.
    let here = asked.lines().find_map(|l| l.strip_prefix("host:")).is_some_and(|h| ["127.0.0.1", "localhost"].contains(&h.trim().split(':').next().unwrap_or("")));
    let (status, body) = match asked.split(' ').nth(1).map(|p| p.split('?').next().unwrap_or("")) {
        _ if !here => ("403 Forbidden", "only for this Mac\n".into()),
        Some("/metrics") if asked.starts_with("get ") => ("200 OK", read(dir)),
        _ => ("404 Not Found", "it's at /metrics\n".to_string()),
    };
    write!(to, "HTTP/1.1 {status}\r\nContent-Type: text/plain; version=0.0.4; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// Answer on this Mac only, until glories itself is replaced by a newer one; launchd then starts that.
pub fn serve(dir: &Path, port: u16) -> Result<String, String> {
    trouble::keep_in(dir);
    let listen = TcpListener::bind(("127.0.0.1", port)).map_err(|e| { let e = format!("port {port}: {e}"); trouble::note("metrics", &e); e })?;
    let age = || std::env::current_exe().and_then(std::fs::metadata).and_then(|m| m.modified()).ok();
    let mine = age();
    for to in listen.incoming().flatten() {
        // Someone hanging up early is their business.
        let _ = answer(to, dir);
        if age() != mine { break }
    }
    Ok(String::new())
}

// ── Always on ──────────────────────────────────────────────────────────────

fn agent(profile: &str) -> Result<(String, PathBuf), String> {
    let name = format!("glories.metrics.{profile}");
    let home = std::env::var_os("HOME").ok_or("there's no home folder")?;
    let file = PathBuf::from(home).join("Library/LaunchAgents").join(format!("{name}.plist"));
    Ok((name, file))
}
fn launchctl(args: &[&str]) -> Result<(), String> {
    let out = Command::new("/bin/launchctl").args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().into()) }
}
// SAFETY: getuid can't fail and touches nothing.
fn domain() -> String { format!("gui/{}", unsafe { libc::getuid() }) }

fn plist(name: &str, exe: &str, profile: &str, port: u16, dir: Option<&str>) -> String {
    let safe = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let env = dir.map_or(String::new(), |d| format!("\n  <key>EnvironmentVariables</key><dict><key>GLORIES_DIR</key><string>{}</string></dict>", safe(d)));
    format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Made by `glories metrics on`; `glories metrics off` takes it away. -->
<plist version="1.0"><dict>
  <key>Label</key><string>{name}</string>
  <key>ProgramArguments</key><array>
    <string>{}</string><string>{profile}</string><string>metrics</string><string>serve</string><string>{port}</string>
  </array>{env}
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>ProcessType</key><string>Background</string>
</dict></plist>
"#, safe(exe))
}

pub fn on(profile: &str, port: u16) -> Result<String, String> {
    let (name, file) = agent(profile)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let _ = launchctl(&["bootout", &format!("{}/{name}", domain())]);
    std::fs::create_dir_all(file.parent().unwrap()).and_then(|_| std::fs::write(&file, plist(&name, &exe.to_string_lossy(), profile, port, std::env::var("GLORIES_DIR").ok().as_deref())))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let file = file.to_string_lossy();
    // Right after stopping the old one, launchd may still be busy with it.
    let mut out = Ok(());
    for _ in 0..20 {
        out = launchctl(&["bootstrap", &domain(), &file]);
        if out.is_ok() { break }
        std::thread::sleep(Duration::from_millis(250));
    }
    out.map_err(|e| format!("launchd wouldn't start it: {e}"))?;
    Ok(format!("on, at http://127.0.0.1:{port}/metrics"))
}

pub fn off(profile: &str) -> Result<String, String> {
    let (name, file) = agent(profile)?;
    if !file.exists() { return Ok("it wasn't on".into()) }
    let _ = launchctl(&["bootout", &format!("{}/{name}", domain())]);
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    Ok("off".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{source::Change, store::Store};

    fn planner(name: &str) -> (PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("glories-metrics-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("missions")).unwrap();
        std::fs::write(dir.join("missions/radio.md"), "---\nname: Radio\nslug: radio\nstatus: active\ntypes: [dev, music]\n---\n## Work\n- [ ] #radio-1 Secret plan (30m)\n- [ ] #radio-2 Dead links (2h, agent)\n").unwrap();
        std::thread::sleep(Duration::from_millis(350));
        let s = Store::open(&dir, &dir.join("missions"), "claude:1a2b").unwrap();
        (dir, s)
    }

    #[test]
    fn work_is_counted_and_words_stay_private() {
        let (dir, s) = planner("work");
        let has = |l: &str| { let page = read(&dir); assert!(page.lines().any(|o| o == l), "{l}\n{page}") };
        has("glories_up 1");
        has("glories_database_ok 1");
        has("glories_open_minutes{mission=\"radio\",owner=\"agent\"} 120");
        s.change(&Change::Closed("radio-1".into(), None)).unwrap();
        has("glories_open_glories{mission=\"radio\",owner=\"you\"} 0");
        has("glories_finished_total{mission=\"radio\",owner=\"you\",by=\"claude\"} 1");
        has("glories_finished_minutes_total{mission=\"radio\",owner=\"you\",by=\"claude\"} 30");
        // Resizing or reopening it later doesn't change what was done.
        s.change(&Change::Sized("radio-1".into(), 90)).unwrap();
        s.change(&Change::Reopened("radio-1".into(), vec![])).unwrap();
        has("glories_finished_minutes_total{mission=\"radio\",owner=\"you\",by=\"claude\"} 30");
        s.change(&Change::Closed("radio-1".into(), None)).unwrap();
        has("glories_finished_minutes_total{mission=\"radio\",owner=\"you\",by=\"claude\"} 120");
        assert!(!read(&dir).contains("Secret"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_database_shows() {
        let (dir, s) = planner("broken");
        drop(s);
        for f in ["glories.db-wal", "glories.db-shm"] { let _ = std::fs::remove_file(dir.join(f)); }
        std::fs::write(dir.join("glories.db"), "this is no database, and it goes on for a while so that SQLite sees it").unwrap();
        let first = read(&dir);
        assert!(first.contains("glories_up 0\n") && first.contains("glories_database_ok 0\n"));
        // The same trouble again soon after counts once.
        assert!(read(&dir).contains("glories_errors_total{kind=\"database\"} 1\n"));
        let log = std::fs::read_to_string(dir.join("errors.jsonl")).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(log.trim()).unwrap()["kind"], "database");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unreadable_lines_are_errors_and_a_no_is_not() {
        let (dir, s) = planner("no");
        assert!(s.change(&Change::Closed("radio-9".into(), None)).is_err());
        assert!(!dir.join("errors.jsonl").exists());
        std::fs::write(dir.join("missions/tv.md"), " ").unwrap();
        std::thread::sleep(Duration::from_millis(350));
        s.sync().unwrap();
        assert!(read(&dir).contains("glories_errors_total{kind=\"mission\"} 1\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_this_mac_gets_an_answer() {
        let (dir, _s) = planner("http");
        let listen = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = listen.local_addr().unwrap();
        let ask = |head: &str| {
            let mut c = TcpStream::connect(at).unwrap();
            c.write_all(head.as_bytes()).unwrap();
            answer(listen.accept().unwrap().0, &dir).unwrap();
            let mut out = String::new();
            c.read_to_string(&mut out).unwrap();
            out
        };
        let good = ask("GET /metrics HTTP/1.1\r\nHost: 127.0.0.1:9104\r\n\r\n");
        assert!(good.starts_with("HTTP/1.1 200") && good.contains("glories_up 1"));
        assert!(ask("GET /metrics HTTP/1.1\r\nHost: evil.example\r\n\r\n").starts_with("HTTP/1.1 403"));
        assert!(ask("GET / HTTP/1.1\r\nHost: localhost\r\n\r\n").starts_with("HTTP/1.1 404"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_agent_file_is_sound() {
        let text = plist("glories.metrics.home", "/a & b/glories", "home", 9104, Some("/tmp/x"));
        assert!(text.contains("/a &amp; b/glories") && text.contains("<string>9104</string>") && text.contains("GLORIES_DIR"));
    }
}
