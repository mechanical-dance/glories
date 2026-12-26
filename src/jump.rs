//! From a card back to the work itself: the last agent session, or the repo, in a new Zellij tab.
//!
//! The card says where: `repo: ~/code/radio` and `sessions: [claude:ID, omp:ID]`. If those lines live in another folder of
//! notes with the same file names, a `links: FOLDER` line in the settings says which.

use crate::card::{field, front};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

/// Where a project's work is.
#[derive(Default, Debug, PartialEq)]
struct Links { repo: Option<PathBuf>, sessions: Vec<(String, String)> }

/// A session on disk: which agent, its id, its file, and when it was last written.
#[derive(Clone, Debug, PartialEq)]
struct Session { agent: &'static str, id: String, file: PathBuf, at: SystemTime }

fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default() }
fn full(home: &Path, s: &str) -> PathBuf { s.strip_prefix("~/").map_or_else(|| PathBuf::from(s), |rest| home.join(rest)) }

/// Open the project's repo in your editor.
pub fn repo(dir: &Path, key: &str) -> Result<String, String> {
    let repo = links(&home(), dir, key).repo.ok_or("This card doesn't say where its repo is. A `repo: ~/path` line at its top will do.")?;
    if !repo.is_dir() { return Err(format!("There's no folder at {}.", repo.display())) }
    let editor = ["VISUAL", "EDITOR"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.trim().is_empty())).ok_or("Set EDITOR first, so glories knows what to open it with.")?;
    let mut words: Vec<&str> = editor.split_whitespace().collect();
    words.push(".");
    tab(&repo, &words)?;
    Ok("The repo is open in a new tab.".into())
}

/// Pick the project's last session up again, unless it's still open somewhere.
pub fn resume(dir: &Path, key: &str) -> Result<String, String> {
    let home = home();
    let last = last(&home, &links(&home, dir, key)).ok_or("There's no session to pick up for this one yet.")?;
    if open(&home, &last) { return Err("Its last session is still open somewhere, so it's not opened twice.".into()) }
    let at = started_in(&last.file).filter(|d| d.is_dir()).ok_or("The folder its last session worked in is gone.")?;
    tab(&at, &[last.agent, "--resume", &last.id])?;
    Ok("Your last session is open in a new tab.".into())
}

/// What the project's card says, and then what the notes with the same file name add.
fn links(home: &Path, dir: &Path, key: &str) -> Links {
    let mut out = Links::default();
    let Some((name, text)) = std::fs::read_dir(dir.join("cards")).ok().into_iter().flatten().flatten().find_map(|e| {
        let name = e.file_name().into_string().ok().filter(|n| n.ends_with(".md"))?;
        let text = std::fs::read_to_string(e.path()).ok()?;
        let own = head(&text, "key").or_else(|| head(&text, "slug")).unwrap_or_else(|| name.trim_end_matches(".md").into());
        (own == key).then_some((name, text))
    }) else { return out };
    let more = std::fs::read_to_string(dir.join("settings")).ok()
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("links:")).map(|l| full(home, l.trim()).join(&name)))
        .and_then(|f| std::fs::read_to_string(f).ok());
    for text in [Some(text), more].into_iter().flatten() {
        if out.repo.is_none() { out.repo = head(&text, "repo").and_then(|r| place(home, &r)) }
        let list = head(&text, "sessions").unwrap_or_default();
        out.sessions.extend(list.trim_matches(['[', ']']).split(',').filter_map(|s| s.trim().trim_matches('"').split_once(':')).map(|(a, id)| (a.trim().into(), id.trim().into())));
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

/// The newest of the sessions on the card and those started by hand in the repo.
fn last(home: &Path, links: &Links) -> Option<Session> {
    let claude = home.join(".claude/projects");
    let omp = home.join(".omp/agent/sessions");
    let mut all: Vec<Session> = vec![];
    for dir in folders(&claude) { all.extend(files(&dir, "claude").into_iter().filter(|s| links.sessions.iter().any(|(a, id)| a == "claude" && *id == s.id))) }
    for dir in folders(&omp) { all.extend(files(&dir, "omp").into_iter().filter(|s| links.sessions.iter().any(|(a, id)| a == "omp" && *id == s.id))) }
    if let Some(repo) = &links.repo {
        let name = |p: &Path| p.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
        all.extend(files(&claude.join(name(repo)), "claude").into_iter().filter(|s| by_hand(&s.file)));
        if let Ok(rest) = repo.strip_prefix(home) { all.extend(files(&omp.join(format!("-{}", name(rest))), "omp")) }
    }
    all.into_iter().max_by_key(|s| s.at)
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
fn start(file: &Path) -> impl Iterator<Item = serde_json::Value> {
    use std::io::BufRead;
    std::fs::File::open(file).into_iter().flat_map(|f| std::io::BufReader::new(f).lines().take(80).map_while(Result::ok)).filter_map(|l| serde_json::from_str(&l).ok())
}
fn started_in(file: &Path) -> Option<PathBuf> { start(file).find_map(|l| l["cwd"].as_str().map(PathBuf::from)) }
/// Not a background worker or a script.
fn by_hand(file: &Path) -> bool {
    start(file).find(|l| l["type"] == "user").is_some_and(|l| l["sessionKind"] != "bg" && l["entrypoint"].as_str().is_none_or(|e| e == "cli"))
}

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
    fn a_card_leads_back_to_its_last_session() {
        let h = std::env::temp_dir().join(format!("glories-jump-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        let dir = h.join("planner");
        std::fs::create_dir_all(h.join("code/my.radio")).unwrap();
        put(dir.join("cards/kitchen.md"), "---\nkey: radio\n---\n", 0);
        put(dir.join("cards/other.md"), "---\nslug: other\nrepo: none\n---\n", 0);
        put(dir.join("settings"), "links: ~/notes\n", 0);
        put(h.join("notes/kitchen.md"), "---\nrepo: ~/code/my.radio (the new one)\nsessions: [omp:aa-1, claude:bb-2, claude:gone]\n---\n", 0);
        let l = links(&h, &dir, "radio");
        assert_eq!(l, Links { repo: Some(h.join("code/my.radio")), sessions: vec![("omp".into(), "aa-1".into()), ("claude".into(), "bb-2".into()), ("claude".into(), "gone".into())] });
        assert_eq!((links(&h, &dir, "other"), last(&h, &Links::default())), (Links::default(), None));

        let newest = || last(&h, &l).map(|s| (s.agent, s.id));
        assert_eq!(newest(), None);
        put(h.join(".claude/projects/-elsewhere/bb-2.jsonl"), "{\"type\":\"title\"}\n{\"type\":\"user\",\"cwd\":\"/elsewhere\"}\n", 90);
        assert_eq!(newest(), Some(("claude", "bb-2".into())));
        put(h.join(".omp/agent/sessions/-x/2026-01-01T00-00-00_aa-1.jsonl"), "{\"type\":\"session\",\"cwd\":\"/x\"}\n", 60);
        assert_eq!(newest(), Some(("omp", "aa-1".into())));
        assert_eq!(started_in(&last(&h, &l).unwrap().file), Some("/x".into()));

        // Sessions in the repo count without being on the card, but not the workers.
        let repo = h.join("code/my.radio").to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>();
        put(h.join(".claude/projects").join(&repo).join("worker.jsonl"), "{\"type\":\"user\",\"sessionKind\":\"bg\",\"entrypoint\":\"cli\"}\n", 5);
        put(h.join(".claude/projects").join(&repo).join("script.jsonl"), "{\"type\":\"user\",\"entrypoint\":\"sdk-cli\"}\n", 5);
        assert_eq!(newest(), Some(("omp", "aa-1".into())));
        put(h.join(".claude/projects").join(&repo).join("mine.jsonl"), "{\"type\":\"user\",\"entrypoint\":\"cli\"}\n", 10);
        assert_eq!(newest(), Some(("claude", "mine".into())));

        // Still running, and not running anymore.
        let s = last(&h, &l).unwrap();
        assert!(!open(&h, &s));
        put(h.join(".claude/sessions/1.json"), &format!("{{\"sessionId\":\"mine\",\"pid\":{}}}", std::process::id()), 0);
        assert!(open(&h, &s));
        put(h.join(".claude/sessions/1.json"), "{\"sessionId\":\"mine\",\"pid\":99999999}", 0);
        assert!(!open(&h, &s));
        std::fs::remove_dir_all(&h).unwrap();
    }
}
