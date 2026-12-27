//! From a mission to the work itself: an agent session, new or old, or the repo, in a new Zellij tab.
//!
//! glories remembers which session worked on which glory (`glories on`). The mission says the rest: `repo: ~/code/radio`
//! and `agent: omp`. If those lines live in another folder of
//! notes with the same file names, a `links: FOLDER` line in the settings says which.

use crate::mission::{field, front};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// Where a mission's work is, and which agent starts on it.
#[derive(Default, Debug, PartialEq)]
struct Links { repo: Option<PathBuf>, agent: Option<String>, notes: Option<PathBuf> }

/// A session on disk: which agent, its id, its file, and when it was last written.
#[derive(Clone, Debug, PartialEq)]
struct Session { agent: &'static str, id: String, at: SystemTime, file: PathBuf }

/// A session of a mission as glories remembers it: the glory (0 for the mission as a whole), the agent and the id.
pub type Known = (u32, String, String);

fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default() }
fn full(home: &Path, s: &str) -> PathBuf { s.strip_prefix("~/").map_or_else(|| PathBuf::from(s), |rest| home.join(rest)) }

/// Open the mission's repo in your editor.
pub fn repo(dir: &Path, key: &str) -> Result<String, String> {
    let repo = links(&home(), dir, key).repo.ok_or("This mission doesn't say where its repo is. A `repo: ~/path` line at its top will do.")?;
    if !repo.is_dir() { return Err(format!("There's no folder at {}.", repo.display())) }
    let editor = ["VISUAL", "EDITOR"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.trim().is_empty())).ok_or("Set EDITOR first, so glories knows what to open it with.")?;
    let mut words: Vec<&str> = editor.split_whitespace().collect();
    words.push(".");
    tab(&repo, &words)?;
    Ok("The repo is open in a new tab.".into())
}

/// Pick up the last of these sessions, unless it's still open somewhere.
pub fn resume(known: &[Known]) -> Result<String, String> {
    let home = home();
    if known.is_empty() { return Err("No session on this yet. n starts one.".into()) }
    let s = last(on_disk(&home), known).ok_or("Its session isn't saved yet, or it's gone by now.")?;
    if open(&home, &s) { return Err("Its session is still open somewhere, so it's not opened twice.".into()) }
    let at = started_in(&s.file).filter(|d| d.is_dir()).ok_or("The folder its session worked in is gone.")?;
    tab(&at, &[s.agent, "--resume", &s.id])?;
    Ok("Your session is open in a new tab.".into())
}
fn last(all: Vec<Session>, known: &[Known]) -> Option<Session> {
    all.into_iter().filter(|s| known.iter().any(|(_, a, id)| a == s.agent && *id == s.id)).max_by_key(|s| s.at)
}

/// What a new session is for: `name` like `radio-1 Design a dial`, the goal, and the mission's file as it is now.
pub struct Job { pub key: String, pub glory: String, pub name: String, pub goal: String }

/// Which agent a mission starts with, and a new id for its session. An `agent:` line on the mission says so, or one in the settings.
pub fn plan(dir: &Path, key: &str) -> Result<(String, String), String> {
    let agent = links(&home(), dir, key).agent.or_else(|| setting(dir, "agent:")).unwrap_or("claude".into());
    let name = agent.split_whitespace().next().unwrap_or("").to_string();
    if !["claude", "omp"].contains(&name.as_str()) { return Err(format!("glories can start claude or omp, not {name}.")) }
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b)).map_err(|e| e.to_string())?;
    (b[6], b[8]) = (b[6] & 0x0f | 0x40, b[8] & 0x3f | 0x80);
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    Ok((agent, [&hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]].join("-")))
}
/// Start it, with the glory as its goal and the mission file to go by.
pub fn start(dir: &Path, job: &Job, agent: &str, id: &str) -> Result<String, String> {
    let home = home();
    let links = links(&home, dir, &job.key);
    // Without a repo yet, the folder with the mission's notes will do.
    let at = links.repo.clone().or_else(|| links.notes.as_ref()?.parent().map(PathBuf::from)).filter(|d| d.is_dir()).ok_or("This mission doesn't say where its repo is. A `repo: ~/path` line at its top will do.")?;
    let words = command(agent, id, job, &brief(dir, &links, job));
    tab(&at, &words.iter().map(String::as_str).collect::<Vec<_>>())?;
    Ok("It's started in a new tab.".into())
}
fn command(agent: &str, id: &str, job: &Job, brief: &str) -> Vec<String> {
    let mut words: Vec<String> = agent.split_whitespace().map(String::from).collect();
    let omp = words[0] == "omp";
    words.push(format!("--session-id={id}"));
    words.push(format!("--append-system-prompt={brief}"));
    if omp { words.push(format!("--goal={}", job.goal)) } else { words.extend([format!("--name={}", job.name), format!("/goal {}", job.goal)]) }
    words
}
fn brief(dir: &Path, links: &Links, job: &Job) -> String {
    let mission = mission_file(dir, &job.key).map(|c| c.1).unwrap_or_default();
    let notes = links.notes.as_ref().and_then(|f| Some(format!("\nMore about the mission, from {}:\n\n{}\n", f.display(), std::fs::read_to_string(f).ok()?))).unwrap_or_default();
    format!("The user started this session from glories, their planner, to work on #{glory}. The mission's file:\n\n{mission}\n{notes}\n\
        Stay with #{glory}. If you move on to another glory, run `glories on GLORY`, so this session is found under it. When something is finished and checked, \
        run `glories done GLORY`, or `glories done GLORY STEP` for one step. Leave a glory open if the user still has to do or check something.\n", glory = job.glory)
}

/// Days until each glory's newest session is deleted. Claude Code does that after a while; omp keeps its sessions.
pub fn ending(known: &[(String, Known)]) -> Vec<(String, u32, i64)> {
    if known.is_empty() { return vec![] }
    let home = home();
    let keep = keep(&home);
    let all = on_disk(&home);
    let mut out: Vec<(String, u32, i64)> = vec![];
    let mut newest: std::collections::HashMap<(&str, u32), &Session> = Default::default();
    for (key, (n, agent, id)) in known {
        let Some(s) = all.iter().find(|s| s.agent == agent && s.id == *id) else { continue };
        let best = newest.entry((key, *n)).or_insert(s);
        if s.at > best.at { *best = s }
    }
    for ((key, n), s) in newest { if let Some(d) = s.days(keep) { out.push((key.into(), n, d)) } }
    out
}
/// How many days Claude Code keeps a session after its last use.
fn keep(home: &Path) -> i64 {
    std::fs::read_to_string(home.join(".claude/settings.json")).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()).and_then(|v| v["cleanupPeriodDays"].as_i64()).unwrap_or(30)
}
impl Session {
    fn days(&self, keep: i64) -> Option<i64> {
        (self.agent == "claude").then(|| (keep - self.at.elapsed().map_or(0, |e| (e.as_secs() / 86400) as i64)).max(0))
    }
}

/// A mission's file: its name and text.
fn mission_file(dir: &Path, key: &str) -> Option<(String, String)> {
    std::fs::read_dir(dir.join("cards")).ok()?.flatten().find_map(|e| {
        let name = e.file_name().into_string().ok().filter(|n| n.ends_with(".md"))?;
        let text = std::fs::read_to_string(e.path()).ok()?;
        let own = head(&text, "key").or_else(|| head(&text, "slug")).unwrap_or_else(|| name.trim_end_matches(".md").into());
        (own == key).then_some((name, text))
    })
}
fn setting(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join("settings")).ok()?.lines().find_map(|l| l.strip_prefix(name)).map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
}
/// What the mission's file says, and then what the notes with the same file name add.
fn links(home: &Path, dir: &Path, key: &str) -> Links {
    let mut out = Links::default();
    let Some((name, text)) = mission_file(dir, key) else { return out };
    out.notes = setting(dir, "links:").map(|l| full(home, &l).join(&name)).filter(|f| f.is_file());
    let more = out.notes.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
    for text in [Some(text), more].into_iter().flatten() {
        if out.repo.is_none() { out.repo = head(&text, "repo").and_then(|r| place(home, &r)) }
        if out.agent.is_none() { out.agent = head(&text, "agent") }
    }
    out
}
fn head(text: &str, name: &str) -> Option<String> {
    let lines: Vec<String> = text.lines().map(String::from).collect();
    front(&lines)?;
    field(&lines, name).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}
/// A path, perhaps with a remark after it.
fn place(home: &Path, s: &str) -> Option<PathBuf> {
    if !s.starts_with(['~', '/']) { return None }
    let whole = full(home, s);
    Some(if whole.is_dir() { whole } else { full(home, s.split([' ', ',']).next()?) })
}

fn on_disk(home: &Path) -> Vec<Session> {
    let all = |dir: &str, agent| folders(&home.join(dir)).into_iter().flat_map(move |d| files(&d, agent)).collect::<Vec<_>>();
    let mut out = all(".claude/projects", "claude");
    out.extend(all(".omp/agent/sessions", "omp"));
    out
}
fn folders(dir: &Path) -> Vec<PathBuf> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect() }
/// Claude Code names a file after its session; omp puts the time and `_` in front.
fn files(dir: &Path, agent: &'static str) -> Vec<Session> {
    std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let file = e.path();
        let name = file.file_name()?.to_str()?.strip_suffix(".jsonl")?;
        let id = if agent == "omp" { name.rsplit_once('_')?.1 } else { name }.to_string();
        Some(Session { agent, id, at: e.metadata().ok()?.modified().ok()?, file })
    }).collect()
}

/// The first lines of a session, as far as they can be read.
fn opening(file: &Path) -> impl Iterator<Item = serde_json::Value> {
    use std::io::BufRead;
    std::fs::File::open(file).into_iter().flat_map(|f| std::io::BufReader::new(f).lines().take(80).map_while(Result::ok)).filter_map(|l| serde_json::from_str(&l).ok())
}
fn started_in(file: &Path) -> Option<PathBuf> { opening(file).find_map(|l| l["cwd"].as_str().map(PathBuf::from)) }
/// Claude Code lists what's running; omp keeps its file open.
fn open(home: &Path, s: &Session) -> bool {
    if s.agent == "omp" {
        return Command::new("/usr/sbin/lsof").arg("-t").arg("--").arg(&s.file).stdin(Stdio::null()).output().is_ok_and(|o| !o.stdout.is_empty());
    }
    std::fs::read_dir(home.join(".claude/sessions")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).any(|e| {
        let Some(l) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return false };
        // Signal 0 only asks whether the process is there.
        l["sessionId"] == s.id.as_str() && l["pid"].as_i64().and_then(|p| i32::try_from(p).ok()).is_some_and(|p| p > 0 && unsafe { libc::kill(p, 0) } == 0)
    })
}

/// A new Zellij tab that goes away with its program, but stays to show what went wrong.
fn tab(at: &Path, words: &[&str]) -> Result<(), String> {
    if std::env::var_os("ZELLIJ").is_none() { return Err("That opens in a new Zellij tab, and glories isn't running in Zellij.".into()) }
    let program = Path::new(words[0]).file_name().and_then(|n| n.to_str()).unwrap_or(words[0]);
    // Zellij may have been started with another PATH, so give it the whole path.
    let whole = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|d| d.join(words[0])).find(|p| p.is_file())
        .ok_or_else(|| format!("There's no program called {}.", words[0]))?;
    let name = format!("{program}|{}", at.file_name().and_then(|n| n.to_str()).unwrap_or("~"));
    let out = Command::new("zellij").args(["action", "new-tab", "--close-on-exit", "--name", &name, "--cwd"]).arg(at)
        .args(["--", "/bin/sh", "-c", "\"$0\" \"$@\" || { printf '\\nIt stopped with an error. Enter closes this tab. '; read -r _; }"]).arg(whole).args(&words[1..])
        .stdin(Stdio::null()).output().map_err(|e| format!("Zellij didn't answer: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("Zellij said no: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("no reason given"))) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn put(file: PathBuf, text: &str, age: u64) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    }

    #[test]
    fn a_mission_leads_back_to_its_last_session() {
        let h = std::env::temp_dir().join(format!("glories-jump-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        let dir = h.join("planner");
        std::fs::create_dir_all(h.join("code/my.radio")).unwrap();
        put(dir.join("cards/kitchen.md"), "---\nkey: radio\n---\n", 0);
        put(dir.join("cards/other.md"), "---\nslug: other\nrepo: none\n---\n", 0);
        put(dir.join("settings"), "links: ~/notes\n", 0);
        put(h.join("notes/kitchen.md"), "---\nrepo: ~/code/my.radio (the new one)\nagent: omp --model x\nsessions: [omp:aa-1, claude:bb-2, claude:gone]\n---\n", 0);
        let l = links(&h, &dir, "radio");
        assert_eq!(l, Links { repo: Some(h.join("code/my.radio")), agent: Some("omp --model x".into()), notes: Some(h.join("notes/kitchen.md")) });
        assert_eq!(links(&h, &dir, "other").repo, None);

        // The last one that worked on it, and never one that didn't.
        put(h.join(".claude/projects/-elsewhere/bb-2.jsonl"), "{\"type\":\"title\"}\n{\"type\":\"user\",\"cwd\":\"/elsewhere\"}\n", 90);
        put(h.join(".omp/agent/sessions/-x/2026-01-01T00-00-00_aa-1.jsonl"), "{\"type\":\"session\",\"cwd\":\"/x\"}\n", 60);
        put(h.join(".claude/projects/-elsewhere/stray.jsonl"), "{\"type\":\"user\",\"cwd\":\"/elsewhere\"}\n", 1);
        let of = |known: &[(&str, &str)]| last(on_disk(&h), &known.iter().map(|(a, i)| (1, a.to_string(), i.to_string())).collect::<Vec<_>>());
        assert_eq!((of(&[]), of(&[("claude", "gone")])), (None, None));
        assert_eq!(of(&[("claude", "bb-2"), ("omp", "aa-1"), ("claude", "gone")]).map(|s| (s.agent, s.id, started_in(&s.file))), Some(("omp", "aa-1".into(), Some("/x".into()))));
        let mut s = of(&[("claude", "bb-2")]).unwrap();
        assert_eq!((s.id.as_str(), of(&[("omp", "aa-1")]).unwrap().days(30)), ("bb-2", None));

        // A session lasts 30 days, unless Claude Code is told otherwise.
        assert_eq!(s.days(keep(&h)), Some(30));
        put(h.join(".claude/settings.json"), "{\"cleanupPeriodDays\": 7}", 0);
        s.at = SystemTime::now() - Duration::from_secs(5 * 86400 + 60);
        assert_eq!(s.days(keep(&h)), Some(2));

        // Starting: the glory is the goal, and the mission file and the notes come along.
        let job = Job { key: "radio".into(), glory: "radio-1".into(), name: "radio-1 Turn".into(), goal: "Turn \"it\"".into() };
        let text = brief(&dir, &l, &job);
        assert!(text.contains("key: radio") && text.contains("(the new one)") && text.contains("#radio-1"));
        assert_eq!(command("omp --model x", "id", &job, "B"), ["omp", "--model", "x", "--session-id=id", "--append-system-prompt=B", "--goal=Turn \"it\""]);
        assert_eq!(command("claude", "id", &job, "B"), ["claude", "--session-id=id", "--append-system-prompt=B", "--name=radio-1 Turn", "/goal Turn \"it\""]);

        // Still running, and not running anymore.
        assert!(!open(&h, &s));
        put(h.join(".claude/sessions/1.json"), &format!("{{\"sessionId\":\"bb-2\",\"pid\":{}}}", std::process::id()), 0);
        assert!(open(&h, &s));
        put(h.join(".claude/sessions/1.json"), "{\"sessionId\":\"bb-2\",\"pid\":99999999}", 0);
        assert!(!open(&h, &s));
        std::fs::remove_dir_all(&h).unwrap();
    }
}
