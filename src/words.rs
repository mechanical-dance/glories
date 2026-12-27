//! The day's few lines of text, written once a day by a model on this machine: a hello for each part of the day,
//! one thing not to forget, and ideas for the week. Whatever doesn't fit is dropped, and the built-in text stays.
//! Calendar events, notes and contacts are never part of the question.

use crate::data::{Day, DONE};
use chrono::{Days, NaiveDate};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};

const VOICE: &str = include_str!("words.txt");

/// Where to ask, from a line like `words: http://127.0.0.1:8001 my-model` in the settings.
/// Only this machine will do, because the question lists your missions.
pub fn writer(settings: &Path) -> Option<(String, String)> { place(&std::fs::read_to_string(settings).ok()?) }
fn place(settings: &str) -> Option<(String, String)> {
    let (url, model) = settings.lines().find_map(|l| l.strip_prefix("words:"))?.trim().split_once(' ')?;
    let port = url.strip_prefix("http://127.0.0.1:")?;
    port.parse::<u16>().ok()?;
    Some((url.into(), model.trim().into()))
}

/// What to ask. `lately` are the glories it brought up in the last days.
pub fn question(day: &Day, today: NaiveDate, lately: &[String]) -> Option<String> {
    let mut out = format!("Today is {}. The days ahead: {}.\n\nMissions and their open glories:\n", today.format("%A %-d %B"), ahead(today).join(", "));
    let mut any = false;
    for (p, o) in day.missions.iter().enumerate().filter(|(_, o)| o.status != DONE && !o.hidden) {
        let open: Vec<String> = day.glories.iter().filter(|i| i.mission == p && i.done.is_none() && !i.declined).map(|i| (format!("{}-{}", o.key, i.n), &i.text))
            .filter(|(id, _)| !lately.contains(id)).take(4).map(|(id, text)| format!("  {id}: {text}\n")).collect();
        if open.is_empty() { continue }
        any = true;
        out += &format!("\n{} ({}, {}). {}\n{}", o.name, if o.status == 0 { "awake" } else { "napping" }, o.moved, o.now, open.concat());
    }
    any.then_some(out)
}
fn ahead(today: NaiveDate) -> Vec<String> { (1..7).map(|n| (today + Days::new(n)).format("%a").to_string()).collect() }

fn body(model: &str, question: &str) -> String {
    let t = json!({"type": "string"});
    let of = |fields: Value| { let names: Vec<_> = fields.as_object().unwrap().keys().cloned().collect(); json!({"type": "object", "properties": fields, "required": names, "additionalProperties": false}) };
    let shape = of(json!({"morning": t, "afternoon": t, "evening": t, "late": t, "reminder": of(json!({"glory": t, "text": t})),
        "week": {"type": "array", "minItems": 3, "maxItems": 3, "items": of(json!({"day": t, "glory": t, "text": t}))}}));
    json!({"model": model, "messages": [{"role": "system", "content": VOICE}, {"role": "user", "content": question}],
        "max_tokens": 3000, "temperature": 0.8, "reasoning_effort": "low",
        "response_format": {"type": "json_schema", "json_schema": {"name": "words", "strict": true, "schema": shape}}}).to_string()
}

/// Ask in the background. The answer is what the model wrote, or nothing if it couldn't be asked.
pub fn ask((url, model): (String, String), question: String) -> Receiver<Option<String>> {
    let (tell, hear) = channel();
    std::thread::spawn(move || { let _ = tell.send(fetch(&url, &body(&model, &question))); });
    hear
}
fn fetch(url: &str, body: &str) -> Option<String> {
    let mut curl = Command::new("/usr/bin/curl").args(["-sSf", "--noproxy", "*", "--max-time", "180", "-H", "content-type: application/json", "-d", "@-", &format!("{url}/v1/chat/completions")])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    curl.stdin.take()?.write_all(body.as_bytes()).ok()?;
    let out = curl.wait_with_output().ok().filter(|o| o.status.success())?;
    let reply: Value = serde_json::from_slice(&out.stdout).ok()?;
    let text = reply["choices"][0]["message"]["content"].as_str()?;
    serde_json::from_str::<Value>(text).ok().filter(Value::is_object).map(|v| v.to_string())
}

/// The glory a line is about. Answers kept from before 0.3.0 call it an item.
fn id(o: &serde_json::Value) -> Option<&str> { Some(o["glory"].as_str().or(o["item"].as_str())?.trim_start_matches('#')) }
/// The glories an answer brought up.
pub fn glories(answer: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(answer).unwrap_or_default();
    std::iter::once(&v["reminder"]).chain(v["week"].as_array().into_iter().flatten()).filter_map(|o| Some(id(o)?.to_string())).collect()
}

/// Put an answer into the day it was written for. Glories that are finished, gone or made up are left out.
pub fn apply(answer: &str, day: &mut Day, today: NaiveDate) {
    let v: Value = serde_json::from_str(answer).unwrap_or_default();
    for (n, part) in ["morning", "afternoon", "evening", "late"].iter().enumerate() { day.hellos[n] = tidy(&v[part], 40) }
    let find = |o: &Value| {
        let id = id(o)?;
        let i = day.glories.iter().position(|i| format!("{}-{}", day.missions[i.mission].key, i.n) == id)?;
        (day.glories[i].done.is_none() && !day.glories[i].declined && !day.missions[day.glories[i].mission].hidden).then_some(i)
    };
    let reminder = find(&v["reminder"]).and_then(|i| Some((i, tidy(&v["reminder"]["text"], 110)?)));
    let names = ahead(today);
    let mut ideas: Vec<(usize, usize, String)> = vec![];
    for o in v["week"].as_array().into_iter().flatten() {
        let (Some(i), Some(text)) = (find(o), tidy(&o["text"], 32)) else { continue };
        let Some(d) = names.iter().position(|n| o["day"].as_str() == Some(n)) else { continue };
        if !ideas.iter().any(|k| k.0 == d + 1 || k.1 == i) { ideas.push((d + 1, i, text)) }
    }
    (day.reminder, day.ideas) = (reminder, ideas);
}

/// A line that fits and doesn't sound like a coach.
fn tidy(v: &Value, most: usize) -> Option<String> {
    let s = v.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ").replace(" — ", ", ").replace(" – ", ", ").replace('—', ", ");
    let low = s.to_lowercase().replace('’', "'");
    let coach = ["!", "one more", "small thing", "left.", "keep going", "keep at", "keep the", "back at it", "let's", "streak", "you got this", "just do", "do it.", "one thing at a time", "don't let", "http"];
    (!s.is_empty() && s.chars().count() <= most && !coach.iter().any(|c| low.contains(c))).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn friday() -> NaiveDate { "2026-12-25".parse().unwrap() }

    #[test]
    fn an_answer_only_adds_what_fits() {
        let mut day = crate::data::home();
        let reverb = day.missions.iter().position(|p| p.key == "reverb").unwrap();
        let answer = json!({"morning": "Up early, huh.", "afternoon": "Afternoon, back at it.", "evening": "Go!", "late": "The owls are out — still.",
            "reminder": {"glory": "#reverb-1", "text": "The boards are ready, whenever you are."},
            "week": [{"day": "Sat", "glory": "synth-1", "text": "flash the synth"}, {"day": "Sat", "glory": "synth-2", "text": "same day"}, {"day": "Fri", "glory": "radio-1", "text": "today"},
                {"day": "Mon", "glory": "made-up-9", "text": "nothing"}]}).to_string();
        apply(&answer, &mut day, friday());
        assert_eq!(day.hellos, [Some("Up early, huh.".into()), None, None, Some("The owls are out, still.".into())]);
        let (i, text) = day.reminder.clone().unwrap();
        assert!(day.glories[i].mission == reverb && text.starts_with("The boards"));
        assert_eq!(day.ideas.iter().map(|d| (d.0, d.2.as_str())).collect::<Vec<_>>(), [(1, "flash the synth")]);
        // Finished since: no reminder about it.
        day.glories[i].done = Some(0.0);
        apply(&answer, &mut day, friday());
        assert!(day.reminder.is_none());
        apply("not json", &mut day, friday());
        assert!(day.ideas.is_empty() && day.hellos.iter().all(Option::is_none));
    }

    #[test]
    fn the_question_leaves_out_what_came_up_lately_and_what_is_private() {
        let mut day = crate::data::home();
        day.notes = vec!["a private note".into()];
        let q = question(&day, friday(), &["reverb-1".into()]).unwrap();
        assert!(q.contains("Sat, Sun, Mon, Tue, Wed, Thu") && q.contains("synth-1: ") && !q.contains("reverb-1"));
        assert!(!q.contains("private note") && !q.contains("Noor") && !day.week.iter().flat_map(|w| &w.0).any(|e| q.contains(&e.0)));
        assert!(question(&Day::default(), friday(), &[]).is_none());
        let b: Value = serde_json::from_str(&body("m", &q)).unwrap();
        assert_eq!(b["messages"][1]["content"], q);
    }

    #[test]
    fn only_this_machine_is_asked() {
        assert_eq!(place("weather: 1, 2\nwords: http://127.0.0.1:8001 local/x\n"), Some(("http://127.0.0.1:8001".into(), "local/x".into())));
        for bad in ["words: https://example.com x", "words: http://127.0.0.1:80@example.com x", "words: http://127.0.0.1:8001", ""] { assert_eq!(place(bad), None, "{bad}") }
    }
}
