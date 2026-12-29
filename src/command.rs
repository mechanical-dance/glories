//! `glories [PROFILE] show|add|done|…`: the same changes as in the app, for agents and scripts.

use crate::mission::minutes;
use crate::source::{places, Change};
use crate::store::Store;

const HELP: &str = "glories [PROFILE] COMMAND

  show [MISSION]            missions, or one mission's glories
  add MISSION TEXT…         a new glory; a last word like 10m or 2h is its size, and --agent marks it for an agent.
                            If the work is iterative or tied to an existing glory, use new step GLORY TEXT… instead
  new mission NAME          a new mission, with its own file. --key sets its key (else from the name), --type (repeatable),
                            --status, --repo and --about are optional
  new glory MISSION TEXT…   a new glory under a mission; the same as add
  new step GLORY TEXT…      a new step under a glory; the same as step
  done GLORY [STEP]         finish a glory and its steps, or only one step by its place (1, 2, …)
  decline GLORY             say you've decided not to do it, without finishing it
  reopen GLORY [STEP]       take that back
  edit GLORY TEXT…          reword a glory
  size GLORY 10m            change its size
  step GLORY TEXT…          add a step
  remove GLORY              take it off the mission; restore GLORY brings it back
  now MISSION TEXT…         the sentence on the mission
  status MISSION WORD       active, blocked, parked, idea or done
  since MISSION 2026-09-14  the day it really began, if that was before glories knew it
  on GLORY [STEP]           this agent session works on it, or one of its steps by its place (1, 2, …), now; off
                            takes that back the same way. on MISSION is for work that isn't a glory
  title                     what this session should be called
  links                     what this session is on, the latest first, and whether each glory is open or done
  history [MISSION|GLORY]   what changed, when and by whom
  sync                      bring mission files and database in step
  metrics                   numbers for Prometheus or VictoriaMetrics. metrics on serves them at 127.0.0.1:9104 from
                            now on, also after a restart; on PORT somewhere else; off stops it
  help, version             this, and which glories this is; also --help, -h, --version and -V

Glories look like radio-1. Set GLORIES_WHO to sign your changes. Claude Code and omp sessions are recognized;
on, off, title and links also take one as claude:ID or omp:ID, after STEP on on and off.";

/// The agent session this runs in, if any.
fn session() -> Option<(String, String)> {
    let id = |v: &str| std::env::var(v).ok().filter(|s| !s.is_empty());
    id("PI_SESSION_ID").map(|i| ("omp".into(), i)).or_else(|| id("CLAUDE_CODE_SESSION_ID").map(|i| ("claude".into(), i)))
}
fn named(s: Option<&&str>) -> Result<(String, String), String> {
    match s {
        Some(s) => s.split_once(':').filter(|(a, i)| ["claude", "omp"].contains(a) && !i.is_empty()).map(|(a, i)| (a.into(), i.into())).ok_or_else(|| format!("{s} isn't a session like claude:ID or omp:ID")),
        None => session().ok_or("this doesn't run in an agent session. Name one, like claude:ID or omp:ID".into()),
    }
}

pub fn run(profile: &str, args: &[String]) -> Result<String, String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(a[0], "help" | "--help" | "-h") { return Ok(HELP.into()) }
    if matches!(a[0], "version" | "--version" | "-V") { return Ok(concat!("glories ", env!("CARGO_PKG_VERSION")).into()) }
    let known = ["show", "add", "new", "done", "decline", "reopen", "edit", "size", "step", "remove", "restore", "now", "status", "since", "history", "sync", "on", "off", "title", "links", "metrics"];
    if !known.contains(&a[0]) { return Err(format!("no command or profile called {}. Try glories help.", a[0])) }
    let (dir, missions) = places(profile).ok_or_else(|| format!("{profile} is only a sample, with nothing to change. Try glories {}.", a[0]))?;
    let who = std::env::var("GLORIES_WHO").ok().filter(|w| !w.is_empty()).or_else(|| session().map(|(a, i)| format!("{a}:{}", i.chars().take(8).collect::<String>()))).unwrap_or("command".into());
    let store = Store::open(&dir, &missions, &who)?;
    // A mission file that was saved a moment ago counts too.
    store.settle()?;
    // The mission of a glory, to show how it stands afterwards.
    let owner = |r: &str| r.trim_start_matches('#').rsplit_once('-').map_or(String::new(), |r| r.0.to_string());
    let after = |c: Change, key: String| -> Result<String, String> {
        let n = store.change(&c)?;
        store.settle()?;
        let shown = store.show(&key)?;
        Ok(match n { Some(n) => format!("added #{key}-{n}\n(iterative work tied to an existing glory? use: glories new step GLORY \"text\")\n\n{shown}"), None => shown })
    };
    let step = |r: &str, k: &str| -> Result<String, String> {
        let steps = store.steps(r)?;
        k.parse::<usize>().ok().and_then(|k| steps.get(k.checked_sub(1)?)).map(|s| s.0.clone()).ok_or_else(|| format!("{r} has {} steps, and {k} isn't one of them", steps.len()))
    };
    // Whoever finishes something worked on it.
    let mine = |r: &str| -> Result<(), String> { if let Some((agent, id)) = session() { store.link(r, None, &agent, &id, true)? } Ok(()) };
    // Adding a glory, shared by add and new glory.
    let added = |key: &str, text: &[&str]| -> Result<String, String> {
        let agent = text.contains(&"--agent");
        let mut words: Vec<&str> = text.iter().copied().filter(|w| *w != "--agent").flat_map(str::split_whitespace).collect();
        let mins = words.last().and_then(|w| minutes(w)).filter(|_| words.len() > 1);
        if mins.is_some() { words.pop(); }
        after(Change::Added { mission: key.into(), text: words.join(" "), mins, agent }, key.into())
    };
    let out = match a[..] {
        ["on" | "off", what, ref rest @ ..] if rest.len() <= 2 => {
            // The place of a step, like `done` takes; a session always comes as claude:ID or omp:ID, never a bare number.
            let (k, who): (Option<&str>, Option<&str>) = match *rest {
                [] => (None, None),
                [x] if x.parse::<usize>().is_ok() => (Some(x), None),
                [x] => (None, Some(x)),
                [x, y] if x.parse::<usize>().is_ok() => (Some(x), Some(y)),
                _ => return Err(format!("{} GLORY [STEP] [SESSION]", a[0])),
            };
            let (agent, id) = named(who.as_ref())?;
            let text = k.map(|k| step(what, k)).transpose()?;
            store.link(what, text.as_deref(), &agent, &id, a[0] == "on")?;
            Ok(match store.title(&agent, &id)? { Some(t) if a[0] == "on" => format!("This session is found under {what} now. Its name: {t}"), _ => "noted".into() })
        }
        ["title", ref who @ ..] if who.len() < 2 => { let (agent, id) = named(who.first())?; Ok(store.title(&agent, &id)?.unwrap_or_default()) }
        ["links", ref who @ ..] if who.len() < 2 => {
            let (agent, id) = named(who.first())?;
            Ok(store.on(&agent, &id)?.iter().map(|(glory, done, text)| format!("{glory} {} {text}", if *done { "done" } else { "open" }).trim_end().to_string()).collect::<Vec<_>>().join("\n"))
        }
        ["show"] => Ok(store.keys()?.iter().map(|(k, s, n)| format!("{k:16} {s:8} {n}")).collect::<Vec<_>>().join("\n")),
        ["show", key] => store.show(key),
        ["add", key, ref text @ ..] if !text.is_empty() => added(key, text),
        ["new", "mission", ref rest @ ..] => {
            let (mut name, mut key, mut types, mut status, mut repo, mut about) = (vec![], None, vec![], "active", None, None);
            let mut it = rest.iter().copied();
            while let Some(w) = it.next() {
                if !matches!(w, "--key" | "--type" | "--status" | "--repo" | "--about") { name.push(w); continue }
                let v = it.next().ok_or(format!("{w} needs a value"))?;
                match w {
                    "--key" => key = Some(v),
                    "--type" => types.push(v.to_string()),
                    "--status" => status = v,
                    "--repo" => repo = Some(v),
                    _ => about = Some(v),
                }
            }
            let name = name.join(" ");
            if name.trim().is_empty() { return Err("a mission needs a name, like glories new mission \"Radio repairs\"".into()) }
            let key = match key { Some(k) => k.to_string(), None => crate::store::key_for(&name)? };
            store.new_mission(&name, &key, &types, status, repo, about)?;
            store.settle()?;
            Ok(format!("made mission {key}\n\n{}", store.show(&key)?))
        }
        ["new", "glory", key, ref text @ ..] if !text.is_empty() => added(key, text),
        ["new", "step", r, ref text @ ..] if !text.is_empty() => after(Change::StepAdded(r.into(), text.join(" ")), owner(r)),
        ["new", ..] => Err("new what? Try glories new mission, glory or step".into()),
        ["done", r] => { let out = after(Change::Closed(r.trim_start_matches('#').into(), None), owner(r))?; mine(r)?; Ok(out) }
        ["done", r, k] => { let out = after(Change::StepDone(r.into(), step(r, k)?, true), owner(r))?; mine(r)?; Ok(out) }
        ["decline", r] => after(Change::Declined(r.trim_start_matches('#').into()), owner(r)),
        ["reopen", r] => after(Change::Reopened(r.into(), vec![]), owner(r)),
        ["reopen", r, k] => after(Change::StepDone(r.into(), step(r, k)?, false), owner(r)),
        ["edit", r, ref text @ ..] if !text.is_empty() => after(Change::Reworded(r.into(), text.join(" ")), owner(r)),
        ["size", r, m] => after(Change::Sized(r.into(), minutes(m).ok_or("sizes look like 10m or 2h")?), owner(r)),
        ["step", r, ref text @ ..] if !text.is_empty() => after(Change::StepAdded(r.into(), text.join(" ")), owner(r)),
        ["remove", r] => after(Change::Removed(r.into()), owner(r)),
        ["restore", r] => after(Change::Restored(r.into()), owner(r)),
        ["now", key, ref text @ ..] if !text.is_empty() => after(Change::Now(key.into(), text.join(" ")), key.into()),
        ["status", key, to] => after(Change::Status(key.into(), to.into()), key.into()),
        ["since", key, day] => store.since(key, day),
        ["history"] => Ok(store.history("")?.join("\n")),
        ["history", what] => Ok(store.history(what)?.join("\n")),
        ["sync"] => Ok("in step".into()),
        ["metrics"] => return Ok(crate::metrics::read(&dir).trim_end().into()),
        ["metrics", "on"] => crate::metrics::on(profile, crate::metrics::PORT),
        ["metrics", "on", port] => crate::metrics::on(profile, port.parse().map_err(|_| format!("{port} isn't a port"))?),
        ["metrics", "off"] => crate::metrics::off(profile),
        ["metrics", "serve", port] => { drop(store); return crate::metrics::serve(&dir, port.parse().map_err(|_| format!("{port} isn't a port"))?) }
        _ => Err(format!("{} needs something else.\n\n{HELP}", a[0])),
    }?;
    Ok(match crate::source::Source::trouble(&store) { Some(t) => format!("{out}\n\n{t}"), None => out })
}
