//! Where a day comes from, and how each profile behaves. The screen only knows `Source` and `Profile`,
//! so real mission files, or a file that another agent fills from Jira, can replace the samples.

use crate::jump::Known;
use crate::data::{self, Day};
use crate::store::Store;
use std::path::PathBuf;

/// Something you did. Glories go by their reference (`pedal-1`), missions by their key, steps by their text.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// With the steps that were on show, so one that has just arrived isn't finished unseen.
    Closed(String, Option<Vec<String>>),
    /// With the steps that open up again.
    Reopened(String, Vec<String>),
    /// Declined instead of finished. Its steps are left as they are.
    Declined(String),
    Reworded(String, String),
    Sized(String, u32),
    Added { mission: String, text: String, mins: Option<u32>, agent: bool },
    Removed(String),
    Restored(String),
    StepAdded(String, String),
    StepDone(String, String, bool),
    StepReworded(String, String, String),
    /// A line under a glory, as it was and as it is now; empty removes it.
    Detailed(String, String, String),
    Now(String, String),
    About(String, String),
    Status(String, String),
    /// Put away for today, or back.
    Hidden(String, bool),
    Notes(Vec<String>),
    /// A whole new mission: name, key, types, status, repo and about, each as the CLI's `new mission` takes them.
    NewMission { name: String, key: String, types: Vec<String>, status: String, repo: Option<String>, about: Option<String> },
}

pub trait Source {
    fn load(&self) -> Day;
    /// Pass a change on to wherever the day came from; a Jira source would update the ticket here. Gives the
    /// number of an added glory, or what to say if the change can't be made anymore.
    fn send(&self, _change: &Change) -> Result<Option<u32>, String> { Ok(None) }
    /// Wait for a write to really land, so `load` right after it sees it. A new mission's file is
    /// young at first; most sources have nothing to wait for.
    fn settle(&self) {}
    /// Whether others can change the day while it's on screen.
    fn live(&self) -> bool { false }
    /// Whether anything changed since the last look, and whether a new day began.
    fn news(&self) -> (bool, bool) { (false, false) }
    /// What to ask the local model for today's text, if there isn't any yet.
    fn wants_words(&self) -> Option<String> { None }
    /// Keep its answer for the rest of the day.
    fn keep_words(&self, _answer: &str) {}
    /// The agent sessions that worked on a mission.
    fn sessions(&self, _key: &str) -> Vec<Known> { vec![] }
    /// What happened on a mission, oldest first: for a resumed session's "what changed since" message.
    fn history(&self, _key: &str) -> Vec<String> { vec![] }
    /// Remember that a session works on a glory (0 for the mission as a whole), or one of its steps by its text, or forget it.
    fn link(&self, _key: &str, _n: u32, _step: Option<&str>, _agent: &str, _id: &str, _on: bool) -> Result<(), String> { Ok(()) }
    /// Something wrong that you should know about, once.
    fn trouble(&self) -> Option<String> { None }
}

pub struct Profile {
    pub source: Box<dyn Source>,
    /// Whether glories may say that you've done enough for today.
    pub enough: bool,
    /// Hellos by part of the day: morning, afternoon, evening, late.
    pub hellos: [[&'static str; 3]; 4],
}

struct Sample(fn() -> Day);
impl Source for Sample {
    fn load(&self) -> Day {
        (self.0)()
    }
}

/// `home` is the real thing, and `trial` is a place to try things. `demo` and `work` are samples.
pub const NAMES: [&str; 4] = ["home", "work", "demo", "trial"];

/// Where a profile keeps its database and its missions, if it has them.
pub fn places(name: &str) -> Option<(PathBuf, PathBuf)> {
    if !["home", "trial"].contains(&name) { return None }
    let dir = std::env::var_os("GLORIES_DIR").map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share/glories")))?.join(name);
    Some((dir.clone(), dir.join("missions")))
}

/// The very first time there's nothing yet: start with one mission file that shows how it works.
pub fn welcome(name: &str) -> std::io::Result<()> {
    let Some((_, missions)) = places(name).filter(|(_, missions)| name == "home" && !missions.exists() && !missions.with_file_name("cards").exists()) else { return Ok(()) };
    std::fs::create_dir_all(&missions)?;
    std::fs::write(missions.join("glories.md"), include_str!("welcome.md"))
}

pub fn profile(name: &str) -> Result<Profile, String> {
    let home = |source: Box<dyn Source>| Profile { source, enough: true, hellos: data::HOME_HELLOS };
    match name {
        "demo" => Ok(home(Box::new(Sample(data::home)))),
        "work" => Ok(Profile { source: Box::new(Sample(data::work)), enough: false, hellos: data::WORK_HELLOS }),
        _ => match places(name) {
            Some((dir, missions)) => Ok(home(Box::new(Store::open(&dir, &missions, "you")?))),
            None => Err(format!("no profile called {name}. There is {}.", NAMES.join(", "))),
        },
    }
}
