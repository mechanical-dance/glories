//! Calendar, weather and contacts, fetched in the background. They live only in memory: nothing here reaches the database,
//! the mission files, the command, or `--shot`.

use crate::data::Person;
use crate::store::day_of;
use chrono::{Local, NaiveDate};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// Events per day from today, each with its time if it has one.
pub type Week = Vec<Vec<(String, String)>>;
pub enum Word { Week(Result<Week, String>), Weather(String), People(Vec<Known>) }
/// Someone from the Mac's contacts: first and last name as you'd type them, and the name to show.
pub type Known = (String, String, String);

const CALENDAR_EVERY: Duration = Duration::from_secs(5 * 60);
const WEATHER_EVERY: Duration = Duration::from_secs(20 * 60);
/// Weather older than this is no longer worth showing.
const STALE: Duration = Duration::from_secs(2 * 3600);

/// Start looking. `settings` may say `weather: LATITUDE, LONGITUDE`; without it there's no weather.
pub fn watch(settings: &Path) -> Receiver<Word> {
    let (tell, hear) = channel();
    let place = std::fs::read_to_string(settings).ok().and_then(|s| place(&s));
    let people = tell.clone();
    // On its own, because the first time it waits for you to allow it. If you'd rather not, that's fine too.
    std::thread::spawn(move || {
        if let Ok(s) = run(concat!(env!("CARGO_MANIFEST_DIR"), "/contacts/people"), &["list"]) { let _ = people.send(Word::People(read_people(&s))); }
    });
    std::thread::spawn(move || {
        let (mut calendar, mut weather): (Option<(Instant, NaiveDate)>, Option<Instant>) = (None, None);
        let mut fresh: Option<Instant> = None;
        loop {
            let today = day_of(Local::now());
            if calendar.is_none_or(|(at, day)| at.elapsed() > CALENDAR_EVERY || day != today) {
                calendar = Some((Instant::now(), today));
                if tell.send(Word::Week(week(today))).is_err() { return }
            }
            if let Some(p) = place && weather.is_none_or(|at| at.elapsed() > WEATHER_EVERY) {
                weather = Some(Instant::now());
                let now = fetch(p);
                if now.is_some() { fresh = weather }
                if (now.is_some() || fresh.is_none_or(|f| f.elapsed() > STALE)) && tell.send(Word::Weather(now.unwrap_or_default())).is_err() { return }
            }
            std::thread::sleep(Duration::from_secs(10));
        }
    });
    hear
}

fn run(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().into()) }
}

fn week(today: NaiveDate) -> Result<Week, String> {
    // A program of your own goes first. Without any there is no calendar, and nothing to complain about.
    let own = std::env::var("HOME").unwrap_or_default() + "/.local/bin/agenda";
    let Some(program) = [own.as_str(), concat!(env!("CARGO_MANIFEST_DIR"), "/calendar/week")].into_iter().find(|p| Path::new(p).exists()) else { return Ok(vec![vec![]; 7]) };
    run(program, &["week", &today.to_string()]).map(|s| read_week(&s, today))
}
/// Lines of date, time (or nothing), title, with tabs between.
fn read_week(s: &str, today: NaiveDate) -> Week {
    let mut out = vec![vec![]; 7];
    for l in s.lines() {
        let mut parts = l.splitn(3, '\t');
        let (Some(Ok(day)), Some(time), Some(title)) = (parts.next().map(|d| d.parse::<NaiveDate>()), parts.next(), parts.next()) else { continue };
        if let Some(list) = usize::try_from((day - today).num_days()).ok().and_then(|d| out.get_mut(d)) { list.push((title.trim().into(), time.into())) }
    }
    out
}

fn read_people(s: &str) -> Vec<Known> {
    let mut all: Vec<Known> = s.lines().filter_map(|l| {
        let mut parts = l.splitn(3, '\t').map(String::from);
        Some((parts.next()?, parts.next()?, parts.next()?))
    }).filter(|k| !k.0.is_empty()).collect();
    all.sort_by_cached_key(|k| (k.2.to_lowercase(), k.0.clone()));
    all.dedup();
    all
}
/// What to type after the @ for each: the first name, and as much of the last name as it takes to tell them apart.
pub fn handles(known: Vec<Known>, taken: &[String]) -> Vec<Person> {
    let mut used: std::collections::HashSet<String> = taken.iter().cloned().collect();
    known.into_iter().map(|(first, last, name)| {
        let longer = (1..=last.chars().count()).map(|n| format!("{first}-{}", last.chars().take(n).collect::<String>()));
        let numbered = (2..).map(|n| format!("{first}-{n}"));
        let key = std::iter::once(first.clone()).chain(longer).chain(numbered).find(|k| !used.contains(k)).unwrap_or_default();
        used.insert(key.clone());
        Person { key, name }
    }).collect()
}

/// Rounded to a tenth of a degree, about 10 km, so only the area leaves this machine.
fn place(settings: &str) -> Option<(f32, f32)> {
    let (a, b) = settings.lines().find_map(|l| l.strip_prefix("weather:"))?.split_once(',')?;
    let round = |s: &str| s.trim().parse::<f32>().ok().map(|n| (n * 10.0).round() / 10.0);
    Some((round(a)?, round(b)?))
}
fn fetch((lat, lon): (f32, f32)) -> Option<String> {
    let url = format!("https://api.open-meteo.com/v1/forecast?latitude={lat:.1}&longitude={lon:.1}&current=temperature_2m,weather_code");
    read_weather(&run("/usr/bin/curl", &["-sSf", "--max-time", "10", &url]).ok()?)
}
fn read_weather(s: &str) -> Option<String> {
    let now = s.split_once("\"current\":")?.1;
    let number = |name: &str| now.split_once(&format!("\"{name}\":"))?.1.split([',', '}']).next()?.trim().parse::<f32>().ok();
    let sky = match number("weather_code")? as u32 {
        0 => "clear", 1 | 2 => "some clouds", 3 => "cloudy", 45 | 48 => "foggy", 51..=57 => "drizzling", 61..=67 => "raining",
        71..=77 | 85 | 86 => "snowing", 80..=82 => "showers", 95.. => "thunder", _ => "",
    };
    // Adding 0 turns -0 into 0.
    let degrees = format!("{}°", number("temperature_2m")?.round() + 0.0);
    Some(if sky.is_empty() { degrees } else { format!("{degrees} and {sky}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_reads_like_a_sentence() {
        let s = |t: &str, c: u32| format!("{{\"current_units\":{{\"temperature_2m\":\"°C\",\"weather_code\":\"wmo code\"}},\"current\":{{\"time\":\"x\",\"temperature_2m\":{t},\"weather_code\":{c}}}}}");
        assert_eq!(read_weather(&s("0.3", 0)).unwrap(), "0° and clear");
        assert_eq!(read_weather(&s("-0.4", 53)).unwrap(), "0° and drizzling");
        assert_eq!(read_weather(&s("-6.6", 73)).unwrap(), "-7° and snowing");
        assert!(read_weather("{\"error\":true}").is_none());
    }

    #[test]
    fn only_the_area_is_sent() {
        assert_eq!(place("weather: 12.3456, -65.4321\n"), Some((12.3, -65.4)));
        assert_eq!(place("nothing"), None);
    }

    #[test]
    fn everyone_gets_their_own_handle() {
        let known = read_people("ana\tsoto\tAna Soto\nana\tsilva\tAna Silva\nana\tsoto\tAna Soto\nradio\t\tRadio\nbroken\n\tx\tNo first\nana\t\tAna\nゆき\t\tゆき\n");
        let keys: Vec<(String, String)> = handles(known, &["radio".into()]).into_iter().map(|p| (p.key, p.name)).collect();
        let want = [("ana", "Ana"), ("ana-s", "Ana Silva"), ("ana-so", "Ana Soto"), ("radio-2", "Radio"), ("ゆき", "ゆき")];
        assert_eq!(keys.iter().map(|k| (k.0.as_str(), k.1.as_str())).collect::<Vec<_>>(), want);
    }

    #[test]
    fn events_land_on_their_day() {
        let w = read_week("2026-12-25\t19:00\tdinner\n2026-12-27\t\tall day thing\n2027-02-01\t10:00\tlater\nbroken\n", "2026-12-25".parse().unwrap());
        assert_eq!((w[0][0].0.as_str(), w[0][0].1.as_str(), w[2][0].1.as_str()), ("dinner", "19:00", ""));
        assert_eq!(w.iter().map(Vec::len).sum::<usize>(), 2);
    }
}
