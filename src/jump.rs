//! From a mission to the work itself: an agent session, new or old, or the repo, in a new Zellij tab.
//!
//! glories remembers which session worked on which glory (`glories on`). The mission says the rest: `repo: ~/code/radio`
//! and `agent: omp`. If those lines live in another folder of
//! notes with the same file names, a `links: FOLDER` line in the settings says which.

use crate::mission::{field, front};
use chrono::{Local, TimeZone};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// Where a mission's work is, and which agent starts on it.
#[derive(Default, Debug, PartialEq)]
struct Links { repo: Option<PathBuf>, agent: Option<String>, notes: Option<PathBuf> }

/// A session on disk: which agent, its id, its file, and when it was last written.
#[derive(Clone, Debug, PartialEq)]
struct Session { agent: &'static str, id: String, at: SystemTime, file: PathBuf }

/// A session of a mission as glories remembers it: the glory (0 for the mission as a whole), its step by text (none
/// for the glory itself), the agent and the id.
pub type Known = (u32, Option<String>, String, String);

fn home() -> PathBuf { std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default() }
fn full(home: &Path, s: &str) -> PathBuf { s.strip_prefix("~/").map_or_else(|| PathBuf::from(s), |rest| home.join(rest)) }

/// Open the mission's repo in your editor.
pub fn repo(dir: &Path, key: &str) -> Result<String, String> {
    let (repo, editor) = workplace(dir, key)?;
    let mut words: Vec<&str> = editor.split_whitespace().collect();
    words.push(".");
    let pane = tab(&repo)?;
    run(&pane, &words)?;
    Ok("The repo is open in a new tab.".into())
}

/// The session that goes in ph's chat (F5): a saved one to go on with, or a new one under this id.
pub enum Chat { Resume(String), Start(String) }

/// Whether your editor is ph, which has a chat to put a session in.
pub fn in_ph() -> bool {
    editor().is_some_and(|e| e.split_whitespace().next().and_then(|w| Path::new(w).file_name()).is_some_and(|n| n == "ph"))
}
/// The newest of these omp sessions that's on disk. ph's chat runs omp, so no other agent's will do.
pub fn saved(known: &[Known]) -> Option<String> {
    let omp: Vec<Known> = known.iter().filter(|k| k.2 == "omp").cloned().collect();
    if omp.is_empty() { return None }
    last(on_disk(&home()), &omp).map(|s| s.id)
}
/// Open the repo in ph with its chat on a session, and the handoff waiting in the input box. `PH_OMP_ARGS` is what
/// tells ph to open the chat, and what to start omp with.
pub fn chat(dir: &Path, job: &Job, chat: &Chat, history: &[String]) -> Result<String, String> {
    let home = home();
    let (repo, editor) = workplace(dir, &job.key)?;
    let notes = links(&home, dir, &job.key).notes;
    let (id, args, since) = match chat {
        Chat::Start(id) => (id, format!("--session-id={id}"), None),
        Chat::Resume(id) => {
            let s = on_disk(&home).into_iter().find(|s| s.agent == "omp" && s.id == *id).ok_or("That session is gone by now.")?;
            if open(&home, &s) {
                self::repo(dir, &job.key)?;
                return Ok("The repo is open in a new tab. Its session is still open somewhere, so it's not opened twice.".into())
            }
            let since: Vec<String> = history.iter().filter(|l| l.as_str() > s.stamp().as_str()).cloned().collect();
            (id, format!("--resume {id}"), Some(since))
        }
    };
    let args = format!("PH_OMP_ARGS={args}");
    let mut words = vec!["env", args.as_str()];
    words.extend(editor.split_whitespace());
    words.push(".");
    let pane = tab(&repo)?;
    run(&pane, &words)?;
    Ok(fill(&pane, id, &message(job, notes.as_deref(), since.as_deref()), "The repo is open, and its session is in ph's chat."))
}
fn editor() -> Option<String> { ["VISUAL", "EDITOR"].iter().find_map(|v| std::env::var(v).ok().filter(|s| !s.trim().is_empty())) }
/// The mission's repo and what to open it with.
fn workplace(dir: &Path, key: &str) -> Result<(PathBuf, String), String> {
    let repo = links(&home(), dir, key).repo.ok_or("This mission doesn't say where its repo is. A `repo: ~/path` line at its top will do.")?;
    if !repo.is_dir() { return Err(format!("There's no folder at {}.", repo.display())) }
    Ok((repo, editor().ok_or("Set EDITOR first, so glories knows what to open it with.")?))
}

/// Pick up the last of these sessions, unless it's still open somewhere. `history` is the whole mission's history,
/// oldest first (`Store::history`), so the prefilled message can say what changed since this session last ran.
///
/// Opens in the mission's own repo, so a session started in the hub folder or `~/tmp`, or in a worktree that's
/// since been removed, still lands somewhere real. Claude Code doesn't mind: it works in whatever folder it's
/// launched from — though a folder it's never seen needs a one-time trust prompt first, same risk `start` already
/// takes. omp minds a lot: on
/// `--resume` it goes back to the folder saved in the session no matter where its tab is, UNLESS that folder is
/// gone, where it instead asks (reading single keys like its own input box, so `listening` alone can't tell them
/// apart — `wait` watches for its wording) to move the session into the folder it's launched from, and `wait`
/// answers yes. So for omp, the mission's repo only takes over once the session's own folder is actually gone;
/// while that folder is still there, omp keeps working in it, repo or no repo.
pub fn resume(dir: &Path, known: &[Known], job: &Job, history: &[String]) -> Result<String, String> {
    let home = home();
    if known.is_empty() { return Err("No session on this yet. n starts one.".into()) }
    let s = last(on_disk(&home), known).ok_or("Its session isn't saved yet, or it's gone by now.")?;
    if open(&home, &s) { return Err("Its session is still open somewhere, so it's not opened twice.".into()) }
    let l = links(&home, dir, &job.key);
    let at = landing(l.repo.as_deref(), started_in(&s.file).as_deref()).ok_or("The folder its session worked in is gone.")?;
    let since: Vec<String> = history.iter().filter(|l| l.as_str() > s.stamp().as_str()).cloned().collect();
    let pane = tab(&at)?;
    run(&pane, &[s.agent, "--resume", &s.id])?;
    Ok(fill(&pane, &s.id, &message(job, l.notes.as_deref(), Some(&since)), "Your session is open in a new tab."))
}
/// Where to resume: the mission's repo if it's there, else where the session itself worked, if that's still there.
fn landing(repo: Option<&Path>, started: Option<&Path>) -> Option<PathBuf> {
    repo.filter(|d| d.is_dir()).or(started.filter(|d| d.is_dir())).map(PathBuf::from)
}
/// Put the prompt in once the agent is ready for it. The session is open either way, so without it that's no failure.
fn fill(pane: &str, id: &str, text: &str, said: &str) -> String {
    match wait(pane, id, Duration::from_secs(20)).and_then(|_| offer(pane, text)) { Ok(()) => said.into(), Err(e) => e }
}
fn last(all: Vec<Session>, known: &[Known]) -> Option<Session> {
    all.into_iter().filter(|s| known.iter().any(|(_, _, a, id)| a == s.agent && *id == s.id)).max_by_key(|s| s.at)
}

/// A glory a session is on: its reference (`radio-1`), its own number, its text and detail, and its steps.
#[derive(Clone, Debug)]
pub struct Glory { pub id: String, pub n: u32, pub text: String, pub detail: Vec<String>, pub steps: Vec<(String, bool)> }

/// What a session is for: the mission (name and what it's for), the glory it's on (or none for the mission as a whole),
/// its step if only one is picked, and the mission's open glories, so the agent has something to go by.
#[derive(Clone, Debug)]
pub struct Job { pub key: String, pub mission: String, pub about: String, pub name: String, pub glory: Option<Glory>, pub open: Vec<Glory>, pub step: Option<String> }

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
/// Start it, opening in its input box, editable and not sent, so a model and other settings can still be chosen.
pub fn start(dir: &Path, job: &Job, agent: &str, id: &str) -> Result<String, String> {
    let home = home();
    let links = links(&home, dir, &job.key);
    // Without a repo yet, the folder with the mission's notes will do.
    let at = links.repo.clone().or_else(|| links.notes.as_ref()?.parent().map(PathBuf::from)).filter(|d| d.is_dir()).ok_or("This mission doesn't say where its repo is. A `repo: ~/path` line at its top will do.")?;
    let pane = tab(&at)?;
    run(&pane, &command(agent, id, job).iter().map(String::as_str).collect::<Vec<_>>())?;
    Ok(fill(&pane, id, &message(job, links.notes.as_deref(), None), "It's open in a new tab. The prompt is yours to send."))
}
/// `--session-id` alone is enough for glories to find the session again later; no goal mode, no appended system
/// prompt, so the model and the rest of the settings are still the agent's own to choose before anything runs.
fn command(agent: &str, id: &str, job: &Job) -> Vec<String> {
    let mut words: Vec<String> = agent.split_whitespace().map(String::from).collect();
    let omp = words[0] == "omp";
    words.push(format!("--session-id={id}"));
    if !omp { words.push(format!("--name={}", job.name)) } // omp names its own sessions.
    words
}
/// The prompt a session opens with, or opens with again on resume, with `since` added at the top for what changed.
fn message(job: &Job, notes: Option<&Path>, since: Option<&[String]>) -> String {
    let mut out = String::new();
    if let Some(lines) = since {
        out += "Picking this session back up. Since it last ran:\n";
        if lines.is_empty() { out += "- nothing yet\n" } else { for l in lines { out += &format!("- {l}\n") } }
        out += "\n";
    }
    if job.about.trim().is_empty() {
        out += &format!("Mission: {}\n", job.mission);
    } else {
        out += &format!("Mission: {} — {}\n", job.mission, job.about);
    }
    if job.glory.is_none() && !job.open.is_empty() {
        out += "Open glories:\n";
        for g in &job.open { out += &format!("- {} {}\n", g.id, g.text) }
    }
    match &job.glory {
        Some(g) => {
            out += &format!("Glory #{}: {}\n", g.id, g.text);
            for d in &g.detail { out += &format!("{d}\n") }
            if !g.steps.is_empty() {
                out += "Steps:\n";
                for (t, done) in &g.steps { out += &format!("- [{}] {t}\n", if *done { 'x' } else { ' ' }) }
            }
            let next = job.step.as_deref().or_else(|| g.steps.iter().find(|(_, done)| !done).map(|(t, _)| t.as_str()));
            out += &format!("Next: {}\n", next.unwrap_or("the glory itself; no open steps are left"));
        }
        None => out += "No single glory is picked; this session is on the mission as a whole.\n",
    }
    out += &format!("Notes: {}\n", notes.map(|p| p.display().to_string()).unwrap_or_else(|| "none".into()));
    out += "Finished means it's done and checked, or only the user's part is left and they know what that is.\n";
    match &job.glory {
        Some(g) => out += &format!("Run `glories done {}`, or `glories done {} STEP` for one step, once that's so. If you move on to another glory or step, run `glories on GLORY` or `glories on GLORY STEP`, so this session is found under it instead.\n", g.id, g.id),
        None => out += &format!("Run `glories on {k}-N` when you start on a glory, so this session is found under it, and `glories done {k}-N` for each glory you finish, or `glories done {k}-N STEP` for one step.\n", k = job.key),
    }
    out
}

/// Days until each glory's newest session is deleted. Claude Code does that after a while; omp keeps its sessions.
pub fn ending(known: &[(String, Known)]) -> Vec<(String, u32, i64)> {
    if known.is_empty() { return vec![] }
    let home = home();
    let keep = keep(&home);
    let all = on_disk(&home);
    let mut out: Vec<(String, u32, i64)> = vec![];
    let mut newest: std::collections::HashMap<(&str, u32), &Session> = Default::default();
    for (key, (n, _step, agent, id)) in known {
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
    /// When it was last written, in `Store::history`'s own format, so the two can be compared as plain strings.
    fn stamp(&self) -> String {
        Local.timestamp_opt(self.at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64), 0)
            .single().map_or(String::new(), |t| t.format("%Y-%m-%d %H:%M").to_string())
    }
}

/// A mission's file: its name and text.
fn mission_file(dir: &Path, key: &str) -> Option<(String, String)> {
    std::fs::read_dir(dir.join("missions")).ok()?.flatten().find_map(|e| {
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

/// A new Zellij tab with your own shell in `at`, same as opening one by hand: it picks PATH and the rest of the
/// environment up itself (a `.envrc`, `nvm`, anything your shell's startup files do), and it stays once whatever
/// runs in it quits. The old version resolved the program on glories' own PATH and ran it straight from the tab,
/// which could pick the wrong binary (or miss one a per-directory tool only adds once the shell starts) and always
/// made the tab close with it. Returns the new pane's id, for `run` and `offer` to act on.
fn tab(at: &Path) -> Result<String, String> {
    if std::env::var_os("ZELLIJ").is_none() && std::env::var_os("ZELLIJ_SESSION_NAME").is_none() { return Err("That opens in a new Zellij tab, and glories isn't running in Zellij.".into()) }
    let name = at.file_name().and_then(|n| n.to_str()).unwrap_or("~");
    // The shell is named, though Zellij would pick the same one: a session can have a folder of its own for new tabs
    // (`new_tab_template`), and for a pane without a command that wins over `--cwd`.
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty()).unwrap_or_else(|| "/bin/sh".into());
    let out = Command::new("zellij").args(["action", "new-tab", "--name", name, "--close-on-exit", "--cwd"]).arg(at).arg("--").arg(shell).stdin(Stdio::null()).output()
        .map_err(|e| format!("Zellij didn't answer: {e}"))?;
    if !out.status.success() { return Err(format!("Zellij said no: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("no reason given"))) }
    // new-tab returns the TAB's id, not the pane's; find the pane that belongs to it.
    let tab_id = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if tab_id.is_empty() { return Err("Zellij didn't say which tab it opened.".into()) }
    let out = Command::new("zellij").args(["action", "list-panes", "--json"]).stdin(Stdio::null()).output()
        .map_err(|e| format!("Zellij didn't answer: {e}"))?;
    if !out.status.success() { return Err(format!("Zellij said no: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("no reason given"))) }
    pick_pane(&String::from_utf8_lossy(&out.stdout), &tab_id).ok_or("Zellij didn't say which pane it opened.".into())
}
/// The one terminal pane of the tab `tab_id`, from `list-panes --json`. None if it can't be determined for certain.
fn pick_pane(json: &str, tab_id: &str) -> Option<String> {
    let tab_id: u64 = tab_id.parse().ok()?;
    let panes = serde_json::from_str::<Vec<serde_json::Value>>(json).ok()?;
    let mut found: Vec<String> = panes.iter().filter(|p| {
        p["tab_id"].as_u64() == Some(tab_id)
            && p["is_plugin"].as_bool() == Some(false)
            && p["is_suppressed"].as_bool() == Some(false)
    }).filter_map(|p| p["id"].as_u64().map(|i| i.to_string())).collect();
    match found.len() { 1 => Some(found.remove(0)), _ => None }
}
/// Type a command at the shell prompt in `pane`, quoted the way you'd quote it by hand, and run it.
fn run(pane: &str, words: &[&str]) -> Result<(), String> {
    act(&["write-chars", "--pane-id", pane, &words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ")])?;
    act(&["send-keys", "--pane-id", pane, "Enter"])
}
/// Put `text` into the pane's input box, left for a person to read, edit and send: bracketed paste, so it's safe
/// for anything a glory's text can hold (quotes, backticks, `$`, newlines, non-ASCII) and a multi-line prompt
/// can't submit itself partway through the way separate keystrokes might.
fn offer(pane: &str, text: &str) -> Result<(), String> { act(&["paste", "--pane-id", pane, text]) }
/// Quoted for a POSIX shell: plain as it is if it's plain, single-quoted otherwise.
fn quote(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@".contains(c)) { return w.into() }
    format!("'{}'", w.replace('\'', "'\\''"))
}
fn act(args: &[&str]) -> Result<(), String> {
    let out = Command::new("zellij").args(["action"]).args(args).stdin(Stdio::null()).output().map_err(|e| format!("Zellij didn't answer: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("Zellij said no: {}", String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("no reason given"))) }
}
/// Wait until the agent with this session id listens for keys and its screen has settled, so the prompt lands in its
/// input box and not in the shell behind it. A quiet screen alone isn't enough: it's just as quiet while the agent
/// is still loading. Errors if that doesn't happen before `timeout`.
///
/// On the way there, omp may ask to move a session into the folder it's launched from, because the one saved in
/// the session is gone. That prompt reads single keys too, so `listening` alone can't tell it apart from the real
/// input box; this watches for its wording instead, and answers yes.
fn wait(pane: &str, id: &str, timeout: Duration) -> Result<(), String> {
    let start = Instant::now();
    let mut last = None;
    loop {
        let now = if listening(id) { dump(pane) } else { None };
        if let Some(s) = &now {
            if s.contains("Move (re-root)") { act(&["write-chars", "--pane-id", pane, "y"])?; act(&["send-keys", "--pane-id", pane, "Enter"])?; last = None; std::thread::sleep(Duration::from_millis(150)); continue }
        }
        if now.is_some() && now == last { return Ok(()) }
        last = now;
        if start.elapsed() > timeout { return Err("The session is open in a new tab, but the prompt wasn't filled in.".into()) }
        std::thread::sleep(Duration::from_millis(150));
    }
}
/// Whether the program started with this session id reads single keys from its terminal, which a program does once
/// it has an input box. The shell hands the terminal over reading whole lines.
fn listening(id: &str) -> bool {
    let Ok(out) = Command::new("ps").args(["-Awwo", "tty=,command="]).stdin(Stdio::null()).output() else { return false };
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains(id)).filter_map(|l| l.split_whitespace().next()).any(single_keys)
}
fn single_keys(tty: &str) -> bool {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let Ok(f) = std::fs::File::options().read(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(Path::new("/dev").join(tty)) else { return false };
    let mut mode: libc::termios = unsafe { std::mem::zeroed() };
    unsafe { libc::tcgetattr(f.as_raw_fd(), &mut mode) == 0 && mode.c_lflag & libc::ICANON == 0 }
}
fn dump(pane: &str) -> Option<String> {
    let out = Command::new("zellij").args(["action", "dump-screen", "--pane-id", pane]).stdin(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned()).filter(|s| !s.trim().is_empty())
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
        put(dir.join("missions/kitchen.md"), "---\nkey: radio\n---\n", 0);
        put(dir.join("missions/other.md"), "---\nslug: other\nrepo: none\n---\n", 0);
        put(dir.join("settings"), "links: ~/notes\n", 0);
        put(h.join("notes/kitchen.md"), "---\nrepo: ~/code/my.radio (the new one)\nagent: omp --model x\nsessions: [omp:aa-1, claude:bb-2, claude:gone]\n---\n", 0);
        let l = links(&h, &dir, "radio");
        assert_eq!(l, Links { repo: Some(h.join("code/my.radio")), agent: Some("omp --model x".into()), notes: Some(h.join("notes/kitchen.md")) });
        assert_eq!(links(&h, &dir, "other").repo, None);

        // The last one that worked on it, and never one that didn't.
        put(h.join(".claude/projects/-elsewhere/bb-2.jsonl"), "{\"type\":\"title\"}\n{\"type\":\"user\",\"cwd\":\"/elsewhere\"}\n", 90);
        put(h.join(".omp/agent/sessions/-x/2026-01-01T00-00-00_aa-1.jsonl"), "{\"type\":\"session\",\"cwd\":\"/x\"}\n", 60);
        put(h.join(".claude/projects/-elsewhere/stray.jsonl"), "{\"type\":\"user\",\"cwd\":\"/elsewhere\"}\n", 1);
        let of = |known: &[(&str, &str)]| last(on_disk(&h), &known.iter().map(|(a, i)| (1, None, a.to_string(), i.to_string())).collect::<Vec<_>>());
        assert_eq!((of(&[]), of(&[("claude", "gone")])), (None, None));
        assert_eq!(of(&[("claude", "bb-2"), ("omp", "aa-1"), ("claude", "gone")]).map(|s| (s.agent, s.id, started_in(&s.file))), Some(("omp", "aa-1".into(), Some("/x".into()))));
        let mut s = of(&[("claude", "bb-2")]).unwrap();
        assert_eq!((s.id.as_str(), of(&[("omp", "aa-1")]).unwrap().days(30)), ("bb-2", None));

        // A session lasts 30 days, unless Claude Code is told otherwise.
        assert_eq!(s.days(keep(&h)), Some(30));
        put(h.join(".claude/settings.json"), "{\"cleanupPeriodDays\": 7}", 0);
        s.at = SystemTime::now() - Duration::from_secs(5 * 86400 + 60);
        assert_eq!(s.days(keep(&h)), Some(2));

        // Starting: just the session id, no goal mode and no appended system prompt; omp names its own sessions.
        let job = Job {
            key: "radio".into(), mission: "Radio".into(), about: "A kitchen radio".into(), name: "radio-1 Turn".into(),
            glory: Some(Glory { id: "radio-1".into(), n: 1, text: "Turn \"it\"".into(), detail: vec!["It sticks.".into()],
                steps: vec![("Find a dial".into(), true), ("Fit it".into(), false)] }),
            open: vec![], step: None,
        };
        assert_eq!(command("omp --model x", "id", &job), ["omp", "--model", "x", "--session-id=id"]);
        assert_eq!(command("claude", "id", &job), ["claude", "--session-id=id", "--name=radio-1 Turn"]);

        // Still running, and not running anymore.
        assert!(!open(&h, &s));
        put(h.join(".claude/sessions/1.json"), &format!("{{\"sessionId\":\"bb-2\",\"pid\":{}}}", std::process::id()), 0);
        assert!(open(&h, &s));
        put(h.join(".claude/sessions/1.json"), "{\"sessionId\":\"bb-2\",\"pid\":99999999}", 0);
        assert!(!open(&h, &s));
        std::fs::remove_dir_all(&h).unwrap();
    }

    #[test]
    fn resume_lands_in_the_mission_s_repo_first_then_where_the_session_worked() {
        let h = std::env::temp_dir().join(format!("glories-landing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&h);
        let (repo, worked, gone) = (h.join("repo"), h.join("worked"), h.join("gone"));
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&worked).unwrap();
        // Both there: the repo wins, even over a folder the session actually worked in.
        assert_eq!(landing(Some(&repo), Some(&worked)), Some(repo.clone()));
        // No repo, or one that's gone: fall back to where it worked, as long as that's still there.
        assert_eq!(landing(None, Some(&worked)), Some(worked.clone()));
        assert_eq!(landing(Some(&gone), Some(&worked)), Some(worked.clone()));
        // The repo is gone too, or there's no repo and the worktree it worked in is gone: nowhere to land.
        assert_eq!(landing(Some(&gone), Some(&gone)), None);
        assert_eq!(landing(None, Some(&gone)), None);
        assert_eq!(landing(None, None), None);
        std::fs::remove_dir_all(&h).unwrap();
    }

    fn job(glory: Option<Glory>) -> Job {
        Job { key: "radio".into(), mission: "Radio".into(), about: "A kitchen radio".into(), name: "radio-1 Turn".into(), glory, open: vec![], step: None }
    }

    #[test]
    fn a_new_session_gets_the_mission_the_glory_and_the_next_step() {
        let g = Glory { id: "radio-1".into(), n: 1, text: "Turn \"it\"".into(), detail: vec!["It sticks.".into()],
            steps: vec![("Find a dial".into(), true), ("Fit it".into(), false)] };
        let text = message(&job(Some(g)), Some(Path::new("/notes/radio.md")), None);
        assert!(text.contains("Mission: Radio — A kitchen radio"));
        assert!(text.contains("Glory #radio-1: Turn \"it\""));
        assert!(text.contains("It sticks."));
        assert!(text.contains("- [x] Find a dial") && text.contains("- [ ] Fit it"));
        assert!(text.contains("Next: Fit it"));
        assert!(text.contains("Notes: /notes/radio.md"));
        assert!(text.contains("glories done radio-1") && text.contains("glories on GLORY"));
        assert!(!text.contains("Since"));
    }

    #[test]
    fn a_session_pinned_to_a_step_names_it_as_next() {
        let g = Glory { id: "radio-1".into(), n: 1, text: "Turn \"it\"".into(), detail: vec![],
            steps: vec![("Find a dial".into(), false), ("Fit it".into(), false)] };
        let mut j = job(Some(g));
        j.step = Some("Fit it".into());
        let text = message(&j, None, None);
        // The step the session is pinned to, not the first open one.
        assert!(text.contains("Next: Fit it"));
        assert!(text.contains("glories on GLORY STEP"));
    }

    #[test]
    fn a_resumed_session_says_what_changed_since_and_is_on_the_mission_without_a_glory() {
        let text = message(&job(None), None, Some(&["2026-01-02 09:00  you      #radio-1 done".into()]));
        assert!(text.starts_with("Picking this session back up. Since it last ran:\n- 2026-01-02 09:00  you      #radio-1 done\n"));
        assert!(text.contains("mission as a whole"));
        assert!(text.contains("Notes: none"));
        assert!(text.contains("glories done radio")); // the bare key: the whole mission, not one glory
        let empty = message(&job(None), None, Some(&[]));
        assert!(empty.contains("- nothing yet"));
    }

    #[test]
    fn the_pane_is_picked_from_the_tab_id() {
        let json = r#"[
            {"id":0,"is_plugin":true,"is_suppressed":true,"tab_id":0},
            {"id":1,"is_plugin":false,"is_suppressed":false,"tab_id":0},
            {"id":2,"is_plugin":false,"is_suppressed":false,"tab_id":1},
            {"id":3,"is_plugin":false,"is_suppressed":false,"tab_id":1}
        ]"#;
        assert_eq!(pick_pane(json, "0"), Some("1".into()));
        assert_eq!(pick_pane(json, "1"), None); // two panes: not certain
        assert_eq!(pick_pane(json, "7"), None);
        assert_eq!(pick_pane("not json", "0"), None);
        assert_eq!(pick_pane(json, "nope"), None);
    }

    #[test]
    fn the_mission_prompt_lists_open_glories_and_skips_the_dash_when_about_is_empty() {
        let open = vec![
            Glory { id: "radio-1".into(), n: 1, text: "Turn it".into(), detail: vec![], steps: vec![] },
            Glory { id: "radio-2".into(), n: 2, text: "Fit it".into(), detail: vec![], steps: vec![] },
        ];
        let mut j = job(None);
        j.about = "  ".into();
        j.open = open;
        let text = message(&j, None, None);
        assert!(text.contains("Mission: Radio\n"));
        assert!(!text.contains("Radio —"));
        assert!(text.contains("Open glories:\n- radio-1 Turn it\n- radio-2 Fit it\n"));
        assert!(text.contains("`glories done radio-N` for each glory you finish"));
        assert!(!text.contains("`glories done radio`"));
    }

    #[test]
    fn quoting_is_safe_for_whatever_a_glory_holds() {
        for w in ["plain", "two words", "with 'quote", "`backtick` and $var", "line one\nline two", "héllo 日本語", ""] {
            let q = quote(w);
            // What a shell reads back out of it is exactly what went in.
            let out = std::process::Command::new("/bin/sh").arg("-c").arg(format!("printf %s {q}")).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), w, "quoting {w:?} as {q:?}");
        }
        // offer() hands the glory's text to `zellij action paste` as one argument of its own (no shell in between,
        // so quote() never runs on it); a prompt can hold any of this unescaped and arrive byte for byte.
    }

    /// Only ever in a session called glories-try, with a terminal attached to it: without one, Zellij doesn't fill new
    /// tabs. ZELLIJ_SESSION_ID goes before the name, so it has to be gone, or all of this lands in your own session.
    fn try_session() {
        unsafe { std::env::remove_var("ZELLIJ_SESSION_ID") };
        unsafe { std::env::set_var("ZELLIJ_SESSION_NAME", "glories-try") };
        unsafe { std::env::set_var("ZELLIJ", "0") };
        let out = Command::new("zellij").args(["list-sessions", "--short"]).output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).lines().any(|l| l == "glories-try"), "start a Zellij session called glories-try first");
    }

    /// Best tried in a session whose layout has `new_tab_template { pane cwd="/somewhere/else"; }`, because that's
    /// where a tab without a command of its own ends up in the wrong folder.
    #[test]
    #[ignore]
    fn a_real_tab_opens_in_the_folder_asked_for() {
        try_session();
        let dir = std::env::temp_dir().join("glories-try-folder");
        std::fs::create_dir_all(&dir).unwrap();
        let said = dir.join("pwd");
        let _ = std::fs::remove_file(&said);
        let pane = tab(&dir).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        run(&pane, &["sh", "-c", &format!("pwd -P > {}", quote(&said.to_string_lossy()))]).unwrap();
        std::thread::sleep(Duration::from_secs(1));
        let at = std::fs::read_to_string(&said).unwrap();
        act(&["close-pane", "--pane-id", &pane]).unwrap();
        assert_eq!(Path::new(at.trim()), dir.canonicalize().unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[ignore]
    fn a_real_tab_gets_the_prompt_after_the_agent_draws_it() {
        try_session();
        let dir = std::env::temp_dir();
        let text = "multi\nline \"quoted\" `backtick` $var 日本語";
        // A stand-in that says something, and then takes 3 s to get to its input box.
        let pane = tab(&dir).unwrap();
        run(&pane, &["sh", "-c", "echo loading; sleep 3; stty -icanon; printf \"input box\\n\"; cat; exit", "try-stand-in"]).unwrap();
        let t0 = Instant::now();
        wait(&pane, "try-stand-in", Duration::from_secs(20)).unwrap();
        assert!(t0.elapsed() >= Duration::from_secs(3), "wait returned before the stand-in drew its box: {:?}", t0.elapsed());
        offer(&pane, text).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let screen = dump(&pane).unwrap();
        assert!(screen.contains("multi") && screen.contains("日本語"), "screen:\n{screen}");
        // The shell is still there after the program quits.
        act(&["send-keys", "--pane-id", &pane, "Ctrl c"]).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let screen = dump(&pane).unwrap();
        assert!(!screen.trim().is_empty(), "shell gone:\n{screen}");
        act(&["close-pane", "--pane-id", &pane]).unwrap();

        // One that never listens: the error, and nothing pasted.
        let pane = tab(&dir).unwrap();
        run(&pane, &["sh", "-c", "echo stuck; sleep 9; exit", "try-stuck"]).unwrap();
        let err = wait(&pane, "try-stuck", Duration::from_secs(3)).unwrap_err();
        assert!(err.contains("prompt wasn't filled in"), "{err}");
        assert!(dump(&pane).map(|s| !s.contains(text)).unwrap_or(true));
        act(&["close-pane", "--pane-id", &pane]).unwrap();
    }

    #[test]
    #[ignore]
    fn the_real_omp_gets_the_prompt_in_its_input_box() {
        try_session();
        let dir = std::env::temp_dir();
        let id = "11111111-2222-4333-8444-555555555555";
        let pane = tab(&dir).unwrap();
        run(&pane, &["omp", &format!("--session-id={id}")]).unwrap();
        wait(&pane, id, Duration::from_secs(30)).unwrap();
        let text = "Mission: radio — test\nOpen glories:\n- radio-1 Turn it";
        offer(&pane, text).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        let screen = dump(&pane).unwrap();
        assert!(screen.contains("Mission: radio"), "screen:\n{screen}");
        // Not submitted: the prompt is still in the input box, not above it.
        act(&["close-pane", "--pane-id", &pane]).unwrap();
        // Remove what this try left behind, going by the name alone: other sessions may well quote the id.
        for d in std::fs::read_dir(home().join(".omp/agent/sessions")).into_iter().flatten().flatten() {
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten().map(|f| f.path()) {
                let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
                if name.ends_with(&format!("_{id}.jsonl")) { let _ = std::fs::remove_file(&f); }
                if name.ends_with(&format!("_{id}")) { let _ = std::fs::remove_dir_all(&f); }
            }
        }
    }

    /// A stand-in for omp hitting a gone folder: it asks in raw mode, same as its real input box, before either
    /// shows up. `wait` has to answer that question itself, not paste the prompt into it, and then keep waiting
    /// for the real input box that comes after.
    #[test]
    #[ignore]
    fn wait_answers_omps_reroot_question_before_the_real_input_box() {
        try_session();
        let dir = std::env::temp_dir();
        let said = dir.join("glories-try-reroot-answer");
        let _ = std::fs::remove_file(&said);
        let script = format!(
            "echo loading; sleep 1; stty -icanon; printf 'Session'\\''s directory no longer exists (/gone). Move (re-root) it into the current directory? [Y/n] '; read -r ans; printf \"%s\" \"$ans\" > {}; printf 'input box\\n'; cat; exit",
            quote(&said.to_string_lossy())
        );
        let pane = tab(&dir).unwrap();
        run(&pane, &["sh", "-c", &script, "try-reroot"]).unwrap();
        wait(&pane, "try-reroot", Duration::from_secs(20)).unwrap();
        let screen = dump(&pane).unwrap();
        assert!(screen.contains("input box") && !screen.contains("Move (re-root)"), "screen:\n{screen}");
        assert_eq!(std::fs::read_to_string(&said).unwrap(), "y");
        act(&["close-pane", "--pane-id", &pane]).unwrap();
        std::fs::remove_file(&said).unwrap();
    }
}
