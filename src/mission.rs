//! Reading and writing missions, and merging two versions of one. No files and no database here.

use chrono::NaiveDate;

/// A glory as it stands on a mission.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Glory {
    /// Its number, as in `#radio-1`. 0 until it has one.
    pub n: u32,
    pub text: String,
    pub detail: Vec<String>,
    pub mins: Option<u32>,
    pub agent: bool,
    pub due: Option<NaiveDate>,
    pub done: Option<NaiveDate>,
    /// Set when the user decided not to do it. Neither done nor removed.
    pub declined: Option<NaiveDate>,
    pub steps: Vec<(String, bool)>,
}

/// What a mission file says about the mission as a whole.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MissionHead {
    pub key: String,
    pub name: String,
    pub types: Vec<String>,
    pub status: String,
    pub now: String,
    pub about: String,
    pub next: String,
    pub worked: Option<NaiveDate>,
    pub last_glory: u32,
    /// Where its work lives, as the `repo:` line says it.
    pub repo: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Part {
    /// A glory, its lines as written, and whether they need no tidying.
    Glory(Glory, Vec<String>, bool),
    /// Anything else, kept exactly as it is.
    Other(String),
}

#[derive(Clone, Debug)]
pub struct Mission {
    pub head: MissionHead,
    /// Everything up to and including `## Work`; the work; everything after it.
    before: Vec<String>,
    pub parts: Vec<Part>,
    after: Vec<String>,
    pub has_work: bool,
    /// Lines that look like glories but can't be read.
    pub problems: Vec<String>,
    crlf: bool,
}

/// The line that ends the frontmatter.
pub fn front(lines: &[String]) -> Option<usize> {
    if lines.first()?.trim_end() != "---" { return None }
    (1..lines.len()).find(|&i| lines[i].trim_end() == "---")
}
pub fn field<'a>(lines: &'a [String], name: &str) -> Option<&'a str> {
    let end = front(lines)?;
    lines[1..end].iter().find_map(|l| l.strip_prefix(name)?.strip_prefix(':')).map(str::trim).filter(|v| !v.is_empty())
}
fn set_field(lines: &mut Vec<String>, name: &str, value: &str) {
    let Some(end) = front(lines) else { return };
    let line = format!("{name}: {}", one_line(value));
    let head = format!("{name}:");
    let at = (1..end).find(|&i| lines[i].starts_with(&head));
    // An empty value takes the line away, so no blank `now:` is left behind.
    match (at, value.trim().is_empty()) {
        (Some(i), true) => { lines.remove(i); }
        (None, true) => {}
        (Some(i), false) => lines[i] = line,
        (None, false) => lines.insert(end, line),
    }
}
/// The first paragraph under `## What`, as a range of lines.
fn what(lines: &[String]) -> Option<(usize, usize)> {
    let from = lines.iter().position(|l| l.trim_end() == "## What")? + 1;
    let from = (from..lines.len()).find(|&i| !lines[i].trim().is_empty())?;
    if lines[from].starts_with('#') { return None }
    let to = (from..lines.len()).find(|&i| lines[i].trim().is_empty() || lines[i].starts_with('#')).unwrap_or(lines.len());
    Some((from, to))
}

pub fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `10m`, `3h` or `1h30`.
pub fn minutes(s: &str) -> Option<u32> {
    let num = |s: &str| if s.is_empty() || s.len() > 3 || !s.bytes().all(|b| b.is_ascii_digit()) { None } else { s.parse::<u32>().ok() };
    if let Some(m) = s.strip_suffix('m') && let Some(m) = num(m) { return Some(m) }
    let (h, m) = s.split_once('h')?;
    Some(num(h)? * 60 + if m.is_empty() { 0 } else { num(m.trim_end_matches('m'))? })
}
fn size(m: u32) -> String {
    if m >= 60 && m % 60 == 0 { format!("{}h", m / 60) } else { format!("{m}m") }
}

/// Take the bracket off the end of a glory, if everything in it is something we know. Gives the `done` and
/// `declined` dates it names, whichever marks the glory used.
fn bracket(w: &mut Glory, line: &str) -> Option<(Option<NaiveDate>, Option<NaiveDate>)> {
    let line = line.trim();
    w.text = line.into();
    let (text, inner) = line.strip_suffix(')').and_then(|l| l.rsplit_once('('))?;
    let mut to = w.clone();
    let (mut done, mut declined) = (None, None);
    for part in inner.split(',').map(str::trim) {
        if part == "agent" { to.agent = true }
        else if let Some(m) = minutes(part) { to.mins = Some(m) }
        else if let Some(Ok(d)) = part.strip_prefix("due ").map(|d| d.trim().parse()) { to.due = Some(d) }
        else if let Some(Ok(d)) = part.strip_prefix("done ").map(|d| d.trim().parse()) { done = Some(d) }
        else if let Some(Ok(d)) = part.strip_prefix("declined ").map(|d| d.trim().parse()) { declined = Some(d) }
        else { return None }
    }
    if text.trim().is_empty() { return None }
    to.text = text.trim().into();
    *w = to;
    Some((done, declined))
}

/// A checkbox's mark, as written: ` ` open, `x` done, `-` declined.
fn checkbox(l: &str) -> Option<(char, &str)> {
    let rest = l.strip_prefix("- [").or_else(|| l.strip_prefix("* ["))?;
    let (mark, rest) = rest.split_once(']')?;
    match mark { " " | "" => Some((' ', rest.trim())), "x" | "X" => Some(('x', rest.trim())), "-" => Some(('-', rest.trim())), _ => None }
}

impl Mission {
    /// `slug` stands in for a missing key; `today` is when a glory without a date was finished.
    pub fn parse(text: &str, slug: &str, today: NaiveDate) -> Result<Mission, String> {
        let crlf = text.contains("\r\n");
        let text = text.replace("\r\n", "\n");
        let lines: Vec<String> = text.split('\n').map(String::from).collect();
        if front(&lines).is_none() { return Err("it has no frontmatter".into()) }
        let get = |n: &str| field(&lines, n).unwrap_or("").to_string();
        let list = |s: String| s.trim_matches(['[', ']']).split(',').map(|t| t.trim().trim_matches('"').to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
        let first = |names: &[&str], last: &str| names.iter().map(|n| get(n)).find(|v| !v.is_empty()).unwrap_or(last.into());
        let key = first(&["key", "slug"], slug);
        let mut head = MissionHead {
            name: first(&["name", "title"], &key),
            types: list(first(&["types", "area"], "")),
            status: first(&["status"], "active"),
            // Only its own line: a cleared tagline must not come back as the next step.
            now: first(&["now"], ""),
            about: what(&lines).map(|(a, b)| one_line(&lines[a..b].join(" "))).unwrap_or_default(),
            next: get("next"), worked: get("last_worked").parse().ok(), last_glory: first(&["last_glory", "last_item"], "").parse().unwrap_or(0), key,
            repo: { let r = get("repo"); (!r.is_empty()).then_some(r) },
        };
        let mut mission = Mission { head: MissionHead::default(), before: vec![], parts: vec![], after: vec![], has_work: false, problems: vec![], crlf };
        let Some(at) = lines.iter().position(|l| l.trim_end() == "## Work") else {
            mission.head = head;
            mission.before = lines;
            return Ok(mission);
        };
        let end = (at + 1..lines.len()).find(|&i| lines[i].starts_with("## ") || lines[i].starts_with("# ")).unwrap_or(lines.len());
        mission.has_work = true;
        mission.before = lines[..=at].to_vec();
        mission.after = lines[end..].to_vec();
        let work = &lines[at + 1..end];
        let mut i = 0;
        while i < work.len() {
            let from = i;
            i += 1;
            let Some((mark, mut rest)) = checkbox(&work[from]) else {
                // A checkbox we can't read, as opposed to ordinary text.
                if work[from].starts_with("- [") || work[from].starts_with("* [") { mission.problems.push(work[from].clone()) }
                mission.parts.push(Part::Other(work[from].clone()));
                continue;
            };
            let (done, declined) = (mark == 'x', mark == '-');
            let mut w = Glory::default();
            let tag = rest.split(' ').next().unwrap_or("");
            let mut ours = true;
            if let Some((k, n)) = tag.strip_prefix('#').and_then(|t| t.rsplit_once('-')) && let Ok(n) = n.parse::<u32>() {
                ours = k == head.key && n > 0;
                (w.n, rest) = (n, rest[tag.len()..].trim());
            }
            let when = bracket(&mut w, rest);
            if w.text.is_empty() || !ours {
                mission.problems.push(work[from].clone());
                mission.parts.push(Part::Other(work[from].clone()));
                continue;
            }
            // Its indented lines. A blank line only belongs to it if more of it follows.
            while let Some(k) = (i..work.len()).find(|&k| !work[k].trim().is_empty()).filter(|&k| work[k].starts_with([' ', '\t'])) {
                let l = work[k].trim();
                match checkbox(l) {
                    Some((_, "")) => {}
                    Some(('-', t)) => w.detail.push(one_line(t)),
                    Some((m, t)) => w.steps.push((one_line(t), m == 'x')),
                    None => w.detail.push(one_line(l)),
                }
                i = k + 1;
            }
            let (when_done, when_declined) = when.unwrap_or_default();
            let mut tidy = w.n > 0 && done == when_done.is_some() && declined == when_declined.is_some();
            if done {
                w.done = when_done.or(Some(today));
                for s in &mut w.steps { if !s.1 { s.1 = true; tidy = false } }
            } else if declined {
                w.declined = when_declined.or(Some(today));
            }
            mission.parts.push(Part::Glory(w, work[from..i].to_vec(), tidy));
        }
        head.last_glory = head.last_glory.max(mission.glories().map(|w| w.n).max().unwrap_or(0));
        mission.head = head;
        Ok(mission)
    }

    pub fn glories(&self) -> impl Iterator<Item = &Glory> {
        self.parts.iter().filter_map(|p| if let Part::Glory(w, ..) = p { Some(w) } else { None })
    }

    /// The mission with these glories and texts. Lines that say the same as before stay exactly as they were.
    /// Glories must have their numbers, also the ones in `parts`.
    pub fn render(&self, head: &MissionHead, glories: &[Glory]) -> String {
        let mut before = self.before.clone();
        let mut after = self.after.clone();
        let was = &self.head;
        if head.about != was.about {
            if head.about.trim().is_empty() {
                // Clearing takes the paragraph away, and the heading too once nothing else is under it.
                if let Some((a, b)) = what(&before) { before.drain(a..b); }
                if let Some(h) = before.iter().position(|l| l.trim_end() == "## What") {
                    let e = (h + 1..before.len()).find(|&i| before[i].starts_with('#')).unwrap_or(before.len());
                    if before[h + 1..e].iter().all(|l| l.trim().is_empty()) { before.drain(h..e); }
                }
            } else {
                match what(&before) {
                    Some((a, b)) => { before.splice(a..b, [one_line(&head.about)]); }
                    None => if let Some(end) = front(&before) { before.splice(end + 1..end + 1, ["## What".into(), one_line(&head.about), String::new()]); }
                }
            }
        }
        if head.status != was.status { set_field(&mut before, "status", &head.status) }
        if head.now != was.now { set_field(&mut before, "now", &head.now) }
        if head.next != was.next { set_field(&mut before, "next", &head.next) }
        // What it was called before 0.3.0.
        if let Some(end) = front(&before) && let Some(i) = (1..end).find(|&i| before[i].starts_with("last_item:")) {
            if field(&before, "last_glory").is_some() { before.remove(i); } else { before[i] = before[i].replacen("last_item:", "last_glory:", 1) }
        }
        if head.last_glory != field(&before, "last_glory").and_then(|n| n.parse().ok()).unwrap_or(0) && (self.has_work || !glories.is_empty()) {
            set_field(&mut before, "last_glory", &head.last_glory.to_string());
        }
        let mut work: Vec<String> = vec![];
        let mut left: Vec<&Glory> = glories.iter().collect();
        // Where a new glory goes: right after the last one.
        let mut end = 0;
        for p in &self.parts {
            match p {
                Part::Other(l) => work.push(l.clone()),
                Part::Glory(w, raw, tidy) => {
                    if let Some(k) = left.iter().position(|o| o.n == w.n) {
                        let now = left.remove(k);
                        if now == w && *tidy { work.extend(raw.iter().cloned()) } else { work.extend(now.lines(&head.key)) }
                    }
                    end = work.len();
                }
            }
        }
        let new: Vec<String> = left.iter().flat_map(|w| w.lines(&head.key)).collect();
        if !new.is_empty() {
            if !self.has_work {
                // Before the first section that comes after the work, or else at the end.
                let at = before.iter().position(|l| ["## Open questions", "## Rules", "## Links"].contains(&l.trim_end())).unwrap_or(before.len());
                after = before.split_off(at);
                while before.last().is_some_and(|l| l.trim().is_empty()) { before.pop(); }
                before.extend([String::new(), "## Work".into()]);
                work.push(String::new());
            }
            work.splice(end..end, new);
        }
        let all: Vec<String> = before.into_iter().chain(work).chain(after).collect();
        all.join(if self.crlf { "\r\n" } else { "\n" })
    }
}

impl Glory {
    pub fn lines(&self, key: &str) -> Vec<String> {
        let mut tail: Vec<String> = vec![];
        if let Some(m) = self.mins { tail.push(size(m)) }
        if self.agent { tail.push("agent".into()) }
        if let Some(d) = self.due { tail.push(format!("due {d}")) }
        if let Some(d) = self.done { tail.push(format!("done {d}")) }
        if let Some(d) = self.declined { tail.push(format!("declined {d}")) }
        let tail = if tail.is_empty() { String::new() } else { format!(" ({})", tail.join(", ")) };
        let mark = if self.done.is_some() { 'x' } else if self.declined.is_some() { '-' } else { ' ' };
        let mut out = vec![format!("- [{mark}] #{key}-{} {}{tail}", self.n, one_line(&self.text))];
        out.extend(self.detail.iter().map(|d| format!("  {}", one_line(d))));
        out.extend(self.steps.iter().map(|(t, d)| format!("  - [{}] {}", if *d { 'x' } else { ' ' }, one_line(t))));
        out
    }
}

/// Something both sides changed: which part, and the version that wasn't kept.
pub type Lost = (&'static str, String);

/// The version to keep of one thing: whichever side changed it, or the newest if both did.
pub fn pick<T: PartialEq + Clone + std::fmt::Debug>(what: &'static str, base: Option<&T>, file: &T, db: &T, file_newer: bool, lost: &mut Vec<Lost>) -> T {
    if file == db || base == Some(db) { return file.clone() }
    if base == Some(file) { return db.clone() }
    let (keep, drop) = if file_newer { (file, db) } else { (db, file) };
    lost.push((what, format!("{drop:?}")));
    keep.clone()
}

/// Steps go by their text. A step is kept unless a side that knew it took it out.
fn steps(base: &[(String, bool)], file: &[(String, bool)], db: &[(String, bool)]) -> Vec<(String, bool)> {
    if base == db || file == db { return file.to_vec() }
    if base == file { return db.to_vec() }
    let has = |l: &[(String, bool)], t: &str| l.iter().find(|s| s.0 == t).map(|s| s.1);
    let mut out: Vec<(String, bool)> = vec![];
    for (t, _) in file.iter().chain(db) {
        if has(&out, t).is_some() { continue }
        let done = match (has(base, t), has(file, t), has(db, t)) {
            (Some(b), Some(f), Some(d)) => if f == b { d } else { f },
            // Taken out by one side. If the other finished it meanwhile, it stays.
            (Some(b), Some(d), None) | (Some(b), None, Some(d)) => if d && !b { d } else { continue },
            (None, f, d) => f.unwrap_or(false) || d.unwrap_or(false),
            (Some(_), None, None) => continue,
        };
        out.push((t.clone(), done));
    }
    out
}

/// One glory, from the version both sides last agreed on and what each has now. `None` is a glory that's gone.
/// A change beats a removal, so finished work is never lost.
pub fn merge(base: Option<&Glory>, file: Option<&Glory>, db: Option<&Glory>, file_newer: bool, lost: &mut Vec<Lost>) -> Option<Glory> {
    let (f, d) = match (file, db) {
        (Some(f), Some(d)) => (f, d),
        (Some(one), None) | (None, Some(one)) => return if base == Some(one) { None } else { Some(one.clone()) },
        (None, None) => return None,
    };
    let mut out = Glory {
        n: f.n,
        text: pick("text", base.map(|b| &b.text), &f.text, &d.text, file_newer, lost),
        detail: pick("detail", base.map(|b| &b.detail), &f.detail, &d.detail, file_newer, lost),
        mins: pick("size", base.map(|b| &b.mins), &f.mins, &d.mins, file_newer, lost),
        agent: pick("agent", base.map(|b| &b.agent), &f.agent, &d.agent, file_newer, lost),
        due: pick("due", base.map(|b| &b.due), &f.due, &d.due, file_newer, lost),
        done: pick("done", base.map(|b| &b.done), &f.done, &d.done, file_newer, lost),
        declined: pick("declined", base.map(|b| &b.declined), &f.declined, &d.declined, file_newer, lost),
        steps: steps(base.map_or(&[], |b| &b.steps), &f.steps, &d.steps),
    };
    if out.done.is_some() {
        // Glory that arrived while the other side was finishing the glory keeps it open.
        let open = |w: &Glory| w.done.is_none() && w.steps.iter().any(|(t, s)| !s && !base.is_some_and(|b| b.steps.iter().any(|o| o.0 == *t)));
        if base.is_some_and(|b| b.done.is_none()) && (open(f) || open(d)) {
            out.done = None;
            lost.push(("done", "it got a new step while it was being finished".into()));
        } else {
            for s in &mut out.steps { s.1 = true }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate { "2026-12-25".parse().unwrap() }
    const MISSION_TEXT: &str = "---\ntitle: Kitchen radio, the long name\nname: Radio\nslug: radio\nstatus: active\ntypes: [dev, music]\nnext: Sign in\n---\n## What\nA player.\nTwo lines.\n\nMore.\n\n## Work\nSome words first.\n- [ ] #radio-1 Sign in (3h)\n  What exists.\n  - [x] Save logins\n  - [ ]   Warn first\n- [ ] #radio-2 Index errors (agent, due 2026-12-30)\n\n- [x] #radio-3 Count (artists) (10m, done 2026-12-24)\n\n## Links\n- here\n";

    fn parse(s: &str) -> Mission { Mission::parse(s, "radio", day()).unwrap() }
    fn glories(c: &Mission) -> Vec<Glory> { c.glories().cloned().collect() }

    #[test]
    fn reads_a_mission_and_writes_it_back_untouched() {
        let c = parse(MISSION_TEXT);
        assert_eq!((c.head.name.as_str(), c.head.now.as_str(), c.head.about.as_str()), ("Radio", "", "A player. Two lines."));
        let mut w = glories(&c);
        assert_eq!((w[0].mins, w[0].steps.len(), w[0].detail.len()), (Some(180), 2, 1));
        assert!(w[1].agent && w[1].due.is_some());
        assert_eq!((w[2].text.as_str(), w[2].done.unwrap().to_string().as_str()), ("Count (artists)", "2026-12-24"));
        let mut head = c.head.clone();
        assert_eq!(c.head.last_glory, 3);
        // Only the number to continue from is new.
        assert_eq!(c.render(&head, &w), MISSION_TEXT.replace("next: Sign in\n", "next: Sign in\nlast_glory: 3\n"));
        head.status = "parked".into();
        head.about = "A music player.".into();
        w[1].done = Some(day());
        w.push(Glory { n: 4, text: "New".into(), ..Glory::default() });
        let out = c.render(&head, &w);
        assert!(out.contains("status: parked\n") && out.contains("## What\nA music player.\n\nMore."));
        assert!(out.contains("- [x] #radio-2 Index errors (agent, due 2026-12-30, done 2026-12-25)\n"));
        assert!(out.contains("  - [ ]   Warn first\n"), "untouched glories keep their exact lines");
        assert!(out.contains("done 2026-12-24)\n- [ ] #radio-4 New\n\n## Links"));
        assert_eq!(glories(&parse(&out)), w);
    }

    #[test]
    fn windows_line_ends_survive() {
        let s = MISSION_TEXT.replace("status: active\n", "status: active\nlast_glory: 3\n").replace('\n', "\r\n");
        let c = parse(&s);
        assert_eq!(c.render(&c.head, &glories(&c)), s);
    }

    #[test]
    fn clearing_the_tagline_and_about_takes_their_lines_away() {
        let c = parse(&MISSION_TEXT.replace("More.\n\n", "").replace("next: Sign in", "now: Sign in\nnext: Sign in"));
        assert_eq!(c.head.now, "Sign in");
        let mut head = c.head.clone();
        head.now = String::new();
        head.about = String::new();
        let out = c.render(&head, &glories(&c));
        assert!(out.contains("next: Sign in\nlast_glory: 3\n---\n## Work\n") && !out.contains("now:") && !out.contains("## What"), "{out}");
        let p = parse(&out);
        assert_eq!((p.head.now.as_str(), p.head.about.as_str()), ("", ""));
        // Adding them again puts both back in place.
        let mut h = p.head.clone();
        h.now = "Testing".into();
        h.about = "A player.".into();
        let again = p.render(&h, &glories(&p));
        assert!(again.contains("last_glory: 3\nnow: Testing\n---\n## What\nA player.\n\n## Work\n"), "{again}");
        assert_eq!((parse(&again).head.now.as_str(), parse(&again).head.about.as_str()), ("Testing", "A player."));
    }

    #[test]
    fn unreadable_lines_are_kept_and_reported() {
        let c = parse(&MISSION_TEXT.replace("- [ ] #radio-2 Index", "- [?] #radio-2 Index"));
        assert_eq!((c.problems.len(), c.glories().count()), (1, 2));
        assert!(c.render(&c.head, &glories(&c)).contains("- [?] #radio-2 Index errors"));
        assert_eq!(parse(&MISSION_TEXT.replace("#radio-2", "#synth-2")).problems.len(), 1);
    }

    #[test]
    fn declined_work_parses_and_writes_and_merges() {
        let declined = MISSION_TEXT.replace("- [ ] #radio-2 Index errors (agent, due 2026-12-30)", "- [-] #radio-2 Index errors (agent, due 2026-12-30, declined 2026-12-25)");
        let c = parse(&declined);
        let w = glories(&c);
        assert_eq!(w[1].declined.unwrap().to_string(), "2026-12-25");
        assert!(w[1].done.is_none());
        // Writing it back changes nothing: it's already tidy.
        assert_eq!(c.render(&c.head, &w), declined.replace("next: Sign in\n", "next: Sign in\nlast_glory: 3\n"));
        // Marking it `[-]` without a date adds today's, and `[ ]` drops it again.
        let fresh = parse(&MISSION_TEXT.replace("- [ ] #radio-2 Index errors", "- [-] #radio-2 Index errors"));
        let w2 = glories(&fresh);
        assert_eq!(w2[1].declined, Some(day()));
        let back = parse(&declined.replace("- [-] #radio-2", "- [ ] #radio-2").replace(", declined 2026-12-25", ""));
        assert!(glories(&back)[1].declined.is_none());
        // It merges both ways, like done does.
        let (base, mut f, d) = (w[1].clone(), w[1].clone(), w[1].clone());
        f.mins = Some(5);
        let mut lost = vec![];
        let m = merge(Some(&base), Some(&f), Some(&d), true, &mut lost).unwrap();
        assert!(m.mins == Some(5) && m.declined.is_some() && lost.is_empty());
    }

    fn w(text: &str) -> Glory { Glory { n: 1, text: text.into(), ..Glory::default() } }

    #[test]
    fn different_changes_to_one_glory_are_both_kept() {
        let (b, mut f, mut d, mut lost) = (w("a"), w("a"), w("a"), vec![]);
        f.mins = Some(10);
        d.done = Some(day());
        let m = merge(Some(&b), Some(&f), Some(&d), true, &mut lost).unwrap();
        assert!(m.mins == Some(10) && m.done.is_some() && lost.is_empty());
        let m = merge(Some(&b), Some(&w("file")), Some(&w("db")), true, &mut lost).unwrap();
        assert_eq!((m.text.as_str(), lost.len()), ("file", 1));
        assert_eq!(merge(Some(&b), Some(&w("file")), Some(&w("db")), false, &mut lost).unwrap().text, "db");
    }

    #[test]
    fn a_change_beats_a_removal() {
        let (b, mut done, mut lost) = (w("a"), w("a"), vec![]);
        done.done = Some(day());
        assert_eq!(merge(Some(&b), None, Some(&done), true, &mut lost), Some(done.clone()));
        assert_eq!(merge(Some(&b), Some(&done), None, true, &mut lost), Some(done));
        assert_eq!(merge(Some(&b), None, Some(&b), true, &mut lost), None);
        assert_eq!(merge(Some(&b), Some(&b), None, true, &mut lost), None);
        assert_eq!(merge(None, Some(&b), None, true, &mut lost), Some(b));
    }

    #[test]
    fn a_new_step_keeps_a_glory_open() {
        let mut b = w("a");
        b.steps = vec![("one".into(), false)];
        let (mut f, mut d) = (b.clone(), b.clone());
        f.done = Some(day());
        f.steps[0].1 = true;
        d.steps.push(("two".into(), false));
        let mut lost = vec![];
        let m = merge(Some(&b), Some(&f), Some(&d), true, &mut lost).unwrap();
        assert!(m.done.is_none() && lost.len() == 1);
        assert_eq!(m.steps, [("one".to_string(), true), ("two".to_string(), false)]);
    }
}
