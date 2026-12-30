//! glories: a daily planner. `demo` and `work` are samples; `home` and `trial` keep a database and mission files.

mod canvas;
mod mission;
mod command;
mod data;
mod input;
mod jump;
mod links;
mod metrics;
mod outside;
mod search;
mod source;
mod store;
mod trouble;
mod words;

use canvas::*;
use chrono::{Datelike, Duration as Days, Local, Timelike};
use data::{Mission, When, BYES, DONE, STATUS};
use source::{profile, Change, Profile, NAMES};
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use std::cell::RefCell;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;

const TEXT: u32 = 0xECECEC;
const SOFT: u32 = 0xA9B8BD;
const FAINT: u32 = 0x6F838C;
const NIGHT: u32 = 0x18222A;
const GOLD: u32 = 0xE6CF8C;
const DARK: u32 = 0x12191F;
const PERSON: u32 = 0xE79DBB;
const LINK_COLOR: u32 = 0x7FB8E0;
/// With this many days left, something moves up and says so.
const SOON: i64 = 7;
const NOWHERE: &str = "This one's made up, so there's nowhere to go.";
const OPENING: &str = "One is still opening. Give it a moment.";
fn days(left: i64) -> String { match left { ..0 => "past its date".into(), 0 => "last day".into(), 1 => "1 day left".into(), n => format!("{n} days left") } }

/// The longest a quick win takes, in minutes.
const QUICK: u32 = 15;

/// How often to look for changes made elsewhere.
const LOOK: Duration = Duration::from_secs(1);
const THROW: f32 = 0.42;
const BLOOM: f32 = 1.5;
/// How long a closed glory stays in place before it joins today's list, and how long the gap takes to close.
const LINGER: f32 = 1.5;
const FOLD: f32 = 0.22;
const BYE: f32 = 2.6;
/// Arriving: how long the rings take to open onto the day.
const OPEN: f32 = 0.55;
/// How long a closed mission takes to rise into the light.
const RISE: f32 = 1.5;
/// How long a touch has to sit still before it counts as a long press, not a tap - what a right
/// click is on a screen with neither a button for it nor modifiers.
const LONG_PRESS: f32 = 0.45;

/// Anything a cursor can rest on or an editor can change.
#[derive(PartialEq, Clone, Copy)]
enum Target { Now(usize), About(usize), Glory(usize), Detail(usize, usize), Step(usize, usize), Note(usize), NewGlory(usize), NewStep(usize) }
use Target::*;

/// One row the context menu offers: its key, what it says, and what choosing it runs.
#[derive(Clone, Copy)]
struct MenuItem { key: &'static str, label: &'static str, run: MenuRun }
#[derive(Clone, Copy)]
enum MenuRun {
    /// Run as if this key had been pressed, with the cursor already on the row the menu is for.
    Key(KeyCode, KeyModifiers),
    Copy(Target), Toggle(usize), Delete(usize),
}
/// The right click, long press or `m` menu: the row it's about, what it offers, which is picked,
/// where it was asked to open, and where it actually drew (so a click can land on a row, or
/// outside it to close the menu the way `esc` does).
#[derive(Clone)]
struct Menu { target: Target, items: Vec<MenuItem>, pick: usize, x: i32, y: i32, rect: (i32, i32, i32, i32) }

struct Edit {
    target: Target, text: Vec<char>, cur: usize, pick: usize, wrap: std::cell::Cell<usize>,
    /// The other end of a selection while typing, from shift+arrows, a drag, or a second ctrl+a at the start.
    anchor: Option<usize>,
}

/// One line of the notes: a note, or a point under one. A note and its points share a hue.
#[derive(Clone)]
struct Line { text: String, depth: usize, hue: usize, done: bool }

/// A completion for a reference: what to insert, what it is, its colour, and the glory it names.
struct Hint { insert: String, what: String, c: C, glory: Option<usize> }

/// The `n`-on-the-carousel form: name, key, types, status, repo and about, in that order.
const NEW_FIELDS: usize = 6;
const NF_NAME: usize = 0;
const NF_KEY: usize = 1;
const NF_TYPES: usize = 2;
const NF_STATUS: usize = 3;
const NF_REPO: usize = 4;
const NF_ABOUT: usize = 5;
/// Statuses a new mission can start in.
const NEW_STATUSES: [&str; 5] = ["active", "blocked", "parked", "stalled", "idea"];

/// A new mission on the way: every field as typed, which one has the cursor, and the highlighted suggestion.
struct AddMission {
    fields: [Vec<char>; NEW_FIELDS],
    cur: [usize; NEW_FIELDS],
    field: usize,
    pick: usize,
}
impl Default for AddMission {
    fn default() -> Self { AddMission { fields: Default::default(), cur: [0; NEW_FIELDS], field: 0, pick: 0 } }
}

#[derive(PartialEq, Clone, Copy)]
enum Way { Thrown, Back, Closed }
/// A mission in flight: thrown off the deck, coming back, or closed for good.
struct Flight { mission: usize, at: f32, way: Way, from: (f32, f32) }
/// `first` is the mission that opened the menu; the ones after it only swap.
struct Offer { first: bool, glory: usize, at: f32, leaving: Option<(usize, f32)>, back: bool }
struct Bloom { x: f32, y: f32, at: f32, reach: f32 }
/// `NoteGone` keeps a whole deleted note (and its points) so undo can put it back where it was.
enum Undo { Hidden(usize, usize), Closed(Target), Finished { mission: usize, slot: usize, status: usize }, NoteGone(usize, Vec<Line>) }

struct App {
    profile: Profile,
    /// Where the profile keeps its files. The samples have none.
    dir: Option<std::path::PathBuf>,
    reminder: Option<(usize, String)>,
    hellos: [Option<String>; 4],
    ideas: Vec<(usize, usize, String)>,
    /// The local model that writes the day's text, when to see next whether it's needed, and its answer on the way.
    writer: Option<(String, String)>,
    ask_at: Instant,
    answer: Option<Receiver<Option<String>>>,
    weather: String,
    week: data::Week,
    /// Calendar and weather, as they come in.
    outside: Option<std::sync::mpsc::Receiver<outside::Word>>,
    now: f32,
    missions: Vec<Mission>,
    glories: Vec<data::Glory>,
    people: Vec<data::Person>,
    notes: Vec<Line>,
    hues: usize,
    /// The notes mission: whether it's up, and how far it has come.
    notes_open: bool,
    sheet: f32,
    deck: Vec<usize>,
    /// The one type of mission on show, if you picked one.
    only: Option<String>,
    /// Only the awake missions, or only the napping ones, if you picked a side.
    side: Option<Side>,
    /// When you last picked a focus or a side, and how far the row of choices has unfolded.
    chose: f32,
    row: f32,
    /// Two missions that may be here from the other side: one you just moved there, until you're done with it, and
    /// the one the picked glory belongs to, until you move on.
    kept: Option<usize>,
    guest: Option<usize>,
    /// Missions closed today, and when.
    finished: Vec<(usize, f32)>,
    /// When the help mission came up, if it's up.
    help: Option<f32>,
    /// The hello on the way in, while it shows.
    hi: bool,
    at: usize,
    pos: f32,
    open: bool,
    grow: f32,
    /// The picked glory, always one from the front mission; and since when the deck is due to move to it.
    win: Option<usize>,
    follow: Option<f32>,
    /// Selected row in an open mission.
    cursor: Target,
    /// The glory whose steps you asked to see. They fold away again when the cursor leaves it.
    expanded: Option<usize>,
    edit: Option<Edit>,
    /// A new mission being filled in from the carousel, if the form is up.
    new: Option<AddMission>,
    undo: Vec<Undo>,
    flight: Option<Flight>,
    blooms: Vec<Bloom>,
    said: Option<(String, f32)>,
    offer: Option<Offer>,
    /// Gimmes passed over, the latest last, so they aren't offered first again.
    passed: Vec<String>,
    search: Option<search::Search>,
    bye: Option<(usize, f32)>,
    /// Each mission's top line as shown: how far it's lit, and how much of it is in glory colours.
    lines: Vec<(f32, f32)>,
    /// The furthest each line has been, so adding work never shortens it.
    held: Vec<f32>,
    /// The row the notes start on.
    notes_y: i32,
    /// The source has something newer; and a new day began.
    stale: bool,
    /// A session start/resume in flight, and the link to undo if it fails.
    pending: Option<(std::sync::mpsc::Receiver<Result<String, String>>, Option<(String, u32, Option<String>, String, String)>)>,
    /// The calendar couldn't be read, and you've been told.
    blind: bool,
    morning: bool,
    size: (i32, i32),
    /// Where things were last drawn, so a ring starts from its checkbox.
    spots: Vec<(Target, f32, f32)>,
    /// Every (hyper)link's address shown this frame, by id (so `rich` can tag it without a `&mut self`);
    /// cleared and refilled each `draw`.
    link_hrefs: RefCell<Vec<String>>,
    /// The frame last drawn, kept so a click or tap can be checked against its (hyper)links.
    frame: Option<Canvas>,
    /// A press on the way: where it began, what it landed on, whether it has since moved (past
    /// that, `Up` ends a drag instead of a tap), and, once it has sat still long enough, whether
    /// that already opened a menu - so a later `Up` doesn't also tap.
    press: Option<Press>,
    /// Whether the mouse should be captured right now: off while a jump hands the terminal to
    /// another Zellij tab, on again once that's settled, so the other tab gets a plain mouse.
    mouse_live: bool,
    /// The other end of a row selection in an open mission, from a drag or shift+arrows; the
    /// cursor is the near end. Whole rows, their text as written, never the wrapped screen lines.
    mark: Option<Target>,
    /// The right click, long press or `m` context menu, if one is open.
    menu: Option<Menu>,
    quit: bool,
    swipe: Option<Swipe>,
    /// Where the finger left the card it's throwing.
    thrown_from: (f32, f32),
    /// Where a card let go of short of a throw is coming back from, and since when.
    spring: Option<(f32, f32, f32)>,
    /// The missions' cards as last drawn, as (place in the deck, x, y, width, height), back to front.
    cards: Vec<(usize, i32, i32, i32, i32)>,
}

#[derive(Clone, Copy)]
struct Press { col: i32, row: i32, hit: Option<(Target, bool)>, moved: bool, at: f32, long: bool }

/// A swipe in progress, in cells the finger has travelled. A touch screen and a trackpad report
/// one wheel event a cell and never say when the finger lifts, so a pause stands for letting go.
#[derive(Clone, Copy)]
struct Swipe { col: i32, row: i32, x: i32, y: i32, sideways: Option<bool>, at: f32, turned: i32 }

/// How far, in cells, a card has to be carried sideways or up and down before it's thrown, and
/// how long the finger has to pause to count as lifted.
const THROW_X: i32 = 12;
const THROW_Y: i32 = 5;
const LIFT: f32 = 0.16;
/// How much further a swipe along the deck goes for each card after the first.
const NEXT_CARD: i32 = 28;
const SPRING: f32 = 0.2;

/// What a mission's face tells the screen: where its rows are and where the typing cursor sits.
#[derive(Default)]
struct Marks { spots: Vec<(Target, i32, i32)>, caret: Option<(i32, i32)> }

fn tint(kind: &str) -> C {
    hex(match kind {
        "dev" => 0x7CC4EC,
        "hardware" => 0xE6C08A,
        "machine learning" => 0x8AD6B8,
        "learning" | "on call" => 0xE8A79A,
        "3D printing" => 0xD9A0C0,
        "tickets" | "network" => 0x8FA8F0,
        "people" => 0x8AD6B8,
        _ => 0xB9A5E8,
    })
}
fn accent(p: &Mission) -> C { tint(p.types.first().map_or("", |t| t.as_str())) }
fn note_hue(n: usize) -> C { spectrum(0.1 + n as f32 * 0.17) }
fn ease(t: f32) -> f32 { 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3) }
fn length(mins: u32) -> String {
    match (mins / 60, mins % 60) { (0, 0) => String::new(), (0, m) => format!("{m} min"), (h, 0) => format!("{h} h"), (h, m) => format!("{h} h {m}") }
}
fn count(n: usize) -> String {
    ["none", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"].get(n).map_or(n.to_string(), |s| s.to_string())
}
fn plain(s: &str, c: C) -> Ink { s.chars().map(|ch| (ch, c, 0)).collect() }

/// Pull a size like `15m` or `2h` out of typed text.
fn sized(s: &str) -> (String, Option<u32>) {
    let mut mins = None;
    let kept: Vec<&str> = s.split_whitespace().filter(|w| {
        let (n, by) = if let Some(n) = w.strip_suffix('m') { (n, 1) } else if let Some(n) = w.strip_suffix('h') { (n, 60) } else { return true };
        match n.parse::<u32>() { Ok(n) if n < 1000 => { mins = Some(n * by); false } _ => true }
    }).collect();
    (kept.join(" "), mins)
}

/// The big title's letters, in pixels. The dot on the i is a golf ball and is drawn on its own.
const GIMME: [&[&str]; 5] = [
    &[".#####.", "#######", "##...##", "##.....", "##.####", "##.####", "##...##", "#######", ".#####."],
    &["", "", "", "##", "##", "##", "##", "##", "##"],
    &["", "", "", "#########.", "##########", "##..##..##", "##..##..##", "##..##..##", "##..##..##"],
    &["", "", "", "#########.", "##########", "##..##..##", "##..##..##", "##..##..##", "##..##..##"],
    &["", "", "", ".#####.", "##...##", "#######", "##.....", "##...##", ".#####."],
];
const GIMME_W: i32 = 44;

/// "Gimme" in big glory letters. They hop into place one after the other, then the ball drops onto the i.
/// `x` is in cells, `y` in pixels, and `t` is seconds since it appeared.
fn gimme(cv: &mut Canvas, x: i32, y: i32, t: f32) {
    let mut dot = |px: i32, py: i32, c: C, a: f32| {
        if px >= 0 && px < cv.w && py >= 0 && py < cv.h * 2 {
            let p = &mut cv.px[(py / 2 * cv.w + px) as usize];
            p.half[(py % 2) as usize] = mix(p.half[(py % 2) as usize], c, a);
        }
    };
    // A shape between two pixel rows is shared between them, so slow moves stay smooth.
    let mut place = |px: i32, py: f32, c: C, a: f32| {
        let (row, part) = (py.floor(), py - py.floor());
        dot(px, row as i32, c, a * (1.0 - part));
        if part > 0.0 { dot(px, row as i32 + 1, c, a * part) }
    };
    for shadow in [true, false] {
        let mut left = x;
        for (n, letter) in GIMME.iter().enumerate() {
            let k = ((t - n as f32 * 0.07) / 0.45).clamp(0.0, 1.0) - 1.0;
            // Overshoots a little, then settles.
            let up = 1.0 + 2.7 * k.powi(3) + 1.7 * k.powi(2);
            let (drop, a) = ((1.0 - up) * 7.0, ((k + 1.0) * 3.0).min(1.0));
            for (r, row) in letter.iter().enumerate() {
                for (i, _) in row.char_indices().filter(|c| c.1 == '#') {
                    let px = left + i as i32;
                    let py = (y + r as i32) as f32 + drop;
                    if shadow { place(px, py + 1.0, hex(0x0A0F13), a * 0.8) }
                    else {
                        let c = spectrum(0.04 + (px - x) as f32 / GIMME_W as f32 * 0.8);
                        place(px, py, mix(c, [255.0; 3], 0.38 - r as f32 * 0.045), a);
                    }
                }
            }
            left += letter.last().unwrap().len() as i32 + 2;
        }
    }
    // One drop and two smaller bounces.
    let b = t - 0.55;
    if b > 0.0 {
        let hop = |b: f32, long: f32, high: f32| high * (1.0 - (2.0 * b / long - 1.0).powi(2));
        let high = if b < 0.22 { 10.0 * (1.0 - (b / 0.22).powi(2)) } else if b < 0.46 { hop(b - 0.22, 0.24, 3.0) } else if b < 0.62 { hop(b - 0.46, 0.16, 1.2) } else { 0.0 };
        for (dx, dy, c) in [(0, 0, 0xFFFFFF), (1, 0, 0xF1F5F6), (0, 1, 0xDCE4E7), (1, 1, 0xB9C6CC)] {
            place(x + 9 + dx, (y + dy) as f32 - high, hex(c), 1.0);
        }
    }
}

/// How long the row of focuses stays open after you last picked one.
const CHOOSE: f32 = 2.0;
/// How many focuses show the rest of the time.
const FEW: usize = 4;
/// Awake and napping: the eye icons that come with Nerd Fonts, which Ghostty has built in.
const EYE: &str = "\u{ea70}";
const SHUT: &str = "\u{eae7}";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Side { Awake, Napping }

impl App {
    fn new(profile: Profile) -> Self {
        let day = profile.source.load();
        let deck = (0..day.missions.len()).filter(|&p| !day.missions[p].hidden && day.missions[p].status != DONE).collect();
        let finished = day.missions.iter().enumerate().filter_map(|(p, o)| Some((p, o.closed?))).collect();
        let mut app = App {
            hellos: day.hellos, ideas: day.ideas, writer: None, ask_at: Instant::now(), answer: None,
            profile, reminder: day.reminder, weather: day.weather, week: day.week, outside: None, dir: None, notes: vec![], hues: 0, glories: day.glories, people: day.people,
            notes_open: false, sheet: 0.0, only: None, side: None, chose: -9.0, row: 0.0, kept: None, guest: None, finished, help: None, hi: true,
            now: 0.0, deck, missions: day.missions, at: 0, pos: -0.6,
            open: false, grow: 0.0, win: None, follow: None, cursor: Now(0), expanded: None, edit: None, new: None, undo: vec![], flight: None, blooms: vec![],
            said: None, offer: None, passed: vec![], search: None, bye: None, lines: vec![], held: vec![], notes_y: 0, stale: false, blind: false, morning: false, size: (0, 0), spots: vec![],
            link_hrefs: RefCell::new(vec![]), frame: None, press: None, swipe: None, thrown_from: (0.0, 0.0), spring: None, cards: vec![], mouse_live: true, mark: None, menu: None, quit: false, pending: None,
        };
        app.take_notes(&day.notes);
        app.held = (0..app.missions.len()).map(|p| app.share(p).max(app.missions[p].held)).collect();
        app.lines = (0..app.missions.len()).map(|p| app.line(p)).collect();
        app.pick_front();
        app
    }

    fn part(hour: u32) -> usize { match hour { 5..=11 => 0, 12..=17 => 1, 18..=22 => 2, _ => 3 } }

    fn closed(&self) -> usize { self.glories.iter().filter(|i| i.done.is_some_and(|d| self.today(d))).count() }
    /// How much of a mission's work is done, 0 to 1. Finished steps count toward their glory. Declined work
    /// doesn't count either way.
    fn share(&self, p: usize) -> f32 {
        let glories: Vec<usize> = self.mission_glories(p).into_iter().filter(|&i| !self.glories[i].declined).collect();
        let done: f32 = glories.iter().map(|&i| {
            let steps = &self.glories[i].steps;
            let finished = steps.iter().filter(|s| s.done.is_some()).count() as f32;
            match self.glories[i].done {
                Some(_) => 1.0,
                // A glory is only all done once it's marked done itself.
                None => 0.9 * finished / steps.len().max(1) as f32,
            }
        }).sum();
        done / glories.len().max(1) as f32
    }
    /// Where a mission's top line is heading. Only a mission with nothing left gets the full length and the glory colours.
    fn line(&self, p: usize) -> (f32, f32) {
        let share = self.share(p);
        if share >= 1.0 { (1.0, 1.0) } else { (share.max(self.held[p]).min(0.94), 0.0) }
    }
    /// Every small thing on the deck, of the picked type. Napping missions count as much as awake ones: the two take
    /// turns, and so do the missions, so a small thing can bring any of them back.
    fn small(&self) -> Vec<usize> {
        let mut seen: Vec<(usize, usize, usize)> = vec![];
        // One per mission is enough: its first glory with the fewest days left.
        let mut first: Vec<(usize, i64, usize)> = vec![];
        for (i, it) in self.glories.iter().enumerate().filter(|(_, it)| it.done.is_none() && !it.declined) {
            let Some(d) = it.left.filter(|d| *d <= SOON) else { continue };
            match first.iter_mut().find(|f| f.0 == it.mission) { Some(f) => if d < f.1 { *f = (it.mission, d, i) }, None => first.push((it.mission, d, i)) }
        }
        let runs_out = |i: usize| first.iter().find(|f| f.2 == i).map(|f| f.1);
        let mut out: Vec<_> = (0..self.glories.len()).filter(|&i| {
            let it = &self.glories[i];
            // Declined work is never a little glory to pick off.
            !it.declined && (it.quick || runs_out(i).is_some()) && self.fits(it.mission) && it.done.is_none_or(|d| self.now - d < LINGER || self.today(d))
        }).map(|i| {
            let p = self.glories[i].mission;
            let at = seen.iter().position(|s| s.0 == p).unwrap_or_else(|| {
                let rank = seen.iter().filter(|s| self.awake(s.0) == self.awake(p)).count();
                seen.push((p, rank, 0));
                seen.len() - 1
            });
            seen[at].2 += 1;
            // What runs out goes first, whatever its size.
            ((runs_out(i).unwrap_or(i64::MAX), seen[at].2, seen[at].1, !self.awake(p)), i)
        }).collect();
        out.sort();
        out.into_iter().map(|o| o.1).collect()
    }
    /// Quick wins on show: open ones, and closed ones still having their moment.
    fn wins(&self) -> Vec<usize> {
        self.small().into_iter().filter(|&i| self.glories[i].done.is_none_or(|d| self.now - d < LINGER)).collect()
    }
    fn open_wins(&self) -> Vec<usize> { self.wins().into_iter().filter(|&i| self.glories[i].done.is_none()).collect() }
    fn picked_win(&self) -> Option<usize> { self.win.filter(|i| self.open_wins().contains(i)) }

    fn left_on(&self, p: usize) -> Vec<usize> { self.mission_glories(p).into_iter().filter(|&i| self.glories[i].done.is_none() && !self.glories[i].declined).collect() }
    /// What space finishes on the main screen: the picked glory, or the only thing left on the front mission.
    fn within_reach(&self) -> Option<usize> {
        self.picked_win().or_else(|| match self.left_on(*self.shown().get(self.at)?)[..] { [only] => Some(only), _ => None })
    }

    /// After the missions moved: pick a glory from the front mission, or none if it has none.
    fn pick_front(&mut self) {
        let front = self.shown().get(self.at).copied();
        let here = |i: &usize| Some(self.glories[*i].mission) == front;
        self.win = self.picked_win().filter(here).or_else(|| self.open_wins().into_iter().find(here));
        self.follow = None;
    }
    /// After the pick moved: bring its mission to the front.
    fn follow_pick(&mut self) {
        self.follow = None;
        let mission = self.picked_win().map(|i| self.glories[i].mission);
        self.host(mission.filter(|&p| !self.near(p)).or(self.guest.filter(|&g| Some(g) == mission)));
        if let Some(at) = self.shown().iter().position(|&p| Some(p) == mission) {
            self.at = at;
            // Go whichever way round is shorter.
            let n = self.shown().len() as f32;
            self.pos += ((self.at as f32 - self.pos) / n).round() * n;
        }
    }
    /// One mission over. The deck goes round at both ends.
    fn turn(&mut self, by: i32) {
        let n = self.shown().len() as i32;
        if n < 2 { return }
        let to = self.at as i32 + by;
        self.at = to.rem_euclid(n) as usize;
        self.pos += (self.at as i32 - to) as f32;
        if self.guest != Some(self.shown()[self.at]) { self.host(None) }
    }
    /// Let a mission from the other side join in, or see the last one off. The front mission stays where it is.
    fn host(&mut self, guest: Option<usize>) {
        if self.guest == guest { return }
        let front = self.shown().get(self.at).copied();
        self.guest = guest;
        let shown = self.shown();
        let at = shown.iter().position(|&p| Some(p) == front).unwrap_or(self.at.min(shown.len().saturating_sub(1)));
        self.pos += at as f32 - self.at as f32;
        self.at = at;
    }
    /// How far a mission is from the middle of the screen, going round whichever way is shorter.
    fn away(&self, i: usize, n: usize) -> f32 {
        let (d, n) = (i as f32 - self.pos, n as f32);
        // The front mission belongs where it's heading, also with only two missions.
        if i == self.at { d } else { d - (d / n).round() * n }
    }
    /// Finished a while ago, or declined: sunk below the open glories, with no moment of its own for the latter.
    fn sunk(&self, i: usize) -> bool { self.glories[i].declined || self.glories[i].done.is_some_and(|d| self.now - d > LINGER) }
    /// A mission's glories as its card lists them: what's finished or declined sinks below the open ones, finished work after its moment.
    fn mission_glories(&self, p: usize) -> Vec<usize> {
        let mut glories: Vec<usize> = (0..self.glories.len()).filter(|&i| self.glories[i].mission == p).collect();
        glories.sort_by_key(|&i| self.sunk(i));
        glories
    }
    fn id(&self, i: usize) -> String { format!("{}-{}", self.missions[self.glories[i].mission].key, self.glories[i].n) }
    /// Awake is what you're working on. Waiting, resting and someday all count as napping.
    fn awake(&self, p: usize) -> bool { self.missions[p].status == 0 }
    /// Whether a mission is on the side you're looking at.
    fn near(&self, p: usize) -> bool {
        self.side.is_none_or(|s| self.awake(p) == (s == Side::Awake)) || [self.kept, self.guest].contains(&Some(p))
    }
    /// Still on the deck, and of the picked type.
    fn fits(&self, p: usize) -> bool {
        self.deck.contains(&p) && self.only.as_ref().is_none_or(|t| self.missions[p].types.contains(t))
    }
    /// Whether there are both awake and napping missions to tell apart.
    fn sides(&self) -> bool {
        self.deck.iter().any(|&p| self.awake(p)) && self.deck.iter().any(|&p| !self.awake(p))
    }
    /// Whether a mission belongs on screen: still on the deck, on this side, and of the picked type.
    fn shows(&self, p: usize) -> bool {
        self.near(p) && self.fits(p)
    }
    fn shown(&self) -> Vec<usize> { self.deck.iter().copied().filter(|&p| self.shows(p)).collect() }
    /// Every type among the missions on this side of the deck.
    fn types(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let live = |t: &String| self.deck.iter().any(|&p| self.near(p) && self.missions[p].types.contains(t));
        // In mission order, so the names keep their places as missions come and go.
        for t in self.missions.iter().flat_map(|p| &p.types) { if !out.contains(t) && live(t) { out.push(t.clone()) } }
        out
    }
    /// Every repo already named on a mission, in mission order, each once.
    fn repos(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for r in self.missions.iter().filter_map(|m| m.repo.as_ref()) { if !out.contains(r) { out.push(r.clone()) } }
        out
    }
    /// The one type behind today's exaltations, when there are several and they all share one.
    fn greeting_type(&self) -> Option<String> {
        let done: Vec<&data::Glory> = self.glories.iter().filter(|g| g.done.is_some_and(|d| self.today(d))).collect();
        if done.len() < 2 { return None }
        let mut all: Vec<String> = vec![];
        for g in &done { for t in &self.missions[g.mission].types { if !all.contains(t) { all.push(t.clone()) } } }
        all.into_iter().find(|t| done.iter().all(|g| self.missions[g.mission].types.contains(t)))
    }
    /// Everything, only what's awake, only what's napping. The picked type stays if there's any of it.
    fn turn_over(&mut self) {
        self.chose = self.now;
        if self.side.is_none() && !self.sides() {
            return self.say(if self.deck.iter().any(|&p| self.awake(p)) { "Nothing is napping." } else { "Nothing is awake right now." });
        }
        (self.kept, self.guest) = (None, None);
        self.side = match self.side { None => Some(Side::Awake), Some(Side::Awake) if self.sides() => Some(Side::Napping), _ => None };
        if self.only.as_ref().is_some_and(|t| !self.types().contains(t)) { self.only = None }
        (self.at, self.pos, self.open) = (0, -0.8, false);
        self.pick_front();
    }
    /// Make sure a mission is on show, whatever was picked.
    fn reveal(&mut self, p: usize) {
        if !self.near(p) { self.side = None }
        if !self.shows(p) { self.only = None }
    }
    /// Done with a mission that changed sides: let it go there.
    fn let_go(&mut self) {
        let Some(p) = self.kept.take() else { return };
        if self.near(p) { return }
        let name = self.missions[p].name.clone();
        self.say(if self.awake(p) { format!("{name} is awake again.") } else { format!("{name} is napping now.") });
        if !self.deck.iter().any(|&p| self.near(p)) { self.side = None }
        self.at = self.at.min(self.shown().len().saturating_sub(1));
        self.pos = self.at as f32;
    }
    fn pick_type(&mut self, only: Option<String>) {
        self.chose = self.now;
        if self.only == only { return }
        self.only = only;
        (self.kept, self.guest) = (None, None);
        (self.at, self.pos, self.open) = (0, -0.8, false);
        self.pick_front();
    }
    /// Pass a change on. If it can't be made anymore, say why and show how things really are.
    fn send(&mut self, c: Change) -> Option<u32> {
        match self.profile.source.send(&c) {
            Ok(n) => n,
            Err(why) => { self.stale = true; self.say(why); None }
        }
    }
    /// Look for changes made elsewhere. Says whether there were any.
    fn look(&mut self) -> bool {
        let (news, morning) = self.profile.source.news();
        self.stale |= news;
        self.morning |= morning;
        let trouble = self.profile.source.trouble();
        let mut said = trouble.is_some();
        while let Some(word) = self.outside.as_ref().and_then(|o| o.try_recv().ok()) {
            said = true;
            match word {
                outside::Word::Weather(w) => self.weather = w,
                outside::Word::People(known) => {
                    let taken: Vec<String> = self.missions.iter().map(|p| p.key.clone()).collect();
                    self.people = outside::handles(known, &taken);
                }
                outside::Word::Week(Ok(w)) => { self.week = w.into_iter().map(|e| (e, String::new())).collect(); self.blind = false }
                // Once is enough; the calendar is tried again every few minutes.
                outside::Word::Week(Err(e)) => if !std::mem::replace(&mut self.blind, true) { trouble::note("calendar", &e); self.say(format!("No calendar: {e}")) },
            }
        }
        if let Some(t) = trouble { self.say(t) }
        self.ask();
        // Not under your hands: whatever you're typing gets finished first.
        if !self.stale || self.edit.is_some() || self.notes_open || self.bye.is_some() { return said }
        self.stale = false;
        let day = self.profile.source.load();
        self.refresh(day);
        true
    }

    /// Have today's text written if there's none yet. If that doesn't work out, the built-in text does for now.
    fn ask(&mut self) {
        match self.answer.as_ref().map(|a| a.try_recv()) {
            Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(Some(text))) => { self.profile.source.keep_words(&text); self.stale = true; self.answer = None }
            Some(_) => { trouble::note("words", "the local model gave no usable text"); self.answer = None; self.ask_at = Instant::now() + Duration::from_secs(30 * 60) }
            None => {}
        }
        if self.ask_at > Instant::now() { return }
        self.ask_at = Instant::now() + Duration::from_secs(60);
        if let Some(to) = &self.writer && let Some(q) = self.profile.source.wants_words() { self.answer = Some(words::ask(to.clone(), q)) }
    }

    /// Take in a new version of the day. Things are matched by name and number, so the screen stays where it was.
    fn refresh(&mut self, day: data::Day) {
        let morning = std::mem::take(&mut self.morning);
        let front = self.shown().get(self.at).map(|&p| self.missions[p].key.clone());
        // Before the first load there are no missions yet, so the starting cursor `Now(0)` points at nothing.
        let find_mission = |p: usize| { let key = &self.missions.get(p)?.key; day.missions.iter().position(|o| o.key == *key) };
        let glory = |i: usize| {
            let old = self.glories.get(i)?;
            let p = find_mission(old.mission)?;
            day.glories.iter().position(|o| o.mission == p && o.n == old.n)
        };
        let step = |i: usize, k: usize| {
            let to = glory(i)?;
            Some((to, day.glories[to].steps.iter().position(|s| s.text == self.glories[i].steps[k].text)?))
        };
        let target = |t: Target| Some(match t {
            Now(p) => Now(find_mission(p)?), About(p) => About(find_mission(p)?), Glory(i) => Glory(glory(i)?),
            Step(i, k) => { let (i, k) = step(i, k)?; Step(i, k) }
            Detail(i, k) => { let i = glory(i)?; if k >= self.glories[i].detail.len() { return None } Detail(i, k) }
            NewGlory(p) => NewGlory(find_mission(p)?), NewStep(i) => NewStep(glory(i)?), Note(n) => Note(n),
        });
        let undo = self.undo.iter().filter_map(|u| Some(match u {
            Undo::Hidden(slot, p) => Undo::Hidden(*slot, find_mission(*p)?),
            Undo::Closed(t) => Undo::Closed(target(*t)?),
            Undo::Finished { mission, slot, status } => Undo::Finished { mission: find_mission(*mission)?, slot: *slot, status: *status },
            Undo::NoteGone(n, lines) => Undo::NoteGone(*n, lines.clone()),
        })).collect();
        let (win, cursor) = (self.win.and_then(glory), target(self.cursor));
        let expanded = self.expanded.and_then(glory);
        let (kept, guest) = (self.kept.and_then(find_mission), self.guest.and_then(find_mission));
        let offer = self.offer.take().and_then(|o| Some(Offer { glory: glory(o.glory)?, leaving: o.leaving.and_then(|l| Some((glory(l.0)?, l.1))), ..o }));
        let flight = self.flight.take().and_then(|f| Some(Flight { mission: find_mission(f.mission)?, ..f }));
        let spots = self.spots.iter().filter_map(|s| Some((target(s.0)?, s.1, s.2))).collect();
        let was = |key: &str| self.missions.iter().position(|o| o.key == key);
        let lines: Vec<_> = day.missions.iter().map(|p| was(&p.key).map(|i| self.lines[i])).collect();
        let on = |p: &Mission| !p.hidden && p.status != DONE;
        let mut deck: Vec<usize> = if morning { vec![] } else { self.deck.iter().filter_map(|&p| find_mission(p)).filter(|&p| on(&day.missions[p])).collect() };
        deck.extend((0..day.missions.len()).filter(|&p| on(&day.missions[p])).filter(|p| !deck.contains(p)).collect::<Vec<_>>());
        let finished = (0..day.missions.len()).filter_map(|p| {
            let ago = day.missions[p].closed?;
            let known = self.finished.iter().find(|f| find_mission(f.0) == Some(p)).map(|f| f.1).filter(|_| !morning);
            Some((p, known.unwrap_or(self.now + ago)))
        }).collect();
        // What was already done keeps its time; what someone else finished just now gets its moment.
        let mut glories = day.glories;
        for it in &mut glories {
            let old = self.glories.iter().find(|o| o.n == it.n && self.missions[o.mission].key == day.missions[it.mission].key);
            let time = |new: Option<f32>, old: Option<Option<f32>>| match (new, old) {
                (Some(_), Some(Some(t))) if !morning => Some(t),
                (Some(_), Some(None)) => Some(self.now),
                (Some(t), _) => Some(self.now + t),
                (None, _) => None,
            };
            it.done = time(it.done, old.map(|o| o.done));
            for s in &mut it.steps { s.done = time(s.done, old.and_then(|o| o.steps.iter().find(|p| p.text == s.text)).map(|s| s.done)) }
        }
        (self.undo, self.win, self.offer, self.flight, self.spots, self.deck, self.finished) = (undo, win, offer, flight, spots, deck, finished);
        (self.glories, self.missions, self.reminder) = (glories, day.missions, day.reminder);
        (self.hellos, self.ideas) = (day.hellos, day.ideas);
        if self.outside.is_none() { (self.weather, self.week, self.people) = (day.weather, day.week, day.people) }
        (self.kept, self.guest, self.expanded) = (kept, guest, expanded);
        self.take_notes(&day.notes);
        self.held = (0..self.missions.len()).map(|p| self.share(p).max(self.missions[p].held)).collect();
        self.lines = lines.into_iter().enumerate().map(|(p, l)| l.unwrap_or_else(|| self.line(p))).collect();
        let shown = self.shown();
        match shown.iter().position(|&p| Some(&self.missions[p].key) == front.as_ref()) {
            Some(at) => { self.pos += at as f32 - self.at as f32; self.at = at }
            None => { self.at = self.at.min(shown.len().saturating_sub(1)); self.open = false }
        }
        if self.picked_win().is_none() && self.follow.is_none() { self.pick_front() }
        match cursor { Some(c) => self.cursor = c, None => self.home() }
    }

    fn take_notes(&mut self, notes: &[String]) {
        let old = std::mem::take(&mut self.notes);
        for n in notes {
            let text = n.trim_start();
            let depth = (n.len() - text.len()) / 2;
            let (done, text) = match text.strip_prefix("[x] ") { Some(t) => (true, t), None => (false, text) };
            let hue = old.iter().find(|o| o.text == text).map(|o| o.hue).unwrap_or_else(|| { self.hues += 1; self.hues });
            self.notes.push(Line { text: text.into(), depth, hue, done });
        }
        self.tidy();
    }
    /// How long ago the planner's day began, in seconds.
    fn since_dawn() -> f32 {
        let t = Local::now() - Days::minutes(crate::store::day_start());
        t.num_seconds_from_midnight() as f32
    }
    fn today(&self, at: f32) -> bool { at >= self.now - Self::since_dawn() }

    /// Rows of an open mission: its two texts, its glories, and the steps of a glory you've expanded.
    fn rows(&self, p: usize) -> Vec<Target> {
        let mut rows = vec![Now(p), About(p)];
        for i in self.mission_glories(p) {
            rows.push(Glory(i));
            // The lines under it can be edited once they're on show.
            if self.unfolded(i) { rows.extend((0..self.glories[i].detail.len()).map(|k| Detail(i, k))) }
            if self.stepped(i) { rows.extend((0..self.glories[i].steps.len()).map(|k| Step(i, k))) }
        }
        rows
    }
    fn unfolded(&self, i: usize) -> bool {
        matches!(self.cursor, Glory(n) | Detail(n, _) | Step(n, _) if n == i)
    }
    /// Whether a glory's steps are on show. They're hidden until you ask.
    fn stepped(&self, i: usize) -> bool {
        matches!(self.cursor, Step(n, _) if n == i) || (matches!(self.cursor, Glory(n) | Detail(n, _) if n == i) && self.expanded == Some(i))
    }
    /// The picked glory on an open mission, if it has steps to show or hide.
    fn with_steps(&self) -> Option<usize> { self.current().filter(|&i| self.open && !self.glories[i].steps.is_empty()) }
    fn fold(&mut self, i: usize, show: bool) {
        self.expanded = show.then_some(i);
        if !show { self.cursor = Glory(i) }
    }
    /// What Enter does on an open mission's row under the cursor, and what tapping it again does
    /// too: show or hide a glory's steps, add the first one if it has none yet, fold a step's
    /// list away, or edit the tagline or about.
    fn enter_open(&mut self) {
        if let Detail(..) = self.cursor { return self.start(self.cursor) }
        if let Some(i) = self.with_steps() { return self.fold(i, !self.stepped(i)) }
        if let Glory(i) = self.cursor { return self.start(NewStep(i)) }
        self.start(self.cursor)
    }
    /// The span of rows a drag, shift+arrows or ctrl+a have marked, as indices into `rows(p)`.
    fn marked_range(&self, p: usize) -> Option<(usize, usize)> {
        let mark = self.mark?;
        let rows = self.rows(p);
        let a = rows.iter().position(|&r| r == mark)?;
        let b = rows.iter().position(|&r| r == self.cursor)?;
        Some((a.min(b), a.max(b)))
    }
    /// Whether this row is inside the marked span, for the highlight it's drawn with.
    fn row_marked(&self, p: usize, t: Target) -> bool {
        let Some((a, b)) = self.marked_range(p) else { return false };
        self.rows(p).iter().position(|&r| r == t).is_some_and(|i| (a..=b).contains(&i))
    }
    /// The marked rows' own text, as written (never the wrapped screen lines), one per line.
    fn marked_text(&self, p: usize) -> Option<String> {
        let (a, b) = self.marked_range(p)?;
        let rows = self.rows(p);
        Some(rows[a..=b].iter().filter_map(|&t| self.target_text(t)).collect::<Vec<_>>().join("\n"))
    }
    /// Being on a step keeps them open; leaving the glory folds them.
    fn settle_steps(&mut self) {
        match self.cursor {
            Step(i, _) => self.expanded = Some(i),
            _ if self.expanded != self.current() => self.expanded = None,
            _ => {}
        }
    }
    /// Put the cursor of the front mission on the picked glory if it's there, or else on its first open glory.
    fn home(&mut self) {
        if let Some(&p) = self.shown().get(self.at) {
            let picked = self.picked_win().filter(|&i| self.glories[i].mission == p);
            let first = || self.mission_glories(p).into_iter().find(|&i| self.glories[i].done.is_none());
            self.cursor = picked.or_else(first).map_or(Now(p), Glory);
        }
    }

    fn tick(&mut self, dt: f32) {
        self.now += dt;
        if self.swipe.is_some_and(|s| self.now - s.at >= LIFT) { self.lift() }
        if self.spring.is_some_and(|s| self.now - s.2 > SPRING) { self.spring = None }
        // Held still past `LONG_PRESS` without having moved yet: the same menu a right click opens.
        if let Some(p) = self.press {
            if !p.moved && !p.long && self.menu.is_none() && self.now - p.at > LONG_PRESS {
                if let Some((t, _)) = p.hit { self.open_menu(t, p.col, p.row) }
                if let Some(pr) = &mut self.press { pr.long = true }
            }
        }
        if let Some((rx, link)) = &self.pending {
            if let Ok(to) = rx.try_recv() {
                if to.is_err() && let Some((key, n, step, name, id)) = link {
                    let _ = self.profile.source.link(&key, *n, step.as_deref(), &name, &id, false);
                }
                self.pending = None;
                self.mouse_live = true;
                self.jumped(to);
            }
        }
        let go = |v: &mut f32, to: f32, speed: f32| {
            *v += (to - *v) * (1.0 - (-dt * speed).exp());
            if (to - *v).abs() < 0.004 { *v = to }
        };
        go(&mut self.pos, self.at as f32, 9.0);
        go(&mut self.grow, self.open as u8 as f32, 11.0);
        go(&mut self.sheet, self.notes_open as u8 as f32, 11.0);
        go(&mut self.row, (self.now - self.chose < CHOOSE) as u8 as f32, 9.0);
        if self.now > OPEN { self.hi = false }
        for p in 0..self.lines.len() {
            self.held[p] = self.held[p].max(self.share(p));
            let (far, glory) = self.line(p);
            go(&mut self.lines[p].0, far, 4.0);
            // The colours arrive once the line has reached the end.
            if glory == 0.0 || self.lines[p].0 > 0.97 { go(&mut self.lines[p].1, glory, 2.5) }
        }
        let now = self.now;
        self.blooms.retain(|b| now - b.at < BLOOM);
        if self.flight.as_ref().is_some_and(|f| now - f.at > if f.way == Way::Closed { RISE } else { THROW }) { self.flight = None }
        if let Some(o) = &mut self.offer {
            if o.leaving.is_some_and(|l| now - l.1 > THROW) { o.leaving = None }
        }
        if self.follow.is_some_and(|at| now - at > LINGER) { self.follow_pick() }
        // A finished glory sinks to the bottom of its mission. The cursor stays up here, on the next open one.
        if self.open && self.edit.is_none() && let Glory(i) | Step(i, _) = self.cursor
            && self.glories[i].done.is_some_and(|d| now - d > LINGER && now - dt - d <= LINGER) {
            let left = self.left_on(self.glories[i].mission);
            if let Some(&to) = left.iter().find(|&&o| o > i).or(left.last()) { self.cursor = Glory(to); self.settle_steps() }
        }
        if self.bye.is_some_and(|b| now - b.1 > BYE) { self.quit = true }
    }

    fn moving(&self) -> bool {
        let fresh = |d: Option<f32>| d.is_some_and(|d| self.now - d < LINGER + 1.0);
        self.pos != self.at as f32
            || self.swipe.is_some()
            || self.spring.is_some()
            || self.press.is_some_and(|p| !p.moved && !p.long)
            || self.grow != self.open as u8 as f32
            || (0..self.lines.len()).any(|p| self.lines[p] != self.line(p))
            || self.bye.is_some()
            || self.hi
            || self.follow.is_some()
            || self.row > 0.0 || self.now - self.chose < CHOOSE
            || self.help.is_some_and(|at| self.now - at < 0.6)
            || self.sheet != self.notes_open as u8 as f32
            || self.finished.iter().any(|f| self.now - f.1 < 1.2)
            || !self.blooms.is_empty()
            || self.flight.is_some()
            || self.search.as_ref().is_some_and(|s| self.now - s.at < 0.6)
            || self.offer.as_ref().is_some_and(|o| self.now - o.at < if o.first { 1.6 } else { 0.8 } || o.leaving.is_some())
            || self.said.as_ref().is_some_and(|s| self.now - s.1 < 1.0)
            || self.glories.iter().any(|i| fresh(i.done) || i.steps.iter().any(|s| fresh(s.done)))
    }

    /// Say how going somewhere else went.
    fn jumped(&mut self, to: Result<String, String>) { self.said = Some((to.unwrap_or_else(|e| e), self.now)) }
    /// The glory the cursor is on, or the one its step belongs to.
    fn current(&self) -> Option<usize> { match self.cursor { Glory(i) | Detail(i, _) | Step(i, _) => Some(i), _ => None } }
    /// The job the current glory is for, or the mission as a whole if none is picked.
    fn job(&self, p: usize) -> jump::Job {
        let key = self.missions[p].key.clone();
        let glory = |i: usize| {
            let it = &self.glories[i];
            jump::Glory {
                id: format!("{key}-{}", it.n), n: it.n, text: it.text.clone(), detail: it.detail.clone(),
                steps: it.steps.iter().map(|s| (s.text.clone(), s.done.is_some())).collect(),
            }
        };
        let open = self.left_on(p).into_iter().map(glory).collect();
        let glory = self.current().map(glory);
        // Only set when the cursor sits on a step, so a session can be pinned to it rather than the whole glory.
        let step = if let Step(i, k) = self.cursor { self.glories[i].steps.get(k).map(|s| s.text.clone()) } else { None };
        let name = glory.as_ref().map_or_else(|| self.missions[p].name.clone(), |g| store::name(&key, g.n, step.as_deref().unwrap_or(&g.text)));
        jump::Job { key, mission: self.missions[p].name.clone(), about: self.missions[p].about.clone(), name, glory, open, step }
    }
    /// Pick up the last session on the current glory, or on the mission as a whole if no glory is picked.
    fn pick_up(&mut self, p: usize) {
        let Some(dir) = &self.dir else { return self.say(NOWHERE) };
        if self.pending.is_some() { return self.say(OPENING) }
        let job = self.job(p);
        let known = self.known(&job);
        let history = self.profile.source.history(&job.key);
        let dir = dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(jump::resume(&dir, &known, &job, &history)); });
        self.mouse_live = false;
        self.pending = Some((rx, None));
    }
    /// The sessions that count for this job.
    fn known(&self, job: &jump::Job) -> Vec<jump::Known> {
        let n = job.glory.as_ref().map_or(0, |g| g.n);
        let mut known = self.profile.source.sessions(&job.key);
        // A mission without a session of its own goes on with the last one on any of its glories.
        if n > 0 || known.iter().any(|k| k.0 == 0) { known.retain(|k| k.0 == n) }
        // A glory without a session of its own goes on with the last one on any of its steps, and the other way round.
        if job.step.is_some() || known.iter().any(|k| k.1.is_none()) { known.retain(|k| k.1 == job.step) }
        known
    }
    /// Open the repo in your editor. In ph, its chat takes up the job's last session, or starts one with the handoff.
    fn edit_repo(&mut self, p: usize) {
        let Some(dir) = self.dir.clone() else { return self.say(NOWHERE) };
        if self.pending.is_some() { return self.say(OPENING) }
        let job = self.job(p);
        let saved = if jump::in_ph() { jump::saved(&self.known(&job)) } else { None };
        // Nothing to start on a glory that's finished or declined.
        let over = self.current().is_some_and(|i| self.glories[i].done.is_some() || self.glories[i].declined);
        if !jump::in_ph() || (saved.is_none() && over) {
            self.mouse_live = false;
            let to = jump::repo(&dir, &job.key);
            self.mouse_live = true;
            return self.jumped(to)
        }
        let (chat, link) = match saved {
            Some(id) => (jump::Chat::Resume(id), None),
            None => {
                let (_, id) = match jump::plan(&dir, &job.key) { Ok(to) => to, Err(e) => return self.jumped(Err(e)) };
                let (key, n, step) = (job.key.clone(), job.glory.as_ref().map_or(0, |g| g.n), job.step.clone());
                if let Err(e) = self.profile.source.link(&key, n, step.as_deref(), "omp", &id, true) { return self.jumped(Err(e)) }
                (jump::Chat::Start(id.clone()), Some((key, n, step, "omp".to_string(), id)))
            }
        };
        let history = self.profile.source.history(&job.key);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(jump::chat(&dir, &job, &chat, &history)); });
        self.mouse_live = false;
        self.pending = Some((rx, link));
    }
    /// Start an agent on the current glory, or on the mission as a whole if none is picked, with the mission to go by.
    fn begin(&mut self, p: usize) {
        let Some(dir) = &self.dir else { return self.say(NOWHERE) };
        if self.pending.is_some() { return self.say(OPENING) }
        if let Some(i) = self.current() {
            if self.glories[i].done.is_some() { return self.say("That one's done already.") }
            if self.glories[i].declined { return self.say("That one's declined. d takes it back.") }
        }
        let job = self.job(p);
        let (key, n, step) = (job.key.clone(), job.glory.as_ref().map_or(0, |g| g.n), job.step.clone());
        let dir = dir.clone();
        let (agent, id) = match jump::plan(&dir, &key) { Ok(to) => to, Err(e) => return self.jumped(Err(e)) };
        let name = agent.split(' ').next().unwrap_or("").to_string();
        if let Err(e) = self.profile.source.link(&key, n, step.as_deref(), &name, &id, true) { return self.jumped(Err(e)) }
        let link = (key.clone(), n, step.clone(), name.clone(), id.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || { let _ = tx.send(jump::start(&dir, &job, &agent, &id)); });
        self.mouse_live = false;
        self.pending = Some((rx, Some(link)));
    }
    fn say(&mut self, s: impl Into<String>) { self.said = Some((s.into(), self.now)) }

    /// Send a change that others may have made impossible. Says whether they did.
    fn stopped(&mut self, c: Change) -> bool {
        let was = std::mem::take(&mut self.stale);
        self.send(c);
        let stopped = self.stale;
        self.stale |= was;
        stopped
    }

    // ── Closing things ─────────────────────────────────────────────────────

    fn close(&mut self, t: Target) {
        let now = self.now;
        match t {
            Glory(i) if self.glories[i].done.is_none() => {
                let seen = self.glories[i].steps.iter().map(|s| s.text.clone()).collect();
                if self.stopped(Change::Closed(self.id(i), Some(seen))) { return }
                self.glories[i].done = Some(now);
                self.glories[i].declined = false;
                for s in &mut self.glories[i].steps { s.done.get_or_insert(now); }
            }
            Step(i, k) if self.glories[i].steps[k].done.is_none() => {
                self.glories[i].steps[k].done = Some(now);
                if self.stopped(Change::StepDone(self.id(i), self.glories[i].steps[k].text.clone(), true)) { return }
            }
            Glory(_) | Step(..) => return self.reopen(t),
            _ => return,
        }
        let (x, y) = self.spots.iter().rev().find(|s| s.0 == t).map_or((self.size.0 as f32 / 2.0, self.size.1 as f32), |s| (s.1, s.2));
        let reach = if matches!(t, Glory(_)) { 62.0 } else { 20.0 };
        self.blooms.push(Bloom { x, y, at: now, reach });
        self.undo.push(Undo::Closed(t));
        let (Glory(i) | Step(i, _)) = t else { return };
        let it = &self.glories[i];
        if let Step(..) = t {
            if it.steps.iter().all(|s| s.done.is_some()) && it.done.is_none() {
                self.say(format!("That was the last step of #{}.", self.id(i)));
            }
            return;
        }
        let name = it.done_name.clone().unwrap_or_else(|| format!("“{}”", cut(&self.bare(&it.text), 40)));
        let (p, yours) = (it.mission, it.yours);
        let mission = self.missions[p].name.clone();
        let left = || self.glories.iter().filter(|o| o.mission == p && o.done.is_none() && !o.declined);
        // Only say something when there is something true worth saying.
        if self.glories.iter().all(|o| !o.quick || o.done.is_some() || o.declined) {
            let big = self.glories.iter().filter(|o| o.done.is_none() && !o.declined).count();
            if self.profile.enough || big == 0 { self.say("That's all the small things. Go make some music.") }
            else { self.say(format!("That's all the small things. There's still {} bigger to pick from.", if big == 1 { "one thing".into() } else { format!("{} things", count(big)) })) }
        } else if left().count() == 0 {
            self.say(format!("{name} is done, and that was the last open thing on {mission}."));
        } else if yours && !left().any(|o| o.yours) {
            self.say(format!("{name} is done, so nothing on {mission} is waiting on you now."));
        }
    }

    /// Say you've decided not to do it. Unlike finishing, its steps are left as they are.
    fn decline(&mut self, t: Target) {
        let Glory(i) = t else { return };
        if self.glories[i].declined {
            // Taken back by hand, so there's nothing left to undo.
            if matches!(self.undo.last(), Some(Undo::Closed(u)) if *u == t) { self.undo.pop(); }
            return self.reopen(t);
        }
        if self.glories[i].done.is_some() { return }
        if self.stopped(Change::Declined(self.id(i))) { return }
        self.glories[i].declined = true;
        self.undo.push(Undo::Closed(t));
    }

    fn reopen(&mut self, t: Target) {
        match t {
            Glory(i) if self.glories[i].declined => {
                self.glories[i].declined = false;
                self.send(Change::Reopened(self.id(i), vec![]));
            }
            Glory(i) => {
                let was = self.glories[i].done.take();
                let mut open = vec![];
                for s in &mut self.glories[i].steps { if s.done == was { s.done = None; open.push(s.text.clone()) } }
                self.send(Change::Reopened(self.id(i), open));
            }
            Step(i, k) => {
                self.glories[i].steps[k].done = None;
                self.glories[i].done = None;
                self.send(Change::StepDone(self.id(i), self.glories[i].steps[k].text.clone(), false));
            }
            _ => {}
        }
        // Taking something back is the one thing that shortens the line.
        if let Glory(i) | Step(i, _) = t {
            let p = self.glories[i].mission;
            self.held[p] = self.share(p);
        }
    }

    /// Close a whole mission. Everything on it has to be finished first.
    fn finish(&mut self, p: usize) {
        let name = self.missions[p].name.clone();
        // Declined glories don't block a close: their steps are left as they are, not finished.
        let left = self.glories.iter().filter(|i| i.mission == p && !i.declined && (i.done.is_none() || i.steps.iter().any(|s| s.done.is_none()))).count();
        if left > 0 {
            let mut n = count(left);
            n[..1].make_ascii_uppercase();
            let things = if left == 1 { "thing" } else { "things" };
            return self.say(format!("{n} {things} to finish on {name} before it can close."));
        }
        if self.stopped(Change::Status(self.missions[p].key.clone(), STATUS[DONE].into())) { return }
        let slot = self.deck.iter().position(|&d| d == p).unwrap_or(0);
        self.undo.push(Undo::Finished { mission: p, slot, status: self.missions[p].status });
        self.missions[p].status = DONE;
        self.finished.push((p, self.now));
        self.flight = Some(Flight { mission: p, at: self.now, way: Way::Closed, from: (0.0, 0.0) });
        let (w, h) = self.size;
        let middle = if w >= 100 { (w - (w * 3 / 10).clamp(32, 44)) as f32 / 2.0 } else { w as f32 / 2.0 };
        self.blooms.push(Bloom { x: middle, y: h as f32 * 0.9, at: self.now, reach: 120.0 });
        self.blooms.push(Bloom { x: middle, y: h as f32 * 0.9, at: self.now + 0.18, reach: 90.0 });
        self.remove_mission(p);
        self.say(format!("{name} is finished. All of it."));
    }

    /// Take a mission off the deck; the next one slides over into the gap.
    fn remove_mission(&mut self, p: usize) {
        self.deck.retain(|&d| d != p);
        (self.kept, self.guest) = (None, None);
        self.open = false;
        let n = self.shown().len();
        self.pos = if self.at < n { self.at as f32 - 0.7 } else { self.at as f32 };
        self.at = self.at.min(n.saturating_sub(1));
        self.pick_front();
    }

    fn return_mission(&mut self, p: usize, slot: usize) {
        self.deck.insert(slot.min(self.deck.len()), p);
        self.reveal(p);
        self.at = self.shown().iter().position(|&d| d == p).unwrap_or(0);
        self.pos = self.at as f32;
        self.flight = Some(Flight { mission: p, at: self.now, way: Way::Back, from: (0.0, 0.0) });
        self.pick_front();
        self.home();
    }

    /// The next small thing after `from`, or the one before it, going round at the ends.
    fn next_offer(&self, from: Option<usize>, back: bool) -> Option<usize> {
        let mut small: Vec<usize> = self.small().into_iter().filter(|&i| self.glories[i].yours && self.glories[i].done.is_none() && (1..=QUICK).contains(&self.glories[i].mins)).collect();
        // What's been passed over goes to the back, the latest last.
        small.sort_by_key(|&i| self.passed.iter().position(|id| *id == self.id(i)).map_or(0, |at| at + 1));
        let n = small.len();
        let Some(here) = small.iter().position(|&i| Some(i) == from) else { return small.first().copied() };
        if n < 2 { None } else { Some(small[(here + if back { n - 1 } else { 1 }) % n]) }
    }

    fn pass(&mut self, i: usize) {
        let id = self.id(i);
        self.passed.retain(|p| *p != id);
        self.passed.push(id);
    }

    fn leave(&mut self) {
        let clock = Local::now();
        let late = clock.hour() >= 21 || clock.hour() < 5;
        let fits: Vec<usize> = (0..BYES.len()).filter(|&i| match BYES[i].3 {
            When::Any => true, When::Night => late, When::Did => self.closed() > 0,
        }).collect();
        self.bye = Some((fits[clock.timestamp_subsec_micros() as usize % fits.len()], self.now));
    }

    // ── Typing ─────────────────────────────────────────────────────────────

    fn start(&mut self, target: Target) {
        let text: Vec<char> = match target {
            Now(p) => self.missions[p].now.chars().collect(),
            About(p) => self.missions[p].about.chars().collect(),
            Glory(i) => self.glories[i].text.chars().collect(),
            Step(i, k) => self.glories[i].steps[k].text.chars().collect(),
            Detail(i, k) => self.glories[i].detail[k].chars().collect(),
            Note(n) => self.notes[n].text.chars().collect(),
            _ => vec![],
        };
        if let NewStep(i) = target { self.expanded = Some(i) }
        self.mark = None;
        self.edit = Some(Edit { cur: text.len(), target, text, pick: 0, wrap: Default::default(), anchor: None });
    }

    /// Keep what was typed. Anything left empty stays as it was, except a tagline, about or line under a
    /// glory, which can be cleared.
    fn keep(&mut self) {
        let Some(e) = self.edit.take() else { return };
        let typed = e.text.iter().collect::<String>().trim().to_string();
        if typed.is_empty() && !matches!(e.target, Now(_) | About(_) | Detail(..)) { return }
        match e.target {
            Now(p) => { self.missions[p].now = typed.clone(); self.send(Change::Now(self.missions[p].key.clone(), typed)); }
            About(p) => { self.missions[p].about = typed.clone(); self.send(Change::About(self.missions[p].key.clone(), typed)); }
            Step(i, k) => {
                let was = std::mem::replace(&mut self.glories[i].steps[k].text, typed.clone());
                if was != typed { self.send(Change::StepReworded(self.id(i), was, typed)); }
            }
            Note(n) => self.notes[n].text = typed,
            Detail(i, k) => {
                let was = self.glories[i].detail[k].clone();
                if was == typed { return }
                if typed.is_empty() {
                    self.glories[i].detail.remove(k);
                    self.cursor = Glory(i);
                } else {
                    self.glories[i].detail[k] = typed.clone();
                }
                self.send(Change::Detailed(self.id(i), was, typed));
            }
            Glory(i) => {
                let (text, mins) = sized(&typed);
                let it = &mut self.glories[i];
                let new = !text.is_empty() && text != it.text;
                if new { it.text = text.clone(); it.done_name = None }
                if let Some(m) = mins { it.mins = m; it.quick = m <= QUICK || !it.yours }
                if new { self.send(Change::Reworded(self.id(i), text)); }
                if let Some(m) = mins { self.send(Change::Sized(self.id(i), m)); }
            }
            NewGlory(p) => {
                let (text, mins) = sized(&typed);
                if text.is_empty() { return }
                let n = self.mission_glories(p).iter().map(|&i| self.glories[i].n).max().unwrap_or(0) + 1;
                self.glories.push(data::Glory {
                    mission: p, n, text, detail: vec![], done_name: None, mins: mins.unwrap_or(0), yours: true,
                    quick: mins.is_some_and(|m| m <= QUICK), done: None, declined: false, steps: vec![], left: None,
                });
                let i = self.glories.len() - 1;
                self.cursor = Glory(i);
                let (mission, text) = (self.missions[p].key.clone(), self.glories[i].text.clone());
                if let Some(n) = self.send(Change::Added { mission, text, mins, agent: false }) { self.glories[i].n = n }
            }
            NewStep(i) => {
                self.glories[i].steps.push(data::Step { text: typed.clone(), done: None });
                self.glories[i].done = None;
                self.send(Change::StepAdded(self.id(i), typed));
                self.cursor = Step(i, self.glories[i].steps.len() - 1);
            }
        }
    }

    /// Open glories that share words with the line being typed, best match first.
    fn related(&self) -> Vec<usize> {
        const DULL: [&str; 14] = ["the", "and", "for", "with", "that", "this", "about", "from", "into", "some", "have", "one", "ask", "get"];
        let Some(e) = &self.edit else { return vec![] };
        let line = e.text.iter().collect::<String>().to_lowercase();
        let words: Vec<&str> = line.split(' ').filter(|w| !w.starts_with('#'))
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
            .filter(|w| w.chars().count() > 2 && !DULL.contains(w)).collect();
        let mut hits: Vec<(usize, usize)> = (0..self.glories.len()).filter(|&i| self.glories[i].done.is_none() && !line.contains(&format!("#{}", self.id(i)))).map(|i| {
            let p = &self.missions[self.glories[i].mission];
            let about = format!("{} {} {} {}", self.glories[i].text, p.name, p.key, p.types.join(" ")).to_lowercase();
            (words.iter().filter(|w| about.split(|c: char| !c.is_alphanumeric()).any(|a| a.starts_with(**w))).count(), i)
        }).filter(|h| h.0 > 0).collect();
        hits.sort_by_key(|h| std::cmp::Reverse(h.0));
        hits.into_iter().map(|h| h.1).take(5).collect()
    }

    fn hint(&self, i: usize) -> Hint {
        let p = self.glories[i].mission;
        Hint { insert: format!("#{}", self.id(i)), what: self.bare(&self.glories[i].text), c: accent(&self.missions[p]), glory: Some(i) }
    }

    /// Completions for the `@mission` or `#mission`/`#glory` being typed, and where it starts.
    fn suggest(&self) -> (usize, Vec<Hint>) {
        let Some(e) = &self.edit else { return (0, vec![]) };
        let from = e.text[..e.cur].iter().rposition(|&c| c == ' ').map_or(0, |i| i + 1);
        let word: String = e.text[from..e.cur].iter().collect::<String>().to_lowercase();
        let mut out = vec![];
        if let Some(q) = word.strip_prefix('@') {
            for p in &self.missions {
                if p.key.contains(q) || p.name.to_lowercase().contains(q) {
                    out.push(Hint { insert: format!("@{}", p.key), what: p.name.clone(), c: accent(p), glory: None });
                }
            }
            let mut who: Vec<Hint> = self.people.iter().filter(|p| p.key.contains(q) || p.name.to_lowercase().contains(q))
                .map(|p| Hint { insert: format!("@{}", p.key), what: p.name.clone(), c: hex(PERSON), glory: None }).collect();
            // Names that start with what was typed come first, and people always get a place in the list.
            let late = |h: &Hint| !h.insert[1..].starts_with(q);
            out.sort_by_key(late);
            who.sort_by_key(late);
            out.truncate(5 - who.len().min(2));
            out.extend(who);
            out.sort_by_key(late);
        } else if let Some(q) = word.strip_prefix('#') {
            let near = self.related();
            let mut hits: Vec<usize> = (0..self.glories.len()).filter(|&i| self.id(i).contains(q) || self.glories[i].text.to_lowercase().contains(q)).collect();
            hits.sort_by_key(|&i| (self.glories[i].done.is_some(), !near.contains(&i), !self.id(i).starts_with(q)));
            out.extend(hits.into_iter().map(|i| self.hint(i)));
            // Missions follow the glories; a mission's key can end in a number just like a glory's id,
            // but `resolve` always answers for the glory first, so typing one never lands on the other.
            for p in &self.missions {
                if p.key.contains(q) || p.name.to_lowercase().contains(q) {
                    out.push(Hint { insert: format!("#{}", p.key), what: p.name.clone(), c: accent(p), glory: None });
                }
            }
        }
        if out.iter().any(|o| o.insert == word) { out.clear() }
        out.truncate(5);
        (from, out)
    }

    // ── New mission ────────────────────────────────────────────────────────

    /// `n` on the carousel: a blank form, no card needed.
    fn open_new_mission(&mut self) { self.new = Some(AddMission::default()) }

    /// Up to 5 suggestions for the focused field: the derived key, known types, the statuses a new
    /// mission can start in, or a repo already named on another mission. Name and about are free
    /// text, so they offer nothing.
    fn new_hints(&self) -> Vec<String> {
        let Some(f) = &self.new else { return vec![] };
        let text: String = f.fields[f.field].iter().collect();
        match f.field {
            NF_KEY => {
                let name: String = f.fields[NF_NAME].iter().collect::<String>().trim().to_string();
                if name.is_empty() { return vec![] }
                match store::key_for(&name) {
                    Ok(derived) if derived != text => vec![derived],
                    _ => vec![],
                }
            }
            NF_TYPES => {
                let q = text.rsplit([' ', ',']).next().unwrap_or("").to_lowercase();
                if q.is_empty() { return vec![] }
                self.types().into_iter().filter(|t| t.to_lowercase().contains(&q) && t.to_lowercase() != q).take(5).collect()
            }
            NF_STATUS => {
                let q = text.to_lowercase();
                NEW_STATUSES.iter().filter(|s| s.starts_with(&q) && **s != q).map(|s| s.to_string()).take(5).collect()
            }
            NF_REPO => {
                let q = text.to_lowercase();
                if q.is_empty() { return vec![] }
                self.repos().into_iter().filter(|r| r.to_lowercase().contains(&q) && r.to_lowercase() != q).take(5).collect()
            }
            _ => vec![],
        }
    }

    fn new_key(&mut self, k: KeyCode, m: KeyModifiers) {
        use KeyCode::*;
        let hints = self.new_hints();
        let Some(f) = self.new.as_mut() else { return };
        match k {
            Esc => { self.new = None }
            Down if !hints.is_empty() => f.pick = (f.pick + 1) % hints.len(),
            Up if !hints.is_empty() => f.pick = (f.pick + hints.len() - 1) % hints.len(),
            BackTab => { f.field = (f.field + NEW_FIELDS - 1) % NEW_FIELDS; f.pick = 0; }
            Down => { f.field = (f.field + 1) % NEW_FIELDS; f.pick = 0; }
            Up => { f.field = (f.field + NEW_FIELDS - 1) % NEW_FIELDS; f.pick = 0; }
            // A highlighted suggestion is taken first, then the field moves on either way.
            Tab => {
                if !hints.is_empty() {
                    let done: Vec<char> = hints[f.pick.min(hints.len() - 1)].chars().collect();
                    if f.field == NF_TYPES {
                        let from = f.fields[NF_TYPES].iter().rposition(|&c| c == ' ' || c == ',').map_or(0, |i| i + 1);
                        f.fields[NF_TYPES].splice(from.., done);
                    } else {
                        f.fields[f.field] = done;
                    }
                    f.cur[f.field] = f.fields[f.field].len();
                }
                f.field = (f.field + 1) % NEW_FIELDS;
                f.pick = 0;
            }
            Enter if f.field + 1 < NEW_FIELDS => { f.field += 1; f.pick = 0; }
            Enter => self.create_new_mission(),
            _ => {
                let (text, cur) = (&mut f.fields[f.field], &mut f.cur[f.field]);
                if input::edit(text, cur, k, m) { f.pick = 0 }
            }
        }
    }

    /// What was typed, trimmed; `None` for a field left empty.
    fn new_text(&self, field: usize) -> Option<String> {
        let f = self.new.as_ref()?;
        let s: String = f.fields[field].iter().collect::<String>().trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    /// Make the mission the form describes. A name is the only thing it needs; everything else
    /// falls back the same way `store::new_mission` does. The form stays up to let a mistake, like
    /// a duplicate key, be fixed; it closes once the mission is really there.
    fn create_new_mission(&mut self) {
        let Some(name) = self.new_text(NF_NAME) else { self.say("a mission needs a name"); return };
        let key = match self.new_text(NF_KEY) {
            Some(k) => k,
            None => match store::key_for(&name) {
                Ok(k) => k,
                Err(e) => { self.say(e); return }
            }
        };
        let types = self.new_text(NF_TYPES).map_or(vec![], |s| s.split([' ', ',']).map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect());
        let status = self.new_text(NF_STATUS).unwrap_or_else(|| "idea".into());
        let repo = self.new_text(NF_REPO);
        let about = self.new_text(NF_ABOUT);
        // `send` collapses Ok and Err into the same `None`, so the result is matched here
        // instead, to tell a real failure (stay on the form) from a plain Ok(None) (done).
        if let Err(why) = self.profile.source.send(&Change::NewMission { name: name.clone(), key: key.clone(), types, status, repo, about }) {
            self.stale = true;
            self.say(why);
            return;
        }
        self.profile.source.settle();
        self.stale = true;
        let day = self.profile.source.load();
        self.refresh(day);
        if let Some(p) = self.missions.iter().position(|m| m.key == key) {
            self.new = None;
            self.bring_to_front(p);
            self.say(format!("{} is on the deck.", self.missions[p].name));
        }
    }

    /// Bring a mission to the front of the deck, on show whatever side or type was picked.
    fn bring_to_front(&mut self, p: usize) {
        self.side = None;
        self.only = None;
        self.deck.retain(|&d| d != p);
        self.deck.insert(0, p);
        self.at = 0;
        self.pos = 0.0;
        self.pick_front();
    }

    // ── Notes ──────────────────────────────────────────────────────────────

    fn open_notes(&mut self) {
        self.hues += 1;
        self.notes.insert(0, Line { text: String::new(), depth: 0, hue: self.hues, done: false });
        self.notes_open = true;
        self.start(Note(0));
    }

    fn close_notes(&mut self) {
        self.edit = None;
        self.notes_open = false;
        for n in &mut self.notes { n.text = n.text.trim().into() }
        // A pending delete's spot has to move with it, or undo would put the note back in the wrong place.
        let gone: Vec<bool> = self.notes.iter().map(|n| n.text.is_empty()).collect();
        for u in &mut self.undo { if let Undo::NoteGone(n, _) = u { *n -= gone[..*n].iter().filter(|&g| *g).count() } }
        self.notes.retain(|n| !n.text.is_empty());
        self.tidy();
        let line = |n: &Line| "  ".repeat(n.depth) + if n.done { "[x] " } else { "" } + &n.text;
        self.send(Change::Notes(self.notes.iter().map(line).collect()));
    }

    /// No point sits more than one level under the line above it, and points take their note's hue.
    fn tidy(&mut self) {
        let (mut above, mut hue) = (None::<usize>, 0);
        for n in &mut self.notes {
            n.depth = n.depth.min(above.map_or(0, |d| d + 1));
            if n.depth == 0 { hue = n.hue } else { n.hue = hue }
            above = Some(n.depth);
        }
    }

    /// Move a line and everything under it to another level.
    fn indent(&mut self, n: usize, to: usize) {
        let was = self.notes[n].depth;
        let to = if n == 0 { 0 } else { to.min(self.notes[n - 1].depth + 1).min(3) };
        let end = (n + 1..self.notes.len()).find(|&k| self.notes[k].depth <= was).unwrap_or(self.notes.len());
        for l in &mut self.notes[n..end] { l.depth = (l.depth + to).saturating_sub(was).min(3) }
        if to == 0 && was > 0 { self.hues += 1; self.notes[n].hue = self.hues }
        self.tidy();
    }

    fn note_key(&mut self, k: KeyCode, n: usize) {
        use KeyCode::*;
        let Some(e) = &self.edit else { return };
        let (cur, text) = (e.cur, e.text.clone());
        self.notes[n].text = text.iter().collect();
        let depth = self.notes[n].depth;
        let blank = text.iter().all(|&c| c == ' ');
        match k {
            // At the start of a line tab makes a sub-point; anywhere else, or when it can't, it puts the mission away.
            Tab if cur == 0 && n > 0 && depth < 3 && depth <= self.notes[n - 1].depth => self.indent(n, depth + 1),
            Tab => self.close_notes(),
            BackTab => self.indent(n, depth.saturating_sub(1)),
            Enter if blank => if depth > 0 { self.indent(n, depth - 1) },
            Enter => {
                self.notes[n].text = text[..cur].iter().collect();
                // Under a note that has points, the new line becomes its first point.
                let depth = if self.notes.get(n + 1).is_some_and(|l| l.depth > depth) { depth + 1 } else { depth };
                let hue = if depth > 0 { self.notes[n].hue } else { self.hues += 1; self.hues };
                self.notes.insert(n + 1, Line { text: text[cur..].iter().collect::<String>().trim_start().into(), depth, hue, done: false });
                self.start(Note(n + 1));
                self.edit.as_mut().unwrap().cur = 0;
            }
            // At the start of a line: step out a level first, then join the line above.
            Backspace if depth > 0 => self.indent(n, depth - 1),
            Backspace if n > 0 => {
                let at = self.notes[n - 1].text.chars().count();
                let rest = self.notes.remove(n).text;
                self.notes[n - 1].text += &rest;
                self.tidy();
                self.start(Note(n - 1));
                self.edit.as_mut().unwrap().cur = at;
            }
            Backspace if blank && self.notes.len() > 1 => { self.notes.remove(0); self.tidy(); self.start(Note(0)) }
            Up if n > 0 => self.start(Note(n - 1)),
            Down if n + 1 < self.notes.len() => self.start(Note(n + 1)),
            Esc => self.close_notes(),
            _ => {}
        }
    }

    /// Tick a note or a point off, or take it back. Ticking a note ticks its points too.
    fn toggle_note(&mut self, n: usize) {
        let depth = self.notes[n].depth;
        let done = !self.notes[n].done;
        let end = if depth == 0 { (n + 1..self.notes.len()).find(|&k| self.notes[k].depth <= depth).unwrap_or(self.notes.len()) } else { n + 1 };
        for l in &mut self.notes[n..end] { l.done = done }
    }

    /// Delete a note and every point under it, keeping them so undo can bring them back.
    fn delete_note(&mut self, n: usize) {
        let depth = self.notes[n].depth;
        let end = (n + 1..self.notes.len()).find(|&k| self.notes[k].depth <= depth).unwrap_or(self.notes.len());
        let gone: Vec<Line> = self.notes.drain(n..end).collect();
        if self.notes.is_empty() { self.hues += 1; self.notes.push(Line { text: String::new(), depth: 0, hue: self.hues, done: false }) }
        self.tidy();
        self.undo.push(Undo::NoteGone(n, gone));
        self.start(Note(n.min(self.notes.len() - 1)));
    }

    // ── Keys ───────────────────────────────────────────────────────────────

    fn type_key(&mut self, k: KeyCode, m: KeyModifiers) {
        use KeyCode::*;
        let (from, hints) = self.suggest();
        let e = self.edit.as_mut().unwrap();
        let wrap = e.wrap.get();
        let ctrl = m.contains(KeyModifiers::CONTROL);
        // Shift+arrows grow a selection from wherever the cursor was instead of just moving it.
        if hints.is_empty() && m == KeyModifiers::SHIFT && matches!(k, Left | Right | Up | Down | Home | End) {
            e.anchor.get_or_insert(e.cur);
            if matches!(k, Up | Down) { input::vertical(&e.text, &mut e.cur, k == Down, wrap); }
            else { input::edit(&mut e.text, &mut e.cur, k, KeyModifiers::NONE); }
            e.pick = 0;
            return;
        }
        // Ctrl+a already goes to the start (see `input::edit`); pressed again once there, it takes everything.
        if ctrl && k == Char('a') && e.cur == 0 && !e.text.is_empty() {
            e.anchor = Some(e.text.len());
            e.cur = 0;
            return;
        }
        // Ctrl+c/x copy the selection, or the whole line with nothing marked; x also deletes it.
        if ctrl && matches!(k, Char('c') | Char('x')) {
            let marked = e.anchor.is_some();
            let (lo, hi) = e.anchor.map_or((0, e.text.len()), |a| (a.min(e.cur), a.max(e.cur)));
            let picked: String = e.text[lo..hi].iter().collect();
            if k == Char('x') && marked && lo < hi { e.text.drain(lo..hi); e.cur = lo; e.anchor = None }
            copy_to_clipboard(&picked);
            return;
        }
        // Any other key drops a selection; typing or deleting takes it with it instead of one character.
        if let Some(a) = e.anchor.take() {
            let (lo, hi) = (a.min(e.cur), a.max(e.cur));
            if lo < hi && matches!(k, Char(_) | Backspace | Delete) {
                e.text.drain(lo..hi);
                e.cur = lo;
                if matches!(k, Backspace | Delete) { e.pick = 0; return }
            }
        }
        if input::edit(&mut e.text, &mut e.cur, k, m) { e.pick = 0; return }
        // At the start or end of a line, the modifier picks what the key means there; see note_key.
        let (start, end, ctrl) = (e.cur == 0, e.cur == e.text.len(), m.contains(KeyModifiers::CONTROL));
        // Up and Down move through wrapped text first; only past its top or bottom do they cycle hints or change note.
        if matches!(k, Up | Down) && hints.is_empty() && input::vertical(&e.text, &mut e.cur, k == Down, wrap) { return }
        match k {
            Down if !hints.is_empty() => e.pick = (e.pick + 1) % hints.len(),
            Up if !hints.is_empty() => e.pick = (e.pick + hints.len() - 1) % hints.len(),
            Tab | Enter if !hints.is_empty() => {
                let done: Vec<char> = format!("{} ", hints[e.pick.min(hints.len() - 1)].insert).chars().collect();
                let len = done.len();
                e.text.splice(from..e.cur, done);
                e.cur = from + len;
                e.pick = 0;
            }
            _ => match (e.target, k) {
                // ctrl+d at the end ticks it off; ctrl+⌫ at the start takes the whole note, points and all.
                (Note(n), Char('d')) if ctrl && end => self.toggle_note(n),
                (Note(n), Backspace) if ctrl && start => self.delete_note(n),
                // ctrl+u (what cmd+⌫ usually sends) already cleared the line; once it's empty it joins the one above.
                (Note(n), Char('u')) if ctrl && start => self.note_key(Backspace, n),
                (Note(n), _) => self.note_key(k, n),
                (_, Enter) => self.keep(),
                (_, Esc) => self.edit = None,
                _ => {}
            },
        }
    }

    fn key(&mut self, k: KeyCode, ctrl: bool) { self.press(k, if ctrl { KeyModifiers::CONTROL } else { KeyModifiers::NONE }) }

    /// Pasted text goes into whatever is being typed, as text.
    fn paste(&mut self, s: &str) {
        if let Some(e) = &mut self.edit {
            if let Some(a) = e.anchor.take() {
                let (lo, hi) = (a.min(e.cur), a.max(e.cur));
                if lo < hi { e.text.drain(lo..hi); e.cur = lo; }
            }
            input::insert(&mut e.text, &mut e.cur, s); e.pick = 0
        }
        else if let Some(search) = &mut self.search { search.paste(s) }
    }

    /// A key with the modifiers the terminal sent with it.
    fn press(&mut self, k: KeyCode, m: KeyModifiers) {
        self.act(k, m);
        self.settle_steps();
    }
    fn act(&mut self, k: KeyCode, m: KeyModifiers) {
        use KeyCode::*;
        if self.bye.is_some() { self.quit = true; return }
        if self.menu.is_some() { return self.menu_key(k) }
        if self.new.is_some() { return self.new_key(k, m) }
        // Typing cuts the hello short.
        if self.hi { self.hi = false; self.now = self.now.max(OPEN) }
        if self.help.take().is_some() { return }
        // Don't keep a key waiting for the deck.
        if self.follow.is_some() { self.follow_pick() }
        // While typing, a question mark is just a question mark, unless a note is still empty.
        let asks = match &self.edit { None => self.search.is_none(), Some(e) => matches!(e.target, Note(_)) && e.text.is_empty() };
        if k == F(1) || (k == Char('?') && asks) { self.help = Some(self.now); return }
        if self.edit.is_some() { return self.type_key(k, m) }
        if self.search.is_some() { return self.search_key(k, m) }
        if let Some(o) = &self.offer {
            let glory = o.glory;
            match k {
                Char('q') | Esc => { self.offer = None; self.pass(glory) }
                Char(' ') => { self.offer = None; self.close(Glory(glory)); self.pick_front() }
                Enter => { self.offer = None; self.go(Glory(glory)) }
                Right | Left | Char('g' | 'l' | 'h') => {
                    let back = matches!(k, Left | Char('h'));
                    if !back { self.pass(glory) }
                    if let Some(next) = self.next_offer(Some(glory), back) {
                        self.offer = Some(Offer { first: false, glory: next, at: self.now, leaving: Some((glory, self.now)), back });
                    }
                }
                _ => {}
            }
            return;
        }
        let shown = self.shown();
        let mission = shown.get(self.at).copied();
        match k {
            Char('q') => return self.leave(),
            Char('/') => return self.search = Some(search::Search::new(self.now)),
            Char('g') => return match self.next_offer(None, false) {
                Some(glory) => self.offer = Some(Offer { first: true, glory, at: self.now, leaving: None, back: false }),
                None if self.profile.enough => self.say("Nothing small is left. That's a good day."),
                None => self.say("Nothing small is left."),
            },
            Char('z') => return self.turn_over(),
            Char('n') if !self.open => return self.open_new_mission(),
            Char('m') => {
                let t = if self.open { Some(self.cursor) } else { self.picked_win().map(Glory).or(mission.map(Now)) };
                if let Some(t) = t { let (x, y) = self.spot_of(t); self.open_menu(t, x, y) }
                return;
            }
            Char('f' | 'F') => {
                // All, then each type in turn.
                let types = self.types();
                let here = self.only.as_ref().and_then(|t| types.iter().position(|o| o == t)).map_or(0, |i| i + 1);
                let n = types.len() + 1;
                let to = (here + if k == Char('f') { 1 } else { n - 1 }) % n;
                return self.pick_type(if to == 0 { None } else { Some(types[to - 1].clone()) });
            }
            Char(d @ '0'..='9') => {
                let to = d as usize - '0' as usize;
                if to == 0 { self.pick_type(None) } else if let Some(t) = self.types().get(to - 1) { self.pick_type(Some(t.clone())) }
                return;
            }
            // On an open mission these show and hide steps first, and only then turn to another mission.
            Right | Char('l') if let Some(i) = self.with_steps() && !self.stepped(i) => return self.fold(i, true),
            Left | Char('h') if let Some(i) = self.with_steps() && self.stepped(i) => return self.fold(i, false),
            Right | Char('l') => { self.turn(1); self.pick_front(); return self.home() }
            Left | Char('h') => { self.turn(-1); self.pick_front(); return self.home() }
            Char('u') => return match self.undo.pop() {
                Some(Undo::Hidden(slot, mission)) => { self.send(Change::Hidden(self.missions[mission].key.clone(), false)); self.return_mission(mission, slot) }
                Some(Undo::Finished { mission, slot, status }) => {
                    self.missions[mission].status = status;
                    self.finished.retain(|f| f.0 != mission);
                    self.send(Change::Status(self.missions[mission].key.clone(), STATUS[status].into()));
                    self.return_mission(mission, slot);
                }
                Some(Undo::Closed(t)) => {
                    self.reopen(t);
                    if let (Glory(i), false) = (t, self.open) {
                        self.reveal(self.glories[i].mission);
                        self.win = Some(i); self.follow_pick() }
                }
                Some(Undo::NoteGone(n, gone)) => {
                    let at = n.min(self.notes.len());
                    self.notes.splice(at..at, gone);
                    self.tidy();
                    self.notes_open = true;
                    self.start(Note(at));
                }
                None => {}
            },
            _ => {}
        }
        match (k, mission) {
            (Char('x'), Some(mission)) => {
                let slot = self.deck.iter().position(|&d| d == mission).unwrap_or(0);
                self.send(Change::Hidden(self.missions[mission].key.clone(), true));
                self.undo.push(Undo::Hidden(slot, mission));
                self.flight = Some(Flight { mission, at: self.now, way: Way::Thrown, from: std::mem::take(&mut self.thrown_from) });
                self.remove_mission(mission);
            }
            (Char('c'), Some(mission)) => self.finish(mission),
            (_, Some(p)) if self.open => {
                let rows = self.rows(p);
                let here = rows.iter().position(|&r| r == self.cursor).unwrap_or(0);
                match k {
                    // Plain, the cursor moves and drops any row selection; with shift it grows one from where the cursor was.
                    Down | Char('j') if m.contains(KeyModifiers::SHIFT) => { self.mark.get_or_insert(self.cursor); self.cursor = rows[(here + 1).min(rows.len() - 1)] }
                    Up | Char('k') if m.contains(KeyModifiers::SHIFT) => { self.mark.get_or_insert(self.cursor); self.cursor = rows[here.saturating_sub(1)] }
                    Down | Char('j') => { self.mark = None; self.cursor = rows[(here + 1).min(rows.len() - 1)] }
                    Up | Char('k') => { self.mark = None; self.cursor = rows[here.saturating_sub(1)] }
                    Char(' ') => self.close(self.cursor),
                    Char('d') => self.decline(self.cursor),
                    Char('e') => self.start(self.cursor),
                    Char('y') => if let Some(t) = self.marked_text(p).or_else(|| self.target_text(self.cursor)) { copy_to_clipboard(&t) }
                    Enter => self.enter_open(),
                    Char('a') if m.contains(KeyModifiers::CONTROL) => { self.mark = rows.first().copied(); self.cursor = *rows.last().unwrap() }
                    // `a` adds inside what's picked: a step under a glory, else a glory. `A` is always a glory.
                    Char('a') => self.start(self.current().map_or(NewGlory(p), NewStep)),
                    Char('A') => self.start(NewGlory(p)),
                    // With no steps to show, tab adds the first one.
                    Tab if let Some(i) = self.with_steps() => self.fold(i, !self.stepped(i)),
                    Tab | Char('+') => if let Some(i) = self.current() { self.start(NewStep(i)) },
                    // Closing a mission has its own key, so the round leaves out "done".
                    Char('s') => {
                        // It stays in your hands until you put it down, awake or not.
                        self.kept = Some(p);
                        self.missions[p].status = (self.missions[p].status + 1) % DONE;
                        self.send(Change::Status(self.missions[p].key.clone(), STATUS[self.missions[p].status].into()));
                    }
                    Char('r') => self.pick_up(p),
                    Char('n') => self.begin(p),
                    Char('p') => self.edit_repo(p),
                    // `open` (never a shell) hands the address to macOS; a dead `#`/`@` does nothing.
                    Char('o') => if let Some(url) = self.target_text(self.cursor).and_then(|s| self.first_link(&s)) {
                        let _ = std::process::Command::new("open").arg(url).spawn();
                    }
                    Char('t') => if let Some(to) = self.target_text(self.cursor).and_then(|s| self.first_reference(&s)) { self.go(to) }
                    Esc => { self.open = false; self.mark = None; self.let_go(); self.pick_front() }
                    _ => {}
                }
            }
            // The list goes round at both ends.
            (Down | Char('j') | Up | Char('k'), _) => {
                let wins = self.open_wins();
                let n = wins.len();
                if n == 0 { return }
                let down = matches!(k, Down | Char('j'));
                let to = match self.picked_win().and_then(|p| wins.iter().position(|&i| i == p)) {
                    Some(here) => (here + if down { 1 } else { n - 1 }) % n,
                    None => if down { 0 } else { n - 1 },
                };
                self.win = Some(wins[to]);
                self.follow_pick();
            }
            (Char(' '), _) => if let Some(i) = self.picked_win() {
                self.close(Glory(i));
                // Next: another glory on this mission, or else the one below it in the list.
                let wins = self.open_wins();
                let same = wins.iter().find(|&&o| self.glories[o].mission == self.glories[i].mission);
                let below = self.wins().into_iter().skip_while(|&o| o != i).find(|o| wins.contains(o));
                self.win = same.copied().or(below).or(wins.first().copied());
                self.follow = Some(self.now);
            } else if let Some(i) = self.within_reach() {
                // Stay here: with that done, the mission itself can be closed.
                self.close(Glory(i));
            } else if let Some(p) = mission {
                match self.left_on(p).len() {
                    0 => self.say("Nothing left here. c closes the mission."),
                    n => self.say(format!("There are {} things open here. Enter lets you pick one.", count(n))),
                }
            },
            (Tab, _) => self.open_notes(),
            (Enter, Some(_)) => { self.open = true; self.home() }
            _ => {}
        }
    }

    // ── Letters ────────────────────────────────────────────────────────────

    /// A line as it reads: markdown applied, `@mission` and `#glory` in their colours.
    fn rich(&self, s: &str, base: C) -> Ink { self.marked(s, base, false) }
    /// The words alone, without their markdown.
    fn bare(&self, s: &str) -> String { self.rich(s, hex(TEXT)).iter().map(|l| l.0).collect() }

    /// `raw` keeps the markers on show, faintly, for text being typed.
    fn marked(&self, s: &str, base: C, raw: bool) -> Ink {
        let c: Vec<char> = s.chars().collect();
        let n = c.len();
        let (mut style, mut marker, mut colour) = (vec![0u8; n], vec![false; n], vec![base; n]);
        let word = |i: usize| c.get(i).is_some_and(|c| c.is_ascii_alphanumeric());
        let mut i = 0;
        while i < n {
            let mut step = 1;
            for (d, bits) in [("**", BOLD), ("__", BOLD), ("~~", STRIKE), ("`", 0), ("*", ITAL), ("_", ITAL)] {
                let d: Vec<char> = d.chars().collect();
                let l = d.len();
                // Markers hug their words from outside, so synth_stats() and 2*3 stay as they are.
                let opens = !marker[i] && c[i..].starts_with(&d) && i + l < n && c[i + l] != ' ' && c[i + l] != d[0] && (i == 0 || !word(i - 1));
                if !opens { continue }
                let closes = |&j: &usize| !marker[j] && c[j..].starts_with(&d) && c[j - 1] != ' ' && !word(j + l) && (l == 2 || c.get(j + 1) != Some(&d[0]));
                let Some(j) = (i + l + 1..=n - l).find(closes) else { continue };
                for k in i..j + l {
                    if k < i + l || k >= j { marker[k] = true } else { style[k] |= bits; if bits == 0 { colour[k] = hex(0x9FD3C0) } }
                }
                step = if bits == 0 { j + l - i } else { l };
                break;
            }
            i += step;
        }
        let mut at = 0;
        for w in c.split(|&c| c == ' ') {
            let lead = w.iter().take_while(|c| !c.is_alphanumeric() && !matches!(c, '@' | '#')).count();
            let trail = w.iter().rev().take_while(|c| !c.is_alphanumeric()).count();
            if lead + trail < w.len() {
                let name: String = w[lead..w.len() - trail].iter().collect();
                if let Some(to) = self.refers(&name) { for k in at + lead..at + w.len() - trail { colour[k] = to } }
            }
            at += w.len() + 1;
        }
        // (Hyper)links: bare addresses and `[label](address)`, underlined and opened on command+click.
        // Markdown's brackets and the address itself are hidden, the same way a `**`/`~~` marker is.
        for f in links::find(&c) {
            let id = self.link_id(&f.url);
            for k in f.whole.clone() { if !f.show.contains(&k) { marker[k] = true } }
            for k in f.show { style[k] = with_link(style[k], id); colour[k] = hex(LINK_COLOR) }
        }
        (0..n).filter(|&i| raw || !marker[i]).map(|i| (c[i], if marker[i] { hex(FAINT) } else { colour[i] }, style[i])).collect()
    }

    /// Hands out an id for a (hyper)link found this frame (up to 31; past that it still shows, just
    /// without an OSC 8 wrapper, since the style byte has no more room). Cleared each `draw`.
    fn link_id(&self, url: &str) -> u8 {
        let mut hrefs = self.link_hrefs.borrow_mut();
        // Text is laid out more than once a frame, so an address keeps the id it got first.
        if let Some(i) = hrefs.iter().position(|h| h == url) { return i as u8 + 1 }
        if hrefs.len() >= 31 { return 0 }
        hrefs.push(url.to_string());
        hrefs.len() as u8
    }

    /// The text behind a row the cursor can rest on, for `o` and `t`.
    fn target_text(&self, t: Target) -> Option<String> {
        match t {
            Now(p) => Some(self.missions[p].now.clone()),
            About(p) => Some(self.missions[p].about.clone()),
            Glory(i) => Some(std::iter::once(&self.glories[i].text).chain(&self.glories[i].detail).cloned().collect::<Vec<_>>().join("\n")),
            Step(i, k) => Some(self.glories[i].steps[k].text.clone()),
            Detail(i, k) => Some(self.glories[i].detail[k].clone()),
            Note(n) => Some(self.notes[n].text.clone()),
            NewGlory(_) | NewStep(_) => None,
        }
    }

    /// The first (hyper)link in a line, if it has one.
    fn first_link(&self, s: &str) -> Option<String> {
        let c: Vec<char> = s.chars().collect();
        links::find(&c).into_iter().next().map(|f| f.url)
    }

    /// The (hyper)link under this screen cell, if the last frame drawn one there - for a click or
    /// tap that lands right on it, since mouse capture strips command/control off the click before
    /// it reaches us, so we can no longer tell it apart from a plain one (see `mouse`).
    fn link_at(&self, col: i32, row: i32) -> Option<String> {
        let cv = self.frame.as_ref()?;
        if col < 0 || row < 0 || col >= cv.w || row >= cv.h { return None }
        let px = &cv.px[(row * cv.w + col) as usize];
        if px.ch == '…' { return None }
        let id = link_id(px.style);
        if id == 0 { return None }
        cv.hrefs.get(id as usize - 1).cloned()
    }

    /// What a click or tap at this screen cell lands on: the row nearest it (generous - the exact
    /// column barely matters, so a finger is as good as a mouse), and whether that's its tick mark
    /// rather than its text, from where things were last drawn (`spots`).
    fn hit(&self, col: i32, row: i32) -> Option<(Target, bool)> {
        // The column first, or a row in the list beside an open mission answers for the one clicked.
        let edge = self.spots.iter().map(|s| s.1).filter(|&x| x.floor() as i32 <= col + 1).fold(None, |a: Option<f32>, x| Some(a.map_or(x, |a| a.max(x))))?;
        let far = |y: f32| (row - ((y - 1.0) / 2.0).round() as i32).abs();
        let (t, x, y) = self.spots.iter().filter(|s| s.1 <= edge && edge - s.1 < 8.0).min_by_key(|s| far(s.2)).copied()?;
        if far(y) > 2 { return None }
        Some((t, (col - x.floor() as i32).abs() <= 1))
    }

    /// Where a row last drew, for `m` to open its menu there - the middle of the screen if it
    /// hasn't been drawn yet.
    fn spot_of(&self, t: Target) -> (i32, i32) {
        self.spots.iter().rev().find(|s| s.0 == t)
            .map_or((self.size.0 / 2, self.size.1 / 2), |s| (s.1.round() as i32, ((s.2 - 1.0) / 2.0).round() as i32))
    }

    /// What a right click, long press or `m` offers for this row: its key, what it does, and what
    /// choosing it runs - leaving out whatever this row can't do right now.
    fn menu_items(&self, t: Target) -> Vec<MenuItem> {
        use KeyCode::*;
        let key = |key, label, code| MenuItem { key, label, run: MenuRun::Key(code, KeyModifiers::NONE) };
        let copy = MenuItem { key: "y", label: "copy", run: MenuRun::Copy(t) };
        if let Note(n) = t {
            let tick = if self.notes[n].done { "take it back" } else { "tick it off" };
            return vec![
                MenuItem { key: "ctrl c", label: "copy", run: MenuRun::Copy(t) },
                MenuItem { key: "ctrl d", label: tick, run: MenuRun::Toggle(n) },
                MenuItem { key: "ctrl ⌫", label: "delete the note", run: MenuRun::Delete(n) },
            ];
        }
        if !self.open {
            // Outside the card, only opening it and copying its text make sense from here.
            let mut v = vec![key("enter", "open the mission", Enter), copy];
            if let Now(p) | About(p) = t {
                v.push(key("x", "not today", Char('x')));
                if self.left_on(p).is_empty() { v.push(key("c", "close the mission", Char('c'))) }
            }
            return v;
        }
        let mut v = vec![copy, key("e", "edit", Char('e'))];
        match t {
            Glory(i) => {
                let it = &self.glories[i];
                if it.done.is_none() {
                    v.push(key("space", "done", Char(' ')));
                    v.push(key("d", if it.declined { "take it back" } else { "declined" }, Char('d')));
                }
                if !it.steps.is_empty() { v.push(key("tab", if self.stepped(i) { "hide its steps" } else { "show its steps" }, Tab)) }
                v.push(key("a", "add a step", Char('a')));
                if it.done.is_none() && !it.declined {
                    v.push(key("n", "new agent session", Char('n')));
                    v.push(key("r", "resume its last session", Char('r')));
                }
            }
            Step(i, k) => {
                let done = self.glories[i].steps[k].done.is_some();
                v.push(key("space", if done { "take it back" } else { "done" }, Char(' ')));
                if !done && !self.glories[i].declined {
                    v.push(key("n", "new agent session on this step", Char('n')));
                    v.push(key("r", "resume its last session", Char('r')));
                }
            }
            _ => {}
        }
        if self.target_text(t).is_some_and(|s| self.first_link(&s).is_some()) { v.push(key("o", "open its first link", Char('o'))) }
        if self.target_text(t).is_some_and(|s| self.first_reference(&s).is_some()) { v.push(key("t", "go to what it mentions", Char('t'))) }
        v
    }

    /// Open the menu for this row at this screen cell, unless it has nothing to offer.
    fn open_menu(&mut self, t: Target, x: i32, y: i32) {
        let items = self.menu_items(t);
        if !items.is_empty() { self.menu = Some(Menu { target: t, items, pick: 0, x, y, rect: (0, 0, 0, 0) }) }
    }

    /// `↑`/`↓` move the pick, `enter` runs it, anything else - `esc` included - closes the menu.
    fn menu_key(&mut self, k: KeyCode) {
        let Some(menu) = &mut self.menu else { return };
        match k {
            KeyCode::Down => menu.pick = (menu.pick + 1) % menu.items.len(),
            KeyCode::Up => menu.pick = (menu.pick + menu.items.len() - 1) % menu.items.len(),
            KeyCode::Enter => { let i = menu.pick; self.run_menu(i) }
            _ => self.menu = None,
        }
    }

    /// Where a click lands on the last drawn menu, as an index into its items.
    fn menu_hit(&self, col: i32, row: i32) -> Option<usize> {
        let menu = self.menu.as_ref()?;
        let (x, y, w, h) = menu.rect;
        if col < x || col >= x + w || row < y || row >= y + h { return None }
        let i = row - y - 1;
        (i >= 0 && (i as usize) < menu.items.len()).then_some(i as usize)
    }

    /// Choose a row of the menu: close it, put the cursor (and, for a glory, the picked window too)
    /// on the row it was about, and run what it offers.
    fn run_menu(&mut self, i: usize) {
        let Some(menu) = self.menu.take() else { return };
        let Some(item) = menu.items.get(i) else { return };
        match item.run {
            MenuRun::Key(code, mods) => {
                if let Glory(g) | Step(g, _) = menu.target { self.win = Some(g) }
                self.cursor = menu.target;
                self.press(code, mods);
            }
            MenuRun::Copy(t) => if let Some(s) = self.target_text(t) { copy_to_clipboard(&s) },
            MenuRun::Toggle(n) => self.toggle_note(n),
            MenuRun::Delete(n) => self.delete_note(n),
        }
    }

    /// A tap or a click released without moving: a (hyper)link opens at once (`open`, never a
    /// shell); its tick mark ticks or unticks at once; anywhere else on a row it's picked, and
    /// picking the row already under the cursor does what Enter does there.
    fn tap(&mut self, col: i32, row: i32) {
        if let Some(url) = self.link_at(col, row) {
            let _ = std::process::Command::new("open").arg(url).spawn();
            return;
        }
        let hit = self.hit(col, row);
        if let Some((t, true)) = hit { return self.close(t) }
        if !self.open && !self.notes_open && let Some(&(i, ..)) = self.cards.iter().rev().find(|c| (c.1..c.1 + c.3).contains(&col) && (c.2..c.2 + c.4).contains(&row)) {
            if i != self.at {
                self.turn(i as i32 - self.at as i32);
                self.pick_front();
                return self.home();
            }
            self.open = true;
            self.home();
            if let Some((Glory(g), _)) = hit && Some(self.glories[g].mission) == self.shown().get(i).copied() { self.cursor = Glory(g) }
            return;
        }
        let Some((t, _)) = hit else { return };
        if self.open {
            if self.cursor == t { self.enter_open() } else { self.cursor = t; self.mark = None }
            return;
        }
        if let Glory(i) = t {
            if self.picked_win() == Some(i) { self.open = true; self.home() } else { self.win = Some(i); self.follow_pick() }
        }
    }

    /// A press, drag or release of the mouse (or, on a touch screen, a tap, swipe or held press -
    /// the same events a touch reports). Scrolling and swiping both arrive as wheel events, and
    /// since neither a hover nor a modifier ever reaches us, every gesture here works without one.
    fn mouse(&mut self, ev: ratatui::crossterm::event::MouseEvent) {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind as MK};
        if self.bye.is_some() || self.help.is_some() || self.new.is_some() { return }
        let (col, row) = (ev.column as i32, ev.row as i32);
        // While the menu is open, every click either runs the row it lands on or, anywhere else,
        // closes it - the same as `esc`.
        if self.menu.is_some() {
            if let MK::Down(_) = ev.kind {
                match self.menu_hit(col, row) {
                    Some(i) => self.run_menu(i),
                    None => self.menu = None,
                }
            }
            return;
        }
        if self.search.is_some() { return }
        // The finger's way, as Zellij reports it: the wheel "right" is a finger going right, and
        // the wheel "down" a finger going up.
        let way = match ev.kind {
            MK::ScrollDown => Some((0, -1)),
            MK::ScrollUp => Some((0, 1)),
            MK::ScrollLeft => Some((-1, 0)),
            MK::ScrollRight => Some((1, 0)),
            _ => None,
        };
        if let Some((dx, dy)) = way { return self.swiped(col, row, dx, dy) }
        // A gimme takes one click or tap: on its card, to open the mission it's on.
        if self.offer.is_some() {
            let on = self.cards.last().is_some_and(|c| (c.1..c.1 + c.3).contains(&col) && (c.2..c.2 + c.4).contains(&row));
            if on && matches!(ev.kind, MK::Down(MouseButton::Left)) { self.act(KeyCode::Enter, KeyModifiers::NONE) }
            return;
        }
        match ev.kind {
            // A right click opens the menu for whatever's under it at once; held still instead of
            // clicked, the same menu opens from `tick` once a touch (which has neither a right
            // button nor modifiers) has sat there long enough to count as a long press.
            MK::Down(MouseButton::Right) => if let Some((t, _)) = self.hit(col, row) { self.open_menu(t, col, row) },
            MK::Down(MouseButton::Left) => {
                let hit = self.hit(col, row);
                self.press = Some(Press { col, row, hit, moved: false, at: self.now, long: false });
                if self.edit.is_none() { self.mark = None }
            }
            MK::Drag(MouseButton::Left) => {
                let Some(p) = self.press else { return };
                if col == p.col && row == p.row { return }
                self.press = Some(Press { moved: true, ..p });
                if self.edit.is_some() || !self.open { return }
                let (Some((t0, _)), Some((t1, _))) = (p.hit, self.hit(col, row)) else { return };
                self.mark = Some(t0);
                self.cursor = t1;
            }
            MK::Up(MouseButton::Left) => {
                let Some(p) = self.press.take() else { return };
                // A note is always being typed, so a tap has no row of its own to pick there yet -
                // only a right click or a long press, for its menu.
                if !p.moved && !p.long && !self.notes_open { self.tap(col, row) }
            }
            _ => {}
        }
    }

    /// Whether a swipe carries a card here: a gimme, or the front mission's card.
    fn carries(&self) -> bool {
        self.offer.is_some() || (!self.notes_open && self.edit.is_none())
    }

    /// Whether sideways only turns the deck, with nothing thrown: on the carousel.
    fn browses(&self) -> bool {
        self.offer.is_none() && !self.open
    }

    /// Whether a swipe from here takes hold of a card. Off the front card it only scrolls.
    fn grabs(&self, col: i32, row: i32) -> bool {
        let on = |c: &(usize, i32, i32, i32, i32)| (c.1..c.1 + c.3).contains(&col) && (c.2..c.2 + c.4).contains(&row);
        self.offer.is_some() || (self.carries() && self.cards.last().is_some_and(on))
    }

    fn swiped(&mut self, col: i32, row: i32, dx: i32, dy: i32) {
        let carried = self.swipe.filter(|s| self.now - s.at < LIFT).map_or(self.grabs(col, row), |s| self.grabs(s.col, s.row));
        let now = self.now;
        // Elsewhere up and down still scrolls, a row for each step of the wheel.
        if !carried && dy != 0 && self.swipe.is_none_or(|s| s.sideways != Some(true)) {
            // Remember where it began, so scrolling on over a card doesn't take hold of it.
            let began = self.swipe.filter(|s| now - s.at < LIFT).map_or((col, row), |s| (s.col, s.row));
            self.swipe = Some(Swipe { col: began.0, row: began.1, x: 0, y: 0, sideways: Some(false), at: now, turned: 0 });
            return self.act(if dy < 0 { KeyCode::Down } else { KeyCode::Up }, KeyModifiers::NONE);
        }
        let mut s = self.swipe.filter(|s| now - s.at < LIFT).unwrap_or(Swipe { col, row, x: 0, y: 0, sideways: None, at: now, turned: 0 });
        (s.x, s.y, s.at) = (s.x + dx, s.y + dy, now);
        // A cell is twice as tall as it's wide. The first real movement settles which way it goes.
        if s.sideways.is_none() && s.x.abs() + s.y.abs() >= 2 { s.sideways = Some(s.x.abs() >= s.y.abs() * 2) }
        // Browsing needs no letting go: a card right away, and more the further the swipe goes.
        let cards = if s.x.abs() < THROW_X / 2 { 0 } else { 1 + (s.x.abs() - THROW_X / 2) / NEXT_CARD };
        if (!carried || self.browses()) && s.sideways != Some(false) && cards > s.turned.abs() && s.turned * s.x >= 0 {
            s.turned += s.x.signum();
            self.swipe = Some(s);
            return self.act(if s.x < 0 { KeyCode::Right } else { KeyCode::Left }, KeyModifiers::NONE);
        }
        self.swipe = Some(s);
    }

    /// How far the finger has carried the card, in cells.
    fn carried(&self) -> (f32, f32) {
        if let Some(s) = self.swipe.filter(|s| s.turned == 0 && self.grabs(s.col, s.row)) {
            return match s.sideways { Some(true) if !self.browses() => (s.x as f32, 0.0), Some(false) => (0.0, s.y as f32), _ => (0.0, 0.0) };
        }
        let Some((x, y, at)) = self.spring else { return (0.0, 0.0) };
        let k = 1.0 - ease(((self.now - at) / SPRING).clamp(0.0, 1.0));
        (x * k, y * k)
    }

    /// What letting go here would do, while the card is far enough to be thrown.
    fn verdict(&self) -> Option<(&'static str, KeyCode)> {
        let s = self.swipe.filter(|s| s.turned == 0 && self.grabs(s.col, s.row))?;
        let gimme = self.offer.is_some();
        match s.sideways? {
            true if self.browses() => None,
            true if s.x.abs() < THROW_X => None,
            true if gimme => Some(if s.x < 0 { ("next", KeyCode::Right) } else { ("previous", KeyCode::Left) }),
            true => Some(if s.x < 0 { ("not today", KeyCode::Char('x')) } else { ("previous", KeyCode::Left) }),
            false if s.y.abs() < THROW_Y => None,
            false if s.y < 0 => Some(("done", KeyCode::Char(' '))),
            false if self.browses() => Some(("not today", KeyCode::Char('x'))),
            false => Some((if gimme { "not now" } else { "back" }, KeyCode::Esc)),
        }
    }

    /// The finger has lifted: throw the card, or let it spring back.
    fn lift(&mut self) {
        let Some(s) = self.swipe else { return };
        let (verdict, from) = (self.verdict(), self.carried());
        self.swipe = None;
        let Some((_, code)) = verdict else {
            if from != (0.0, 0.0) { self.spring = Some((from.0, from.1, self.now)) }
            return;
        };
        if self.offer.is_some() { return self.act(code, KeyModifiers::NONE) }
        match code {
            KeyCode::Left => { self.turn(-1); self.pick_front(); self.home() }
            KeyCode::Esc => { self.open = false; self.mark = None }
            // Up finishes what the finger started on: an open glory or step, else the whole mission.
            KeyCode::Char(' ') => match self.started_on(s.col, s.row).filter(|_| self.open) {
                Some(t) => { self.cursor = t; self.act(code, KeyModifiers::NONE) }
                None => self.act(KeyCode::Char('c'), KeyModifiers::NONE),
            },
            _ => {
                self.thrown_from = from;
                self.act(code, KeyModifiers::NONE);
                self.thrown_from = (0.0, 0.0);
            }
        }
    }

    /// The open glory or step a swipe up began on. A touch screen reports each step of a swipe
    /// where the finger is by then, so it may have begun a row or two below the first report.
    /// Something already finished doesn't count: swiping up never takes anything back.
    fn started_on(&self, col: i32, row: i32) -> Option<Target> {
        let (t, _) = [0, 1, -1, 2].into_iter()
            .find_map(|d| self.hit(col, row + d).filter(|&(t, _)| self.spot_of(t).1 == row + d))?;
        match t {
            Glory(i) if self.glories[i].done.is_none() && !self.glories[i].declined => Some(t),
            Step(i, k) if self.glories[i].steps[k].done.is_none() => Some(t),
            _ => None,
        }
    }

    /// What `@mission` or `#mission`/`#glory` names, if anything still answers to it. A glory's id
    /// wins a tie with a mission key that happens to look just like it (`radio-0`): an exact glory
    /// is checked first, a mission only once no glory answers to the same text.
    fn resolve(&self, name: &str) -> Option<Target> {
        if let Some(k) = name.strip_prefix('@') { return self.missions.iter().position(|p| p.key == k).map(Now) }
        let k = name.strip_prefix('#')?;
        if let Some(i) = (0..self.glories.len()).find(|&i| self.id(i) == k) { return Some(Glory(i)) }
        self.missions.iter().position(|p| p.key == k).map(Now)
    }

    /// The first `@mission` or `#glory` in a line that still points at something.
    fn first_reference(&self, s: &str) -> Option<Target> {
        s.split_whitespace().find_map(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '@' | '#'));
            w.starts_with(['@', '#']).then(|| self.resolve(w)).flatten()
        })
    }

    /// Where else `#id` turns up: other glories, their steps, and notes - one line, cut to fit,
    /// absent when there's nowhere. A dead reference (to something since gone) just sits there,
    /// plain, and does nothing: this only looks for ones that still resolve.
    fn mentioned(&self, id: &str, here: usize) -> Vec<String> {
        let tag = format!("#{id}");
        // The whole reference: #radio-1 isn't in #radio-10.
        let names = |s: &str| s.match_indices(&tag).any(|(at, _)| !s[at + tag.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-'));
        let mut out = vec![];
        for (i, it) in self.glories.iter().enumerate().filter(|(i, _)| *i != here) {
            if names(&it.text) || it.detail.iter().any(|d| names(d)) { out.push(format!("#{}", self.id(i))) }
            else if let Some(s) = it.steps.iter().find(|s| names(&s.text)) { out.push(format!("#{}: {}", self.id(i), self.bare(&s.text))) }
        }
        for n in &self.notes {
            if names(&n.text) { out.push(format!("a note: {}", self.bare(&n.text))) }
        }
        out
    }

    /// The colour of a reference, faint once its glory is closed or declined. Same tie-break as
    /// `resolve`: the glory first, the mission only if no glory has that exact id.
    fn refers(&self, name: &str) -> Option<C> {
        if let Some(k) = name.strip_prefix('@') {
            let person = || self.people.iter().any(|p| p.key == k).then(|| hex(PERSON));
            return self.missions.iter().find(|p| p.key == k).map(accent).or_else(person);
        }
        let k = name.strip_prefix('#')?;
        if let Some(i) = (0..self.glories.len()).find(|&i| self.id(i) == k) {
            return Some(if self.glories[i].done.is_some() || self.glories[i].declined { hex(FAINT) } else { accent(&self.missions[self.glories[i].mission]) });
        }
        self.missions.iter().find(|p| p.key == k).map(accent)
    }

    /// Light runs through a closed glory's words and leaves them faint and struck through.
    fn swept(&self, mut ink: Ink, done: Option<f32>) -> Ink {
        let Some(d) = done else { return ink };
        let front = (self.now - d) / 0.95 * (ink.len() as f32 + 16.0);
        for (i, l) in ink.iter_mut().enumerate() {
            let k = (front - i as f32) / 16.0;
            if k > 0.0 {
                l.1 = mix(spectrum(0.12 + k.min(1.0) * 0.7), hex(FAINT), k.powi(3));
                l.2 |= STRIKE;
            }
        }
        ink
    }
    /// A declined glory never had its moment of light: it's faint and struck through from the start.
    fn declined_ink(&self, ink: Ink) -> Ink { ink.into_iter().map(|(c, _, s)| (c, hex(FAINT), s | STRIKE)).collect() }

    fn mark(&self, done: Option<f32>, small: bool, on: bool) -> &'static str {
        match done {
            None if on && !small => "◎",
            None => if small { "◦" } else { "◯" },
            Some(d) if self.now - d < 0.16 && !small => "◎",
            _ => if small { "•" } else { "●" },
        }
    }

    /// The text being typed, with its cursor.
    fn typed(&self) -> Ink {
        let e = self.edit.as_ref().unwrap();
        let mut ink = self.marked(&e.text.iter().collect::<String>(), hex(TEXT), true);
        if let Some(a) = e.anchor {
            let (lo, hi) = (a.min(e.cur), a.max(e.cur));
            for c in ink.iter_mut().take(hi).skip(lo) { c.1 = hex(GOLD) }
        }
        ink.insert(e.cur, ('▏', hex(GOLD), 0));
        ink
    }

    fn editing(&self, t: Target) -> bool { self.edit.as_ref().is_some_and(|e| e.target == t) }

    /// Draw the open editor into a mission; returns the next free row.
    fn typed_into(&self, f: &mut Face, m: &mut Marks, x: i32, y: i32, w: usize) -> i32 {
        let mut y = y;
        if let Some(e) = &self.edit { e.wrap.set(w) }
        for l in wrapped(&self.typed(), w) {
            if let Some(at) = l.iter().position(|c| c.0 == '▏') {
                m.caret = Some((x + l[..at].iter().map(|c| wide(c.0)).sum::<i32>(), y));
            }
            f.ink(x, y, &l, false);
            y += 1;
        }
        y
    }

    // ── Drawing ────────────────────────────────────────────────────────────

    fn face(&self, p: usize, w: i32, h: i32, big: bool) -> (Face, Marks) {
        let mission = &self.missions[p];
        let (a, text, soft, faint) = (accent(mission), hex(TEXT), hex(SOFT), hex(FAINT));
        // A row inside a drag, shift+arrows or ctrl+a selection is tinted gold instead of its usual shade.
        let tint = |t: Target, normal: C| if big && self.row_marked(p, t) { hex(GOLD) } else { normal };
        let (mut f, mut m) = (Face::new(w, h), Marks::default());
        let inner = (w - 6).max(8) as usize;
        let since = mission.created.as_deref().and_then(|d| {
            let date = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()?;
            let s = format!("since {}", date.format("%-d %b"));
            Some(if date.year() != Local::now().year() { format!("{s} {}", date.year()) } else { s })
        });
        let moved = if big {
            [STATUS[mission.status], &mission.moved, since.as_deref().unwrap_or("")].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ")
        } else { mission.moved.clone() };
        f.put(3, 1, &cut(&mission.types.join(" · "), inner.saturating_sub(moved.width() + 2)), a, false);
        f.right(1, &moved, faint);
        if !big { if let Some(s) = &since { f.right(2, s, faint); } }
        f.put(3, 3, &mission.name, text, true);
        let mut y = 5;
        if big && (!mission.now.is_empty() || self.cursor == Now(p) || self.editing(Now(p))) { m.spots.push((Now(p), 3, y)) }
        // Without a tagline there's no row for it, only a hint while the cursor is there.
        if big && self.editing(Now(p)) { y = self.typed_into(&mut f, &mut m, 3, y, inner) } else if mission.now.is_empty() {
            if big && self.cursor == Now(p) { f.put(3, y, "no tagline", faint, false); y += 1 }
        } else {
            for l in flow(&self.rich(&mission.now, if big && self.cursor == Now(p) { text } else { tint(Now(p), soft) }), inner).iter().take(3) { f.ink(3, y, l, false); y += 1 }
        }
        if y > 5 { y += 1 }
        if big && (h > 22 || self.cursor == About(p)) && (!mission.about.is_empty() || self.cursor == About(p)) {
            m.spots.push((About(p), 3, y));
            if self.editing(About(p)) { y = self.typed_into(&mut f, &mut m, 3, y, inner.min(72)) } else if mission.about.is_empty() {
                f.put(3, y, "nothing about it yet", faint, false);
                y += 1;
            } else {
                for l in flow(&self.rich(&mission.about, if self.cursor == About(p) { text } else { tint(About(p), faint) }), inner.min(72)) { f.ink(3, y, &l, false); y += 1 }
            }
            y += 1;
        }
        let gap = if big && h > 26 { 2 } else { 1 };
        let reach = self.within_reach();
        let mut glories = self.mission_glories(p);
        // Whatever doesn't fit is counted on the last row. The picked glory always gets a place.
        let room = (h - 2 - y).max(0);
        let picked = if big { glories.iter().position(|&i| self.unfolded(i)) } else { glories.iter().position(|&i| reach == Some(i)) };
        let tail_of = |i: usize| -> String {
            let it = &self.glories[i];
            let mut tail = if it.declined { "declined".into() } else if it.done.is_some() { "done".into() } else if it.yours { length(it.mins) } else { "agent".to_string() };
            if let Some(d) = it.left.filter(|d| *d <= SOON && it.done.is_none()) { tail = if big && !tail.is_empty() { format!("{}   {tail}", days(d)) } else { days(d) } }
            if big && !it.steps.is_empty() && it.done.is_none() && !it.declined {
                tail = format!("{}/{}   {tail}", it.steps.iter().filter(|s| s.done.is_some()).count(), it.steps.len());
            }
            if big { tail = format!("{tail}   {}", self.id(i)) }
            tail
        };
        // A glory's own height, not counting the gap that follows it.
        let own = |i: usize| if big {
            let it = &self.glories[i];
            let room = inner.saturating_sub(4 + tail_of(i).width());
            let text_lines = if self.unfolded(i) {
                if self.editing(Glory(i)) { wrapped(&self.typed(), room).len() } else { flow(&self.rich(&it.text, if self.cursor == Glory(i) { text } else { soft }), room).len() }
            } else { 1 };
            // Lines under it take room only while they're on show.
            let detail = if self.unfolded(i) { &it.detail[..] } else { &[] };
            let words: usize = detail.iter().enumerate().map(|(k, d)| if self.editing(Detail(i, k)) {
                wrapped(&self.typed(), inner.saturating_sub(4).clamp(10, 72)).len()
            } else {
                flow(&self.rich(d, faint), inner.saturating_sub(4).clamp(10, 72)).len()
            }).sum();
            let shown = if self.stepped(i) { &it.steps[..] } else { &[] };
            let steps: usize = shown.iter().enumerate().map(|(k, s)| if self.editing(Step(i, k)) {
                wrapped(&self.typed(), inner - 6).len()
            } else {
                flow(&self.rich(&s.text, faint), inner - 6).len()
            }).sum();
            let new_step = if self.editing(NewStep(i)) { wrapped(&self.typed(), inner - 6).len() } else { 0 };
            let said = (self.unfolded(i) && !self.mentioned(&self.id(i), i).is_empty()) as usize;
            text_lines as i32 + (words + steps + new_step + said) as i32
        } else { 1 };
        // Done and declined sit flush against each other: no blank row between two of them, the usual gap everywhere else.
        let rows = |l: &[usize]| -> i32 {
            l.iter().enumerate().map(|(k, &i)| own(i) + match l.get(k + 1) {
                Some(&n) if self.sunk(i) && self.sunk(n) => 0,
                _ => gap - 1,
            }).sum()
        };
        let adding = if big && self.editing(NewGlory(p)) { 2 } else { 0 };
        // The gap under the last one isn't needed when everything fits.
        let whole = rows(&glories) - (gap - 1) + adding <= room;
        let mut rest = vec![];
        if !whole {
            // On an open mission the list moves along with the cursor; on a closed one the picked glory takes the last place.
            // The count goes on the row under the list, which is otherwise left empty.
            let fits = |l: &[usize]| rows(l) <= room - adding;
            let at = if adding > 0 { glories.len().saturating_sub(1) } else { picked.unwrap_or(0) };
            let mut from = 0;
            if big { while from < at && !fits(&glories[from..=at]) { from += 1 } }
            let mut to = (from + 1).min(glories.len());
            while to < glories.len() && fits(&glories[from..=to]) { to += 1 }
            let mut on = glories[from..to].to_vec();
            if !big && at >= to && let Some(last) = on.last_mut() { *last = glories[at] }
            rest = glories.iter().copied().filter(|i| !on.contains(i)).collect();
            glories = on;
        }
        // The list scrolls with the cursor: the cursor's line stays in the card.
        let mut scroll = 0i32;
        if big {
            let room2 = (h - 2 - y).max(0);
            let total = rows(&glories);
            if total > room2 {
                let cur = match self.cursor { Glory(i) | Detail(i, _) | Step(i, _) | NewStep(i) => Some(i), _ => None };
                let mut crow = 0i32;
                for &i in glories.iter() {
                    if Some(i) == cur { break }
                    crow += own(i) + gap - 1;
                }
                if let Detail(i, k) = self.cursor {
                    crow += 1 + self.glories[i].detail.iter().take(k).map(|d| flow(&self.rich(d, faint), inner.saturating_sub(4).clamp(10, 72)).len() as i32).sum::<i32>();
                }
                if let Step(i, k) = self.cursor {
                    let it = &self.glories[i];
                    let det: usize = it.detail.iter().map(|d| flow(&self.rich(d, faint), inner.saturating_sub(4).clamp(10, 72)).len()).sum();
                    let before: usize = it.steps.iter().enumerate().take(k).map(|(_, s)| flow(&self.rich(&s.text, faint), inner - 6).len()).sum();
                    crow += 1 + det as i32 + before as i32;
                }
                scroll = (crow - (room2 - 1)).max(0).min(total - room2);
            }
        }
        let top = y;
        y -= scroll;
        for (k, &i) in glories.iter().enumerate() {
            if y >= h - 2 { break }
            let it = &self.glories[i];
            let on = if big { self.cursor == Glory(i) } else { !self.open && reach == Some(i) };
            let tail = tail_of(i);
            let room = inner.saturating_sub(4 + tail.width());
            if y >= top {
                f.put(3, y, if it.declined { "✕" } else { self.mark(it.done, false, on) }, a, false);
                m.spots.push((Glory(i), 3, y));
                f.right(y, &tail, faint);
            }
            if big && self.editing(Glory(i)) {
                if y >= top { y = self.typed_into(&mut f, &mut m, 5, y, room) } else { y += wrapped(&self.typed(), room).len() as i32 }
            } else if big && self.unfolded(i) {
                let lines = flow(&self.rich(&it.text, if on { text } else { tint(Glory(i), soft) }), room);
                let lines: Vec<_> = if it.declined { lines.into_iter().map(|l| self.declined_ink(l)).collect() } else { lines.into_iter().map(|l| self.swept(l, it.done)).collect() };
                for l in &lines {
                    if y >= top && y < h - 2 { f.ink(5, y, l, on); }
                    y += 1;
                }
            } else {
                if y >= top {
                    let ink = clip(self.rich(&it.text, if on { text } else { tint(Glory(i), soft) }), room);
                    let ink = if it.declined { self.declined_ink(ink) } else { self.swept(ink, it.done) };
                    f.ink(5, y, &ink, on);
                }
                y += 1;
            }
            if big && self.unfolded(i) {
                for (k, d) in it.detail.iter().enumerate() {
                    if y >= h - 2 { break }
                    let on = self.cursor == Detail(i, k);
                    if y >= top { m.spots.push((Detail(i, k), 3, y)) }
                    if self.editing(Detail(i, k)) {
                        y = self.typed_into(&mut f, &mut m, 5, y, inner.saturating_sub(4).clamp(10, 72));
                        continue;
                    }
                    for l in flow(&self.rich(d, if on { text } else { faint }), inner.saturating_sub(4).clamp(10, 72)) {
                        if y >= h - 2 { break }
                        if y >= top { f.ink(5, y, &l, on); }
                        y += 1;
                    }
                }
                for (k, s) in it.steps.iter().enumerate().take_while(|_| self.stepped(i)) {
                    if y >= h - 2 { break }
                    let on = self.cursor == Step(i, k);
                    if self.editing(Step(i, k)) {
                        if y >= top {
                            f.put(5, y, self.mark(s.done, true, on), a, on);
                            m.spots.push((Step(i, k), 5, y));
                        }
                        y = self.typed_into(&mut f, &mut m, 7, y, inner - 6);
                    } else {
                        let lines = flow(&self.rich(&s.text, if on { text } else { tint(Step(i, k), mix(soft, faint, 0.4)) }), inner - 6);
                        for (li, l) in lines.iter().enumerate() {
                            if y >= h - 2 { break }
                            if y >= top {
                                if li == 0 {
                                    f.put(5, y, self.mark(s.done, true, on), a, on);
                                    m.spots.push((Step(i, k), 5, y));
                                }
                                f.ink(7, y, &self.swept(l.clone(), s.done), on);
                            }
                            y += 1;
                        }
                    }
                }
                if self.editing(NewStep(i)) {
                    if y >= top { f.put(5, y, "◦", a, false); }
                    y = self.typed_into(&mut f, &mut m, 7, y, inner - 6);
                }
                let said = self.mentioned(&self.id(i), i);
                if !said.is_empty() && y < h - 2 {
                    if y >= top { f.ink(5, y, &clip(plain(&format!("also in {}", said.join(", ")), mix(soft, faint, 0.55)), inner - 4), false); }
                    y += 1;
                }
            }
            y += match glories.get(k + 1) {
                Some(&n) if self.sunk(i) && self.sunk(n) => 0,
                _ => gap - 1,
            };
        }
        if !rest.is_empty() && y < h - 1 {
            let open = rest.iter().filter(|&&i| self.glories[i].done.is_none() && !self.glories[i].declined).count();
            if open > 0 {
                f.put(5, y.min(h - 2), &format!("and {open} more"), faint, false);
                y += 1;
            }
        }
        if big && self.editing(NewGlory(p)) {
            f.put(3, y, "◯", a, false);
            y = self.typed_into(&mut f, &mut m, 5, y, inner - 4) + 1;
        }
        if big {
            // Notes that mention this mission or one of its glories, by `@key`, `#key-glory` or the
            // mission's own `#key` (checked whole, so it doesn't also catch a glory's `#key-3`).
            let (at, steps) = (format!("@{}", mission.key), format!("#{}-", mission.key));
            let bare = format!("#{}", mission.key);
            let said = |s: &str| s.match_indices(&bare).any(|(i, _)| !s[i + bare.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '-'));
            let about: Vec<_> = self.notes.iter().filter(|n| n.text.contains(&at) || n.text.contains(&steps) || said(&n.text)).collect();
            if y + 1 < h - 2 && !about.is_empty() {
                y += 1;
                for note in &about {
                    if y >= h - 2 { break }
                    f.put(3, y, "◎", note_hue(note.hue), false);
                    f.ink(5, y, &clip(self.rich(&note.text, mix(soft, faint, 0.4)), inner - 4), false);
                    y += 1;
                }
            }
        }
        (f, m)
    }

    /// The notes mission: an outline on the left, what it could link to on the right, and where
    /// each note (or point) drew, for a right click or long press to find its row.
    fn notes_face(&self, w: i32, h: i32) -> (Face, Option<(i32, i32)>, Vec<(usize, i32, i32)>) {
        let (text, soft, faint) = (hex(TEXT), hex(SOFT), hex(FAINT));
        let mut f = Face::new(w, h);
        let roomy = w >= 84;
        let lw = if roomy { w * 6 / 10 } else { w - 3 };
        f.put(3, 1, "notes", text, true);

        // Lay every line out first, then scroll so the one being typed stays in view. `owner`
        // keeps step with `rows`: which note each belongs to, or none for the gap between notes.
        let mut rows: Vec<(i32, Option<(&str, C)>, Ink)> = vec![];
        let mut owner: Vec<Option<usize>> = vec![];
        let mut caret = None;
        for (n, line) in self.notes.iter().enumerate() {
            if n > 0 && line.depth == 0 && h > 20 { rows.push((0, None, vec![])); owner.push(None); }
            let x = 3 + line.depth as i32 * 3;
            let room = (lw - x - 2).max(6) as usize;
            let hue = note_hue(line.hue);
            let typing = self.editing(Note(n));
            if typing { if let Some(e) = &self.edit { e.wrap.set(room) } }
            let lines = if typing { wrapped(&self.typed(), room) } else {
                let ink = self.rich(&line.text, if line.depth == 0 { soft } else { mix(soft, faint, 0.3) });
                let ink = if line.done { self.declined_ink(ink) } else { ink };
                flow(&ink, room)
            };
            for (k, l) in lines.into_iter().enumerate() {
                if typing { if let Some(at) = l.iter().position(|c| c.0 == '▏') {
                    caret = Some((x + 2 + l[..at].iter().map(|c| wide(c.0)).sum::<i32>(), rows.len() as i32));
                } }
                let bullet = if k > 0 { None } else if line.done { Some(("✓", faint)) }
                    else if line.depth == 0 { Some(("◎", hue)) } else { Some(("◦", mix(hue, faint, 0.25))) };
                rows.push((x, bullet, l));
                owner.push(Some(n));
            }
        }
        let fits = (h - 5).max(1);
        let skip = caret.map_or(0, |c| (c.1 - fits + 1).max(0));
        let mut spots = vec![];
        for (k, (x, bullet, l)) in rows.iter().enumerate().skip(skip as usize).take(fits as usize) {
            let y = 3 + k as i32 - skip;
            if let Some(n) = owner[k] { spots.push((n, *x, y)) }
            if let Some((b, c)) = bullet { f.put(*x, y, b, *c, false) }
            f.ink(x + 2, y, l, false);
        }
        let caret = caret.map(|(x, y)| (x, 3 + y - skip));

        if roomy {
            let (x, room) = (lw + 2, (w - lw - 5) as usize);
            let (_, hints) = self.suggest();
            let linking = !hints.is_empty();
            let pick = self.edit.as_ref().map_or(0, |e| e.pick.min(hints.len().saturating_sub(1)));
            let list = if linking { hints } else { self.related().into_iter().map(|i| self.hint(i)).collect() };
            let mut y = 3;
            if !list.is_empty() {
                f.put(x, 1, if linking { "Link to" } else { "Sounds like" }, text, true);
                for (n, hint) in list.iter().enumerate() {
                    if y + 1 >= h - 4 { break }
                    let on = linking && n == pick;
                    f.put(x, y, &hint.insert, hint.c, on);
                    f.put(x, y + 1, &cut(&hint.what, room), if on { text } else { faint }, false);
                    y += 2;
                    // The picked glory shows a little more of itself.
                    if let (true, Some(i)) = (on, hint.glory) {
                        let it = &self.glories[i];
                        let mut more = vec![self.missions[it.mission].name.clone(), if it.yours { length(it.mins) } else { "agent".into() }];
                        if !it.steps.is_empty() { more.push(format!("{} steps", it.steps.len())) }
                        if it.declined { more.push("declined".into()) } else if it.done.is_some() { more.push("done".into()) }
                        f.put(x, y, &cut(&more.join(" · "), room), faint, false);
                        y += 1;
                    }
                    y += 1;
                }
            }
        }
        (f, caret, spots)
    }

    /// A few words in the shadow of a glory. `shown` fades it; `out` sends the rings past the edges of the screen.
    fn glory(cv: &mut Canvas, (phrase, sound, means): (&str, &str, &str), shown: f32, turn: f32, out: f32) {
        let (w, h) = (cv.w, cv.h);
        let under = [sound, means].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ");
        let (mx, my) = (w as f32 / 2.0, h as f32);
        let half = (phrase.width().max(under.width()) as f32 / 2.0 + 3.0).min(mx) + out * w as f32 * 0.7;
        let tall = 7.0 + out * h as f32 * 1.3;
        let far = 15.0 + out * 14.0;
        cv.shade(|x, y, c| {
            let d = round_box(x - mx, y - my, half, tall, 7.0 + out * h as f32).max(0.0);
            let wave = d / 11.0 - turn;
            // The words sit in the shadow, so the middle stays dark.
            let rim = (d / 7.0).min(1.0);
            mix(c, spectrum(wave), shown * 0.7 * rim * rim * (-d / far).exp() * (0.7 + 0.3 * (wave * std::f32::consts::TAU).cos()))
        });
        let words = shown * (1.0 - out * 25.0).max(0.0);
        if words > 0.02 {
            for (y, s, c, bold) in [(h / 2 - 1, phrase, TEXT, true), (h / 2 + 1, under.as_str(), SOFT, false)] {
                cv.put((w - s.width() as i32) / 2, y, s, mix(hex(DARK), hex(c), words), bold, false);
            }
        }
    }

    /// The keys that matter on the screen you're looking at.
    fn keys(&self) -> (&'static str, Vec<(&'static str, &'static str)>) {
        if self.notes_open {
            ("notes", vec![
                ("enter", "new line"), ("tab", "sub-point, at the start of a line"), ("shift+tab", "back out a level"),
                ("↑ ↓", "other lines"), ("@", "mention a mission or a person"), ("#", "link a glory or a mission"), ("tab  esc", "put the notes away"),
                ("alt ← →", "word by word; alt ⌫ deletes a word"), ("ctrl a e k u w", "line start, end, cut to end, clear to start, delete word"),
                ("ctrl d, at the end", "tick off a note or a point; again takes it back"),
                ("ctrl ⌫, at the start", "delete the whole note, points and all; u brings it back"),
                ("ctrl u, again", "once a line is empty, joins it to the line above — what cmd+⌫ usually sends"), ("", ""),
                ("**bold**", ""), ("_slanted_", "or *slanted*"), ("`code`", ""), ("~~gone~~", ""), ("", ""),
                ("right click  long press", "a note's menu: copy, tick it off, delete it"),
            ])
        } else if self.search.is_some() {
            ("Search", vec![("a-z", "words, or parts of them, in any order"), ("↑ ↓", "choose"), ("enter", "go there"), ("alt ← →  alt ⌫", "word by word; alt ⌫ deletes a word"), ("esc", "never mind")])
        } else if self.offer.is_some() {
            ("Gimme: a short putt, 15 minutes or less", vec![("← →", "other small things"), ("space", "done"), ("enter", "open its mission; a tap too"), ("esc", "not now"), ("swipe", "sideways others, up done, down not now")])
        } else if self.open {
            ("This mission", vec![
                ("↑ ↓", "move"), ("← →", "other missions"), ("space", "done, along with its steps"),
                ("enter", "a glory: show/hide its steps, or add the first one; a step: fold them away; the tagline or about: edit"), ("e", "edit anything"),
                ("a", "add a step to the picked glory, else a glory; + adds a step too"), ("A", "add a glory; 15m or 2h sets its size"), ("tab  →", "show or hide steps"), ("s", "status"),
                ("d", "declined: you've decided not to do it; d again takes it back"),
                ("c", "close the mission once all is done"), ("n", "new agent session on this glory or step, or the mission with none picked"),
                ("r", "resume its last session, or the mission's with none picked"), ("p", "open the repo in your editor"),
                ("o", "open its first link"), ("t", "go to what it mentions"),
                ("tap  click", "a mark ticks it; the text picks the row, or does what enter does if it's already picked"),
                ("shift ↑ ↓, or a drag", "mark a run of rows; ctrl+a marks them all"), ("y", "copy the marked rows, or the one under the cursor, as written"),
                ("while typing: shift ← → ↑ ↓", "select text; ctrl+a again at the start selects it all"), ("ctrl c  ctrl x", "copy, or cut, what's selected"),
                ("m  right click  long press", "a menu for the row, with only what it can do right now"),
                ("swipe", "left not today, right back one, up done (its row, else all), down back"),
                ("/", "search"), ("u", "undo"), ("esc", "back"),
            ])
        } else {
            ("glories", vec![
                ("← →", "missions"), ("↑ ↓", "little glories; the missions follow"), ("space", "done: the glory, or a mission's only glory"), ("enter", "open the mission"),
                ("tab", "notes"), ("/", "search every mission"), ("g", "gimme something small"), ("f  1-9  0", "focus on one type, or all again"), ("z", "only awake, only napping, or everything"),
                ("x", "not today"), ("c", "close the mission once all is done"), ("m  right click  long press", "a menu for the picked glory, or the mission"), ("u", "undo"), ("q", "bye"),
                ("tap  click", "a card opens its mission; a glory in the list picks it, again opens it"), ("swipe  scroll", "sideways turns the cards; up and down moves through the list"),
            ])
        }
    }

    fn draw(&mut self, w: i32, h: i32) -> Canvas {
        self.size = (w, h);
        self.link_hrefs.borrow_mut().clear();
        let mut spots: Vec<(Target, f32, f32)> = vec![];
        let mut caret: Option<(i32, i32)> = None;
        let mut cv = Canvas::new(w, h);
        let (night, text, soft, faint) = (hex(NIGHT), hex(TEXT), hex(SOFT), hex(FAINT));
        let wide_screen = w >= 100;
        let pw = if wide_screen { (w * 3 / 10).clamp(32, 44) } else { 0 };
        let left = w - pw;
        let shown = self.shown();
        let week_h = if h >= 32 { 7 } else { 0 };
        let strip = if wide_screen { 0 } else { 2 };
        // Everything under the greeting starts at `top`; the types sit between it and the deck.
        let top = 6;
        let deck_y = if h >= 32 { 8 } else { 7 };
        let deck_h = (h - deck_y - 1 - week_h - strip).max(8);

        // The focused mission's box, grown when it is open.
        let (cw, ch) = ((left * 6 / 10).clamp(30, 50), (deck_h - 3).clamp(7, 12));
        let lerp = |a: i32, b: i32| (a as f32 + (b - a) as f32 * self.grow).round() as i32;
        let (fw, fh) = (lerp(cw, left - 6), lerp(ch, (h - top - 2).max(4)));
        let (fx, fy) = ((left - fw) / 2, lerp(deck_y + (deck_h - ch) / 2, top));
        let (cx, cy) = (fx as f32 + fw as f32 / 2.0, fy as f32 + fh as f32 / 2.0);

        // Night sky, then the glory around the mission's shadow.
        cv.shade(|x, y, _| {
            let base = mix(hex(0x1D2932), hex(0x141C22), y / (h * 2) as f32);
            let d = round_box(x - cx, y - cy * 2.0, fw as f32 / 2.0, fh as f32, 8.0).max(0.0);
            let c = spectrum(d / 13.0 + 0.02);
            let ripple = 0.72 + 0.28 * (d / 13.0 * std::f32::consts::TAU).cos();
            mix(base, c, 0.26 * ripple * (-d / 17.0).exp())
        });

        // Hello on the left; date, time and weather on the right.
        let clock = Local::now();
        let part = Self::part(clock.hour());
        let hello = self.hellos[part].as_deref().unwrap_or(self.profile.hellos[part][clock.ordinal() as usize % 3]);
        cv.put(3, 1, hello, text, true, false);
        // How much is napping is nothing to be greeted with, unless you went to look.
        let napping = self.side == Some(Side::Napping);
        let here = self.shown().into_iter().filter(|&p| self.awake(p) != napping).count();
        let are = if here == 1 { "thing is" } else { "things are" };
        let mut line = match (here, napping) {
            (0, false) => "nothing is rolling.".into(),
            (0, true) => "nothing is napping.".into(),
            (n, false) => format!("{} {are} rolling.", count(n)),
            (n, true) => format!("{} {are} napping. No rush.", count(n)),
        };
        line[..1].make_ascii_uppercase();
        // The "music day" greeting only makes sense with no focus chosen.
        if self.only.is_none() {
            if let Some(t) = self.greeting_type() {
                let mut day = format!("{t} day. {line}");
                day[..1].make_ascii_uppercase();
                line = day;
            }
        }
        cv.put(3, 2, &line, soft, false, false);
        // What got done today, one line under the greeting; nothing when nothing is done.
        let mut caught: Vec<(f32, String)> = self.glories.iter().filter_map(|it| {
            let at = it.done? + LINGER;
            let name = it.done_name.clone().unwrap_or_else(|| self.bare(&it.text));
            (self.now >= at && self.today(at - LINGER)).then(|| (at, name))
        }).collect();
        caught.extend(self.finished.iter().filter(|f| self.today(f.1)).map(|&(p, at)| (at, self.missions[p].name.clone())));
        caught.sort_by(|a, b| b.0.total_cmp(&a.0));
        if !caught.is_empty() {
            let room = (w - 6) as usize;
            let mut names: Vec<&str> = vec![];
            let mut used = 0usize;
            for (_, name) in &caught {
                let add = if names.is_empty() { name.width() } else { 3 + name.width() };
                if used + add + 14 > room && !names.is_empty() { break }
                names.push(name); used += add;
            }
            let rest = caught.len() - names.len();
            let mut line = format!("✦ {} today: {}", caught.len(), names.join(" · "));
            if rest > 0 { line.push_str(&format!(" · +{rest}")) }
            cv.put(3, 3, &cut(&line, room), mix(soft, hex(GOLD), 0.45), false, false);
        }
        let right = |cv: &mut Canvas, y: i32, s: &str, c: C, bold: bool| cv.put(w - 3 - s.width() as i32, y, s, c, bold, false);
        right(&mut cv, 1, &clock.format("%H:%M").to_string(), text, true);
        right(&mut cv, 2, &clock.format("%a %-d %b").to_string(), soft, false);
        right(&mut cv, 3, &self.weather, faint, false);
        let (line, since) = match &self.said {
            Some((s, t)) => (s.as_str(), self.now - t),
            None => (self.reminder.as_ref().filter(|r| self.glories[r.0].done.is_none()).map_or("", |r| r.1.as_str()), 9.0),
        };
        cv.put(3, 4, &cut(line, (w - 6) as usize), mix(night, hex(GOLD), ease(since / 0.9)), false, false);

        // The focuses: a few, and how many more there are. While you're choosing, all of them.
        if self.grow < 0.5 {
            let y = if h >= 32 { 6 } else { 5 };
            // At the other end, an open eye if you're only looking at what's awake, a closed one for napping.
            // Terminals draw these two columns wide. Their room is kept, so nothing moves when one appears.
            let end = left - 7;
            if let Some(side) = self.side { cv.put(left - 5, y, if side == Side::Awake { EYE } else { SHUT }, text, false, false); }
            let types = self.types();
            let picked = self.only.as_ref().and_then(|t| types.iter().position(|o| o == t));
            let open = self.row > 0.5;
            let mut show: Vec<usize> = (0..types.len()).filter(|&n| open || n < FEW || picked == Some(n)).collect();
            let long = |show: &[usize], gap: i32| 6 + show.iter().map(|&n| types[n].width() as i32 + gap).sum::<i32>() + if show.len() < types.len() { 2 } else { -gap };
            let gap = if open && long(&show, 3) > end { 2 } else { 3 };
            while long(&show, gap) > end && let Some(at) = show.iter().rposition(|&n| picked != Some(n)) { show.remove(at); }
            // The ones that come and go do so softly.
            let soft_in = |c: C| mix(night, c, (2.0 * self.row - 1.0).abs());
            let mut x = cv.put(3, y, "all", if picked.is_none() { text } else { faint }, picked.is_none(), false) + gap;
            for &n in &show {
                let (t, on) = (&types[n], picked == Some(n));
                x = cv.put(x, y, t, if on { tint(t) } else if n < FEW { faint } else { soft_in(faint) }, on, false) + gap;
            }
            if show.len() < types.len() { cv.put(x, y, &format!("+{}", types.len() - show.len()), soft_in(faint), false, false); }
        }

        // The week.
        if week_h > 0 {
            let y = h - week_h - 1;
            let col = (left - 6) / 7;
            for (d, (events, idea)) in self.week.iter().enumerate() {
                let day = clock - Days::minutes(crate::store::day_start()) + Days::days(d as i64);
                let x = 3 + d as i32 * col;
                let room = (col - 1).max(1) as usize;
                cv.put(x, y, &format!("{} {}", day.format("%a"), day.day()), if d == 0 { text } else { faint }, d == 0, false);
                let mut r = y + 1;
                // Six rows a day. The time always stays readable, and so does how much didn't fit.
                let fits = if events.len() > 6 { 5 } else { 6 };
                for (title, time) in events.iter().take(fits) {
                    let title = if time.is_empty() { cut(title, room) } else { format!("{} {time}", cut(title, room.saturating_sub(6).max(1))) };
                    cv.put(x, r, &title, soft, false, false);
                    r += 1;
                }
                if events.len() > fits { cv.put(x, r, &format!("and {} more", events.len() - fits), faint, false, false); r += 1 }
                let idea = self.ideas.iter().find(|i| i.0 == d && self.glories[i.1].done.is_none()).map_or(idea, |i| &i.2);
                // Three lines if they fit above the keys.
                for l in wrap(idea, room).iter().filter(|l| !l.is_empty()).take((h - 1 - r).clamp(0, 3) as usize) { cv.put(x, r, &cut(l, room), hex(0x8AD6B8), false, true); r += 1 }
            }
        }

        let calm = !self.open && self.edit.is_none() && self.offer.is_none() && self.search.is_none();
        if pw > 0 {
            let x = left + 1;
            let room = (pw - 5).max(10) as usize;
            let mut y = top;
            cv.put(x, y, "little glories", text, true, false);
            y += 2;
            let picked = self.picked_win();
            let full = if h >= 32 { 3 } else { 2 };
            // A long list shows the part around the picked one, so the notes keep their place on screen.
            let mut wins = self.wins();
            let cap = ((h * 6 / 10 - y) / full).max(2) as usize;
            let mut rest = 0;
            if wins.len() > cap {
                let at = picked.and_then(|p| wins.iter().position(|&i| i == p)).unwrap_or(0);
                rest = wins.len() - cap;
                wins = wins.split_off((at + 1).saturating_sub(cap).min(rest));
                wins.truncate(cap);
            }
            for i in wins {
                let it = &self.glories[i];
                let a = accent(&self.missions[it.mission]);
                // The gap closes softly once a glory has gone.
                let left_over = it.done.map_or(9.0, |d| LINGER - (self.now - d));
                if left_over < FOLD { y += (full as f32 * left_over / FOLD).round() as i32; continue }
                let on = calm && picked == Some(i);
                if it.done.is_some() { cv.glow(x, y, a, 0.5 * (left_over / LINGER)) }
                cv.put(x, y, self.mark(it.done, false, on), a, false, false);
                let lines = if on {
                    flow(&self.rich(&it.text, text), room - 2).into_iter().take((full - 1) as usize).collect()
                } else {
                    vec![clip(self.rich(&it.text, soft), room - 2)]
                };
                for (k, l) in lines.iter().enumerate() {
                    cv.ink(x + 2, y + k as i32, &self.swept(l.clone(), it.done), on);
                }
                let who = if let Some(d) = it.left.filter(|d| *d <= SOON) { days(d) } else if it.yours { length(it.mins) } else { "an agent can do it".into() };
                let sub = plain(&cut(&format!("{} · {who}", self.missions[it.mission].name), room - 2), faint);
                cv.ink(x + 2, y + lines.len() as i32, &sub, false);
                spots.push((Glory(i), x as f32 + 0.5, y as f32 * 2.0 + 1.0));
                y += full;
            }
            if rest > 0 { cv.put(x + 2, y, &format!("and {rest} more"), faint, false, false); y += full - 1 }
            // Notes, each with a ring in its own colour and its points tucked under it.
            y += 1;
            self.notes_y = y;
            if y < h - 2 {
                cv.put(x, y, "notes", text, true, false);
                y += 1;
                for note in &self.notes {
                    if note.text.is_empty() { continue }
                    if note.depth == 0 && h >= 32 { y += 1 }
                    let (at, hue) = (x + note.depth as i32 * 2, note_hue(note.hue));
                    for (k, l) in flow(&self.rich(&note.text, if note.depth == 0 { soft } else { faint }), (room - 2).saturating_sub(note.depth * 2).max(6)).iter().take(3).enumerate() {
                        if y >= h - 1 { break }
                        if k == 0 { cv.put(at, y, if note.depth == 0 { "◎" } else { "◦" }, hue, false, false); }
                        cv.ink(at + 2, y, l, false);
                        y += 1;
                    }
                }
            }
        } else if !self.open {
            // On a narrow screen the picked win sits on one line under the deck.
            let y = h - 3;
            let closing = self.wins().into_iter().filter(|&i| self.glories[i].done.is_some()).max_by(|&a, &b| self.glories[a].done.partial_cmp(&self.glories[b].done).unwrap());
            if let Some(i) = closing.or(self.picked_win()) {
                let it = &self.glories[i];
                let a = accent(&self.missions[it.mission]);
                cv.put(3, y, self.mark(it.done, false, true), a, false, false);
                let end = cv.put(5, y, "", soft, false, false);
                let ink = clip(self.rich(&it.text, text), (w - 24).max(4) as usize);
                cv.ink(end, y, &self.swept(ink, it.done), false);
                right(&mut cv, y, &if it.yours { length(it.mins) } else { "agent".into() }, faint, false);
                spots.push((Glory(i), 3.5, y as f32 * 2.0 + 1.0));
            }
        }

        // The deck, far missions first. Missions lean while they travel and stand straight once they arrive.
        self.cards.clear();
        {
            let lean = ((self.at as f32 - self.pos) * -7.0).clamp(-9.0, 9.0);
            let mut order: Vec<usize> = (0..shown.len()).filter(|&i| self.away(i, shown.len()).abs() < 2.6).collect();
            order.sort_by(|&a, &b| self.away(b, shown.len()).abs().total_cmp(&self.away(a, shown.len()).abs()));
            for i in order {
                let p = shown[i];
                let d = self.away(i, shown.len());
                let front = i == self.at;
                if !front && self.grow > 0.6 { continue }
                if self.flight.as_ref().is_some_and(|f| f.way == Way::Back && f.mission == p) { continue }
                let (w1, h1) = if front { (fw, fh) } else { (cw, ch) };
                let (face, marks) = self.face(p, w1, h1, front && self.grow > 0.5);
                let mut x = cx + d.clamp(-1.0, 1.0) * cw as f32 * 0.74 + (d - d.clamp(-1.0, 1.0)) * cw as f32 * 0.4;
                let settled = lean == 0.0;
                if settled { x = (x - w1 as f32 / 2.0).round() + w1 as f32 / 2.0 }
                let mut yy = if front { cy } else { cy + d.abs().min(1.0) };
                if settled { yy = (yy - h1 as f32 / 2.0).round() + h1 as f32 / 2.0 }
                let fade = (d.abs() * 0.52).min(0.8).max(if front { 0.0 } else { self.grow });
                let (dx, dy) = if front && self.offer.is_none() { self.carried() } else { (0.0, 0.0) };
                cv.lined_card(&face, Pose { x: x + dx, y: yy + dy, roll: lean * (1.0 - self.grow) + dx * 0.6 }, accent(&self.missions[p]), night, fade, left, Some(self.lines[p]));
                self.cards.push((i, (x - w1 as f32 / 2.0).round() as i32, (yy - h1 as f32 / 2.0).round() as i32, w1, h1));
                if front && self.offer.is_none() && let Some((what, _)) = self.verdict() {
                    let above = ((yy - h1 as f32 / 2.0 + dy) as i32 - 1).max(0);
                    cv.put((x + dx) as i32 - what.len() as i32 / 2, above, what, hex(GOLD), true, false);
                }
                if front {
                    let (x0, y0) = (x - w1 as f32 / 2.0, yy - h1 as f32 / 2.0);
                    for (it, lx, ly) in marks.spots {
                        // On the main screen a win's ring starts from the list, not from the mission.
                        let spot = (it, x0 + lx as f32 + 0.5, (y0 + ly as f32) * 2.0 + 1.0);
                        if self.open { spots.push(spot) } else { spots.insert(0, spot) }
                    }
                    if let Some((lx, ly)) = marks.caret { caret = Some((x0 as i32 + lx, y0 as i32 + ly)) }
                }
            }
            if let Some(f) = &self.flight {
                let (face, _) = self.face(f.mission, cw, ch, false);
                let a = accent(&self.missions[f.mission]);
                if f.way == Way::Closed {
                    // Finished missions don't get thrown: they rise and turn into light.
                    let t = ((self.now - f.at) / RISE).clamp(0.0, 1.0);
                    let mut face = face;
                    for l in &mut face.letters { l.3 = mix(l.3, spectrum(l.0 as f32 / cw as f32 + t), (t * 3.0).min(1.0)) }
                    // All the way up and out through the top of the screen.
                    let y = cy - t.powf(1.8) * (cy + ch as f32 / 2.0 + 3.0);
                    cv.lined_card(&face, Pose { x: cx, y, roll: 0.0 }, mix(a, hex(GOLD), t), mix(night, spectrum(0.3 + t * 0.5), 0.35), t * 0.6, w, Some(self.lines[f.mission]));
                } else {
                    let t = ((self.now - f.at) / THROW).clamp(0.0, 1.0);
                    let away = if f.way == Way::Back { 1.0 - ease(t) } else { t * t };
                    let (fx0, fy0) = (f.from.0 * (1.0 - t), f.from.1 * (1.0 - t));
                    let pose = Pose { x: cx + fx0 - away * cw as f32 * 1.3, y: cy + fy0 - away * 7.0, roll: -away * 26.0 };
                    cv.lined_card(&face, pose, a, night, away * 0.5, left, Some(self.lines[f.mission]));
                }
            }
            if shown.is_empty() && self.flight.is_none() {
                let s = "Nothing here until tomorrow.";
                cv.put((left - s.len() as i32) / 2, cy as i32, s, soft, false, false);
            } else if self.grow < 0.3 && deck_h > ch + 2 {
                let n = shown.len() as i32;
                for i in 0..n {
                    let on = i as usize == self.at;
                    let c = if on { accent(&self.missions[shown[i as usize]]) } else { faint };
                    cv.put((left - n * 2) / 2 + i * 2, fy + fh + 1, if on { "●" } else { "·" }, c, false, false);
                }
            }
        }

        // The notes mission grows out of the notes list, or up from the bottom when there's no list.
        if self.sheet > 0.0 {
            let t = self.sheet;
            cv.dim(hex(0x10171C), 0.6 * t);
            let (tw, th) = ((w - 8).clamp(16, 124), (h - 6).clamp(6, 38));
            let to = [(w - tw) / 2, (h - th) / 2, tw, th];
            let from = if wide_screen { [left - 1, self.notes_y - 1, pw - 1, (h - self.notes_y).max(4)] } else { [to[0], h - 3, tw, 4] };
            let [x, y, sw, sh] = std::array::from_fn(|k| (from[k] as f32 + (to[k] - from[k]) as f32 * t).round() as i32);
            let (face, at, note_spots) = if t > 0.5 { self.notes_face(sw, sh) } else { (Face::new(sw, sh), None, vec![]) };
            let pose = Pose { x: x as f32 + sw as f32 / 2.0, y: y as f32 + sh as f32 / 2.0, roll: 0.0 };
            cv.card(&face, pose, hex(0xB9A5E8), night, 0.0, w);
            if let Some((lx, ly)) = at { caret = Some((x + lx, y + ly)) }
            if sw >= 84 { caret = None }
            for (n, lx, ly) in note_spots { spots.push((Note(n), x as f32 + lx as f32 + 0.5, (y as f32 + ly as f32) * 2.0 + 1.0)) }
        }

        // Completions float next to the cursor, unless the notes mission has them beside it.
        let (_, hints) = self.suggest();
        if let (Some((x, y)), false) = (caret, hints.is_empty()) {
            let (pw, ph) = (46.min(w - 2), hints.len() as i32 + 2);
            let mut f = Face::new(pw, ph);
            let pick = self.edit.as_ref().map_or(0, |e| e.pick.min(hints.len() - 1));
            for (n, Hint { insert, what, c, .. }) in hints.iter().enumerate() {
                let y = n as i32 + 1;
                f.put(3, y, insert, *c, n == pick);
                let at = 3 + insert.width().max(12) as i32 + 2;
                f.put(at, y, &cut(what, (pw - at - 2).max(4) as usize), if n == pick { text } else { faint }, false);
            }
            let x = (x - 2).clamp(1, (w - pw - 1).max(1));
            let y = if y + 1 + ph < h { y + 1 } else { y - ph };
            let pose = Pose { x: x as f32 + pw as f32 / 2.0, y: y as f32 + ph as f32 / 2.0, roll: 0.0 };
            cv.card(&f, pose, hex(GOLD), night, 0.0, w);
        }

        // Where a click or tap on a gimme opens it.
        let mut gimme_at = None;
        // "Give me something": one small mission, everything else steps back.
        if let Some(o) = &self.offer {
            let t = ease((self.now - o.at) / 0.6);
            cv.dim(hex(0x10171C), if o.first { 0.72 * t } else { 0.72 });
            let (ow, oh) = (44.min(w - 4), 11);
            // What a gimme is, above the mission: a big title when there's room, and two lines.
            let mut about: Vec<String> = vec![];
            for part in ["In golf, a putt too short to bother taking.".to_string(), format!("Here, {QUICK} minutes or less. You still putt.")] {
                about.extend(wrap(&part, ow.max(10) as usize));
            }
            let big = w >= GIMME_W + 4 && h >= about.len() as i32 + oh + 10;
            let title = if big { 6 } else { 2 };
            let lines = title + about.len() as i32;
            // On a short screen the mission moves down to make room; on a tiny one the text goes.
            let my = ((h - oh) / 2).max(lines + 2).min(h - oh - 1);
            let first = my - 1 - lines;
            if first >= 0 {
                let shown = if o.first { t } else { 1.0 };
                for y in first..first + lines {
                    for x in (w - ow) / 2 - 2..(w + ow) / 2 + 2 { cv.set(x, y, ' ', soft, 0); }
                }
                if big { gimme(&mut cv, (w - GIMME_W) / 2, first * 2, if o.first { self.now - o.at } else { 9.0 }) }
                else { cv.put((w - 5) / 2, first, "Gimme", mix(hex(0x10171C), hex(GOLD), shown), true, false); }
                for (n, l) in about.iter().enumerate() {
                    cv.put((w - l.width() as i32) / 2, first + title + n as i32, l, mix(hex(0x10171C), soft, shown), false, false);
                }
            }
            let mx = (w - ow) / 2;
            let (mx, my) = (mx as f32 + ow as f32 / 2.0, my as f32 + oh as f32 / 2.0);
            let small = |i: usize| {
                let it = &self.glories[i];
                let p = &self.missions[it.mission];
                let mut f = Face::new(ow, oh);
                f.put(3, 1, &p.name, accent(p), false);
                f.right(1, &length(it.mins), faint);
                for (n, l) in flow(&self.rich(&it.text, text), ow.max(12) as usize - 6).iter().take(4).enumerate() { f.ink(3, 4 + n as i32, l, true) }
                f.put(3, oh - 2, "space done  ↵ open  ←→ others  esc close", faint, false);
                (f, accent(p))
            };
            let (f, a) = small(o.glory);
            gimme_at = Some((0, (mx - ow as f32 / 2.0).round() as i32, (my - oh as f32 / 2.0).round() as i32, ow, oh));
            let rest = 1.0 - t;
            // Going back, the earlier mission flies in again from where it was thrown.
            if let (true, Some((i, _))) = (o.back, o.leaving) {
                let (under, tint) = small(i);
                cv.card(&under, Pose { x: mx, y: my, roll: 0.0 }, tint, night, t * 0.6, w);
            }
            let pose = if o.back { Pose { x: mx - rest * 60.0, y: my - rest * 4.0, roll: -24.0 * rest } }
                else { Pose { x: mx, y: my + rest * 9.0, roll: rest * 11.0 } };
            let (dx, dy) = self.carried();
            let pose = Pose { x: pose.x + dx, y: pose.y + dy, roll: pose.roll + dx * 0.6 };
            cv.card(&f, pose, a, night, rest * 0.7, w);
            if let Some((what, _)) = self.verdict() {
                let above = ((my + dy - oh as f32 / 2.0) as i32 - 1).max(0);
                cv.put((mx + dx) as i32 - what.len() as i32 / 2, above, what, hex(GOLD), true, false);
            }
            if let (false, Some((i, at))) = (o.back, o.leaving) {
                let t = ((self.now - at) / THROW).clamp(0.0, 1.0);
                let (f, a) = small(i);
                cv.card(&f, Pose { x: mx - t * t * 60.0, y: my - t * 4.0, roll: -24.0 * t }, a, night, t * 0.5, w);
            }
            spots.push((Glory(o.glory), mx, my * 2.0));
        }
        self.cards.extend(gimme_at);

        self.draw_search(&mut cv, night);

        // A closed glory's ring of light, passing over everything.
        for b in &self.blooms {
            let t = (self.now - b.at) / BLOOM;
            if t < 0.0 { continue }
            let (r, strength) = (ease(t) * b.reach, (1.0 - t).powi(2) * 0.75);
            let thick = (4.0 + 7.0 * t) * (b.reach / 62.0).sqrt();
            cv.shade(|x, y, c| {
                let band = ((x - b.x).hypot(y - b.y) - r) / thick;
                if band.abs() > 2.0 { return c }
                mix(c, spectrum(0.42 + band * 0.2), strength * (-band * band * 1.6).exp())
            });
        }

        // Help for this screen, on a mission of its own.
        if let Some(at) = self.help {
            let t = ease((self.now - at) / 0.45);
            cv.dim(hex(0x10171C), 0.72 * t);
            let (title, keys) = self.keys();
            let (hw, hh) = (58.min(w - 4), (keys.len() as i32 + 5).min(h - 2));
            let mut f = Face::new(hw, hh);
            f.put(3, 1, title, text, true);
            for (n, (key, what)) in keys.iter().enumerate() {
                let y = 3 + n as i32;
                if y >= hh - 1 { break }
                f.ink(3, y, &self.marked(key, hex(GOLD), what.is_empty() || key.starts_with('_')), false);
                f.put(16, y, &cut(what, (hw - 19).max(4) as usize), soft, false);
            }
            let x = ((w - hw) / 2) as f32 + hw as f32 / 2.0;
            let y = ((h - hh) / 2) as f32 + hh as f32 / 2.0;
            cv.card(&f, Pose { x, y: y + (1.0 - t) * 7.0, roll: 0.0 }, hex(GOLD), night, (1.0 - t) * 0.8, w);
        }

        // `n` on the carousel: name, key, types, status, repo and about, and whatever suggests itself.
        if let Some(form) = &self.new {
            cv.dim(hex(0x10171C), 0.72);
            let hints = self.new_hints();
            let labels = ["name", "key", "types", "status", "repo", "about"];
            let (fw, fh) = (54.min(w - 4), (NEW_FIELDS as i32 * 2 + 3 + hints.len().min(5) as i32 + 1).min(h - 2));
            let mut f = Face::new(fw, fh);
            f.put(3, 1, "New mission", text, true);
            for (n, label) in labels.iter().enumerate() {
                let y = 3 + n as i32 * 2;
                if y >= fh - 1 { break }
                let on = n == form.field;
                f.put(3, y, label, if on { hex(GOLD) } else { soft }, on);
                let typed: String = form.fields[n].iter().collect();
                let hint = match n {
                    NF_KEY if typed.is_empty() => {
                        let name: String = form.fields[NF_NAME].iter().collect::<String>().trim().to_string();
                        store::key_for(&name).ok()
                    }
                    NF_STATUS if typed.is_empty() => Some("idea".into()),
                    _ => None,
                };
                let (shown, faded) = match &hint { Some(h) if typed.is_empty() => (h.clone(), true), _ => (typed, false) };
                f.put(12, y, &cut(&shown, (fw - 15).max(4) as usize), if faded { hex(0x566973) } else if on { text } else { soft }, false);
            }
            if !hints.is_empty() {
                let y0 = 2 + NEW_FIELDS as i32 * 2;
                for (n, h) in hints.iter().enumerate() {
                    let y = y0 + n as i32;
                    if y >= fh - 1 { break }
                    let on = n == form.pick.min(hints.len() - 1);
                    f.put(5, y, h, if on { hex(GOLD) } else { soft }, on);
                }
            }
            let x = ((w - fw) / 2) as f32 + fw as f32 / 2.0;
            let y = ((h - fh) / 2) as f32 + fh as f32 / 2.0;
            cv.card(&f, Pose { x, y, roll: 0.0 }, hex(GOLD), night, 0.0, w);
        }

        // The right click, long press or `m` menu: a small card of what this row can do, right by it.
        if let Some(menu) = self.menu.clone() {
            let mw = menu.items.iter().map(|it| it.key.width() + it.label.width()).max().unwrap_or(0) as i32 + 8;
            let mh = menu.items.len() as i32 + 2;
            let x = menu.x.clamp(0, (w - mw).max(0));
            let y = if menu.y + mh + 1 < h { menu.y + 1 } else { (menu.y - mh).max(0) };
            let mut f = Face::new(mw, mh);
            for (n, it) in menu.items.iter().enumerate() {
                let on = n == menu.pick;
                f.put(2, 1 + n as i32, it.key, hex(GOLD), on);
                f.put(mw - 2 - it.label.width() as i32, 1 + n as i32, it.label, if on { text } else { soft }, false);
            }
            let pose = Pose { x: x as f32 + mw as f32 / 2.0, y: y as f32 + mh as f32 / 2.0, roll: 0.0 };
            cv.card(&f, pose, hex(GOLD), night, 0.0, w);
            if let Some(m) = &mut self.menu { m.rect = (x, y, mw, mh) }
        }

        let keys = if self.help.is_some() { "any key puts this away" }
            else if self.new.is_some() { "tab/↓ next field   shift+tab/↑ back   enter create   esc never mind" }
            else if self.menu.is_some() { "↑↓ choose   enter do it   esc never mind" }
            else if self.offer.is_some() { "" }
            else if self.search.is_some() { "↑↓ choose   enter go there   esc never mind" }
            else if !hints.is_empty() { "tab complete   ↑↓ choose" }
            else if self.notes_open { "" }
            else if self.edit.is_some() { "enter keep   esc never mind" }
            else if self.open && matches!(self.cursor, Glory(_) | Step(..)) { "↑↓ move   space done   enter steps/add/edit   e edit   a add step   A add glory   esc back" }
            else if self.open { "↑↓ move   space done   enter steps/add/edit   e edit   a add glory   tab steps   esc back" }
            else if w < 110 { "←→ missions   ↑↓ glories   space done   tab notes   g gimme" }
            else { "←→ missions   ↑↓ little glories   space done   enter open   tab notes   / search   f focus   g gimme" };
        cv.put(3, h - 1, &cut(keys, (w - 6) as usize), hex(0x566973), false, false);

        // Goodbye: everything steps back and one last glory forms around the words.
        if let Some((which, at)) = self.bye {
            let t = self.now - at;
            let (phrase, sound, means, _) = BYES[which];
            cv.dim(hex(DARK), ease(t / 0.5));
            if t > 0.3 { cv.px.iter_mut().for_each(|p| p.ch = ' ') }
            let shown = ease(t / 0.8) * (1.0 - ((t - BYE + 0.5) / 0.5).clamp(0.0, 1.0));
            Self::glory(&mut cv, (phrase, sound, means), shown, t * 0.16, 0.0);
        }
        // Arriving: the same glory without words, opening outwards from the first frame.
        if self.hi {
            let out = (self.now / OPEN).clamp(0.0, 1.0);
            cv.dim(hex(DARK), 1.0 - ease(out));
            Self::glory(&mut cv, ("", "", ""), 1.0 - out * out, 0.3 - self.now * 0.3, out);
        }
        self.spots = spots;
        cv.hrefs = self.link_hrefs.borrow().clone();
        self.frame = Some(cv.clone());
        cv
    }
}

/// Puts text on the clipboard two ways, so it works the same locally and over Zellij/SSH: `pbcopy`
/// (a failure, say on Linux, is quietly let go) and an OSC 52 sequence, which a multiplexer passes
/// through to the terminal that's really driving the keyboard.
fn copy_to_clipboard(s: &str) {
    use std::io::Write;
    if let Ok(mut child) = std::process::Command::new("pbcopy").stdin(std::process::Stdio::piped()).spawn() {
        if let Some(mut stdin) = child.stdin.take() { let _ = stdin.write_all(s.as_bytes()); }
        let _ = child.wait();
    }
    print!("\x1b]52;c;{}\x07", base64(s.as_bytes()));
    let _ = std::io::stdout().flush();
}

/// A plain, standard-alphabet base64 encoder - no crate for the one short OSC 52 payload that needs it.
fn base64(bytes: &[u8]) -> String {
    const ALPHA: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        let c = [ALPHA[(n >> 18) as usize & 63], ALPHA[(n >> 12) as usize & 63], ALPHA[(n >> 6) as usize & 63], ALPHA[n as usize & 63]];
        out.push(c[0] as char);
        out.push(c[1] as char);
        out.push(if chunk.len() > 1 { c[2] as char } else { '=' });
        out.push(if chunk.len() > 2 { c[3] as char } else { '=' });
    }
    out
}

/// `glories --shot W H FILE KEYS [PROFILE]`: play keys without a terminal and dump the cells, for checking the look.
/// In KEYS, `.` waits 0.1 s, `>` `<` `v` `^` are arrows, `E` enter, `T` tab, `S` space, `Q` esc, and `[text]` types text.
/// `=N;` picks goodbye number N.
fn shot(a: &[String]) -> std::io::Result<()> {
    let (w, h) = (a[0].parse().unwrap(), a[1].parse().unwrap());
    let mut app = App::new(profile(a.get(4).map_or("home", |s| s)).unwrap());
    app.draw(w, h);
    let (mut literal, mut number) = (false, None::<String>);
    for k in a[3].chars() {
        if let Some(n) = &mut number {
            if k == ';' { app.bye = Some((n.parse().unwrap(), app.now)); number = None } else { n.push(k) }
            continue;
        }
        match k {
            ']' => literal = false,
            c if literal => app.key(KeyCode::Char(c), false),
            '[' => literal = true,
            '=' => number = Some(String::new()),
            '.' => for _ in 0..4 { app.tick(0.025) },
            '>' => app.key(KeyCode::Right, false),
            '<' => app.key(KeyCode::Left, false),
            'v' => app.key(KeyCode::Down, false),
            '^' => app.key(KeyCode::Up, false),
            'E' => app.key(KeyCode::Enter, false),
            'T' => app.key(KeyCode::Tab, false),
            'Q' => app.key(KeyCode::Esc, false),
            'S' => app.key(KeyCode::Char(' '), false),
            c => app.key(KeyCode::Char(c), false),
        }
        app.draw(w, h);
    }
    let cv = app.draw(w, h);
    let mut out = format!("{w} {h}\n");
    for p in &cv.px {
        let c = |c: C| format!("{:02x}{:02x}{:02x}", c[0] as u8, c[1] as u8, c[2] as u8);
        out += &format!("{} {} {} {} {}\n", p.ch as u32, c(p.fg), c(p.half[0]), c(p.half[1]), p.style & BOLD);
    }
    std::fs::write(&a[2], out)
}

/// After a frame is drawn, lays OSC 8 over its (hyper)links by moving the cursor to each one and
/// reprinting it inside the escape: a terminal can only start a hyperlink on text it is printing,
/// not on cells already on screen. The cells come from the finished screen, so nothing looks
/// different - except that command+click now opens it, which terminals do on their own once they
/// see the OSC 8. Zellij passes these through (`osc8_hyperlinks`, on by default).
fn emit_links(cv: &Canvas, buf: &ratatui::buffer::Buffer, out: &mut impl std::io::Write) -> std::io::Result<()> {
    use ratatui::style::{Color, Modifier};
    if cv.hrefs.is_empty() { return Ok(()) }
    // The sign that something is cut off isn't part of the address, or Zellij puts its own guess over the link.
    let id_at = |x: i32, y: i32| { let p = &cv.px[(y * cv.w + x) as usize]; if p.ch == '…' { 0 } else { link_id(p.style) } };
    for (row, c0, c1, id) in links::runs(cv.w, cv.h, id_at) {
        let Some(href) = cv.hrefs.get(id as usize - 1) else { continue };
        write!(out, "\x1b[{};{}H{}", row + 1, c0 + 1, links::open(id, href))?;
        for x in c0..c1 {
            // The second half of a wide letter is drawn by its first.
            if cv.px[(row * cv.w + x) as usize].ch == canvas::REST { continue }
            let Some(cell) = buf.cell((x as u16, row as u16)) else { continue };
            write!(out, "\x1b[0m")?;
            for (m, code) in [(Modifier::BOLD, 1), (Modifier::ITALIC, 3), (Modifier::UNDERLINED, 4), (Modifier::CROSSED_OUT, 9)] {
                if cell.modifier.contains(m) { write!(out, "\x1b[{code}m")? }
            }
            for (c, code) in [(cell.fg, 38), (cell.bg, 48)] {
                if let Color::Rgb(r, g, b) = c { write!(out, "\x1b[{code};2;{r};{g};{b}m")? }
            }
            write!(out, "{}", cell.symbol())?;
        }
        write!(out, "\x1b[0m{}", links::close())?;
    }
    out.flush()
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--shot") && args.len() >= 5 { return shot(&args[1..]) }
    let named = args.first().filter(|a| NAMES.contains(&a.as_str()));
    let name = named.map_or("home", |s| s);
    let rest = &args[named.is_some() as usize..];
    let fail = |e: String| -> ! { eprintln!("glories: {e}"); std::process::exit(2) };
    if let Err(e) = source::welcome(name) { fail(format!("couldn't make a place for your mission files: {e}")) }
    if let Some((dir, _)) = source::places(name) { crate::store::set_day_start(crate::store::day_start_from(&dir)) }
    if !rest.is_empty() {
        match command::run(name, rest) { Ok(out) => { println!("{out}"); return Ok(()) } Err(e) => fail(e) }
    }
    let chosen = profile(name).unwrap_or_else(|e| fail(e));
    let mut term = ratatui::init();
    // Pasted text arrives as one event, not as keys.
    let _ = ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::event::EnableBracketedPaste);
    // Click, tap, drag and scroll all arrive as mouse events once this is on.
    let _ = ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::event::EnableMouseCapture);
    // A crash goes on record too, and then as usual.
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let _ = ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::event::DisableBracketedPaste);
        let _ = ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::event::DisableMouseCapture);
        trouble::note("crash", &p.to_string());
        usual(p)
    }));
    let mut app = App::new(chosen);
    if let Some((dir, _)) = source::places(name) {
        app.outside = Some(outside::watch(&dir.join("settings")));
        app.writer = words::writer(&dir.join("settings"));
        app.dir = Some(dir);
    }
    let mut last = Instant::now();
    let mut mouse_on = true;
    let result = (|| -> std::io::Result<()> {
        let mut looked = Instant::now();
        let mut stdout = std::io::stdout();
        while !app.quit {
            // A jump hands the pane to another Zellij tab; capture stays off from just before that
            // until it settles, so the tab that gets focus isn't fighting our escape codes.
            if app.mouse_live != mouse_on {
                mouse_on = app.mouse_live;
                let _ = if mouse_on { ratatui::crossterm::execute!(stdout, ratatui::crossterm::event::EnableMouseCapture) }
                    else { ratatui::crossterm::execute!(stdout, ratatui::crossterm::event::DisableMouseCapture) };
            }
            let mut cv = Canvas::new(1, 1);
            let done = term.draw(|f| {
                let a = f.area();
                cv = app.draw(a.width as i32, a.height as i32);
                cv.write(f.buffer_mut());
            })?;
            // The frame is down; lay (hyper)links over it too, for a terminal that still lets a
            // modified click through capture (cmd+shift+click, say) - everything else, `tap` handles.
            emit_links(&cv, done.buffer, &mut stdout)?;
            // Look for changes from elsewhere once a second. Nothing is drawn unless there are any.
            if app.profile.source.live() {
                let minute = Local::now().minute();
                let redraw = loop {
                    if looked.elapsed() >= LOOK { looked = Instant::now(); if app.look() { break true } }
                    if app.moving() || event::poll(LOOK.saturating_sub(looked.elapsed()))? { break false }
                    if Local::now().minute() != minute { break true }
                };
                if redraw { continue }
            }
            // Sleep until a key or the next minute unless something is in motion.
            let moving = app.moving();
            let minute = Duration::from_millis(60_050 - (Local::now().timestamp_millis() % 60_000) as u64);
            let ready = event::poll(if moving { Duration::from_millis(24) } else { minute })?;
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            app.tick(if moving { dt.min(0.06) } else { 0.0 });
            while ready {
                let event = event::read()?;
                // A swipe is dozens of wheel steps. Take all that have arrived before drawing
                // again, or the screen trails behind the finger.
                use ratatui::crossterm::event::MouseEventKind as MK;
                let wheel = matches!(event, Event::Mouse(m) if matches!(m.kind, MK::ScrollUp | MK::ScrollDown | MK::ScrollLeft | MK::ScrollRight));
                match event {
                    Event::Key(k) if k.kind != KeyEventKind::Release => {
                        // Ctrl+c quits, unless something's being typed or picked - there it copies instead.
                        if k.modifiers.contains(KeyModifiers::CONTROL) && k.code == KeyCode::Char('c') && app.edit.is_none() && app.search.is_none() {
                            app.quit = true
                        } else { app.press(k.code, k.modifiers) }
                    }
                    Event::Paste(s) => app.paste(&s),
                    Event::Mouse(m) => app.mouse(m),
                    _ => {}
                }
                if !wheel || !event::poll(Duration::ZERO)? { break }
            }
        }
        Ok(())
    })();
    let _ = ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::event::DisableBracketedPaste);
    let _ = ratatui::crossterm::execute!(std::io::stdout(), ratatui::crossterm::event::DisableMouseCapture);
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> App { App::new(profile(name).unwrap()) }

    fn play(app: &mut App, s: &str) {
        for c in s.chars() {
            app.key(match c { '\t' => KeyCode::Tab, '\n' => KeyCode::Enter, '\x1b' => KeyCode::Esc, '↓' => KeyCode::Down, '↑' => KeyCode::Up, c => KeyCode::Char(c) }, false);
            app.draw(120, 40);
        }
    }

    #[test]
    fn a_tagline_can_be_cleared_and_added_again() {
        let mut app = app("demo");
        app.start(Now(0));
        app.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
        play(&mut app, "\n");
        assert_eq!(app.missions[0].now, "");
        // Its row is gone from the mission, too; the first glory moves up.
        let top = |app: &App, big| app.face(0, 80, 40, big).1.spots.iter().filter(|s| matches!(s.0, Glory(_))).map(|s| s.2).min().unwrap();
        app.cursor = NewGlory(0);
        let cleared = (top(&app, true), top(&app, false));
        app.missions[0].now = "words".into();
        assert_eq!((top(&app, true), top(&app, false)), (cleared.0 + 2, cleared.1 + 2));
        app.missions[0].now.clear();
        app.start(Now(0));
        assert_eq!(app.edit.as_ref().unwrap().text.len(), 0);
        // A pasted line break becomes a space, and the text is kept when enter is pressed.
        app.paste("radio\ncheck");
        play(&mut app, "\n");
        assert_eq!(app.missions[0].now, "radio check");
    }

    #[test]
    fn tab_completes_missions_and_glories() {
        let mut app = app("demo");
        play(&mut app, "\t@ra\tand #clock\t\x1b");
        assert_eq!(app.notes[0].text, "@radio and #drums-1");
    }

    #[test]
    fn search_finds_and_goes_there() {
        let mut app = app("demo");
        let i = (0..app.glories.len()).find(|&i| !app.glories[i].steps.is_empty() && app.glories[i].done.is_none()).unwrap();
        let (p, id) = (app.glories[i].mission, app.id(i));
        play(&mut app, &format!("/#{id}\n"));
        assert!(app.open && app.search.is_none() && app.cursor == Glory(i));
        // Letters are only letters in there, a step is found on its own words, and esc leaves everything as it was.
        play(&mut app, "\x1b/qu?x\x1b");
        assert!(app.search.is_none() && app.bye.is_none() && app.help.is_none() && !app.open);
        let step = app.glories[i].steps[0].text.clone();
        play(&mut app, &format!("/{step}\n"));
        assert!(app.cursor == Step(i, 0));
        // A mission put away for today comes back, and undo doesn't bring it a second time.
        play(&mut app, "\x1b");
        app.at = app.shown().iter().position(|&d| d == p).unwrap();
        play(&mut app, "x");
        assert!(!app.deck.contains(&p));
        let key = app.missions[p].key.clone();
        play(&mut app, &format!("/@{key}\n\x1bu"));
        assert_eq!(app.deck.iter().filter(|&&d| d == p).count(), 1);
        assert_eq!(app.shown()[app.at], p);
    }

    #[test]
    fn search_puts_the_nearest_first() {
        let mut app = app("demo");
        let done = |app: &App, t: &Target| matches!(t, Glory(i) if app.glories[*i].done.is_some());
        assert!(app.hits("").iter().all(|t| matches!(t, Now(_))));
        for p in 0..app.missions.len() {
            let hits = app.hits(&app.missions[p].key.clone());
            if app.missions[p].status != DONE { assert!(hits[0] == Now(p)) }
            let first = hits.iter().position(|t| done(&app, t)).unwrap_or(hits.len());
            assert!(hits[first..].iter().all(|t| !matches!(t, Glory(i) if app.glories[*i].done.is_none())), "open work comes before finished");
        }
        assert!(app.hits("zzqx").is_empty());
        play(&mut app, "/zzqx\n");
        assert!(app.search.is_some(), "enter on nothing stays");
    }

    #[test]
    fn main_screen_arrows_and_space_close_wins() {
        let mut app = app("demo");
        let second = app.open_wins()[1];
        play(&mut app, "↓ ");
        assert!(app.glories[second].done.is_some() && app.glories[0].done.is_none());
        play(&mut app, "u");
        assert!(app.glories[second].done.is_none());
    }

    #[test]
    fn finished_glories_sink_and_are_struck_through() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let Glory(first) = app.cursor else { panic!("not on a glory") };
        let p = app.glories[first].mission;
        let before = app.mission_glories(p);
        assert!(app.left_on(p).len() > 1);
        app.close(Glory(first));
        assert_eq!(app.mission_glories(p), before, "it has its moment where it was");
        for _ in 0..60 { app.tick(LINGER / 30.0) }
        let after = app.mission_glories(p);
        let done = after.iter().position(|&i| app.glories[i].done.is_some()).unwrap();
        assert!(after[done..].contains(&first) && after[done..].iter().all(|&i| app.glories[i].done.is_some()));
        assert!(matches!(app.cursor, Glory(i) if app.glories[i].done.is_none()), "the cursor stays with the open ones");
        let row = |t: usize| app.rows(p).iter().position(|r| *r == Glory(t)).unwrap();
        assert!(row(first) > row(after[0]), "the arrows follow the same order");
        assert!(app.swept(vec![('a', hex(TEXT), 0)], app.glories[first].done)[0].2 & STRIKE != 0);
        play(&mut app, "u");
        assert_eq!(app.mission_glories(p), before);
    }

    #[test]
    fn declined_glories_sink_at_once_without_a_gap_and_can_be_taken_back() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let Glory(first) = app.cursor else { panic!("not on a glory") };
        let p = app.glories[first].mission;
        assert!(app.left_on(p).len() > 1);
        play(&mut app, "d");
        assert!(app.glories[first].declined && app.glories[first].done.is_none(), "declining doesn't finish it");
        // Declining doesn't wait out LINGER: it sinks at once.
        let after = app.mission_glories(p);
        assert!(after.iter().rev().take_while(|&&i| app.sunk(i)).any(|&i| i == first));
        // "d" a second time takes it back, same as undo would.
        play(&mut app, "d");
        assert!(!app.glories[first].declined);
        play(&mut app, "d u");
        assert!(!app.glories[first].declined, "undo also reopens it");
        // Two declined glories next to each other leave no blank row between them, screen row for screen row.
        let second = app.left_on(p)[1];
        app.decline(Glory(first));
        app.decline(Glory(second));
        app.cursor = Now(p);
        let glories = app.mission_glories(p);
        let (last, before) = (glories[glories.len() - 1], glories[glories.len() - 2]);
        assert!(app.glories[last].declined && app.glories[before].declined);
        let (_, m) = app.face(p, 60, 40, true);
        let y = |t: usize| m.spots.iter().find(|s| s.0 == Glory(t)).map(|s| s.2).unwrap();
        assert_eq!(y(last), y(before) + 1, "no gap between two sunk glories");
    }

    #[test]
    fn missions_are_edited_in_place() {
        let mut app = app("demo");
        play(&mut app, "\ne now\n");
        assert_eq!(app.glories[0].text, "Run the pedalboard test now");
        play(&mut app, "A");
        play(&mut app, "buy a hub 10m\n");
        let it = app.glories.last().unwrap();
        assert_eq!((it.text.as_str(), it.mins, it.quick, it.n), ("buy a hub", 10, true, 3));
        play(&mut app, "\t");
        play(&mut app, "find one\n ");
        assert!(app.glories.last().unwrap().steps[0].done.is_some() && app.glories.last().unwrap().done.is_none());
    }

    #[test]
    fn reopening_a_glory_keeps_steps_finished_earlier() {
        let mut app = app("demo");
        play(&mut app, "\n\t↓ ");
        app.tick(1.0);
        play(&mut app, "↑ ");
        assert!(app.glories[0].steps.iter().all(|s| s.done.is_some()));
        play(&mut app, "u");
        assert_eq!(app.glories[0].steps.iter().filter(|s| s.done.is_some()).count(), 1);
    }

    #[test]
    fn steps_stay_hidden_until_asked_for() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let (i, p) = (app.current().unwrap(), app.shown()[app.at]);
        assert!(!app.glories[i].steps.is_empty() && !app.stepped(i));
        assert!(!app.rows(p).iter().any(|r| matches!(r, Step(..))));
        use KeyCode::{Char, Left, Right, Tab};
        for (show, hide) in [(Tab, Tab), (Right, Left), (Char('l'), Char('h'))] {
            app.key(show, false);
            assert!(app.stepped(i) && app.shown()[app.at] == p);
            play(&mut app, "↓");
            assert!(app.cursor == Step(i, 0));
            play(&mut app, "↑");
            assert!(app.stepped(i));
            play(&mut app, "↓");
            app.key(hide, false);
            assert!(app.cursor == Glory(i) && !app.stepped(i) && app.shown()[app.at] == p);
        }
        // Leaving the glory folds them again.
        play(&mut app, "\t↑↓");
        assert!(app.cursor == Glory(i) && !app.stepped(i));
        // Once they're on show, the arrow goes on to the next mission.
        app.key(Right, false);
        app.key(Right, false);
        assert_ne!(app.shown()[app.at], p);
    }

    #[test]
    fn enter_shows_steps_adds_one_and_still_edits_tagline() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let (i, p) = (app.current().unwrap(), app.shown()[app.at]);
        assert!(!app.glories[i].steps.is_empty() && !app.stepped(i));
        // A glory with steps: enter shows them, enter again folds them away.
        play(&mut app, "\n");
        assert!(app.stepped(i));
        play(&mut app, "\n");
        assert!(!app.stepped(i));
        // A glory without steps: enter adds the first one, same as tab.
        play(&mut app, "A");
        play(&mut app, "buy a hub\n");
        let bare = app.glories.len() - 1;
        app.cursor = Glory(bare);
        assert!(app.glories[bare].steps.is_empty());
        play(&mut app, "\n");
        play(&mut app, "find one\n");
        assert_eq!(app.glories[bare].steps.len(), 1);
        // On a step, enter folds the list closed instead of editing.
        assert!(app.cursor == Step(bare, 0));
        play(&mut app, "\n");
        assert!(!app.stepped(bare) && app.cursor == Glory(bare));
        // The tagline and about still open for editing.
        app.cursor = Now(p);
        play(&mut app, "\n");
        app.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
        play(&mut app, "so\n");
        assert_eq!(app.missions[p].now, "so");
        app.cursor = About(p);
        play(&mut app, "\n");
        app.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
        play(&mut app, "because\n");
        assert_eq!(app.missions[p].about, "because");
        // `e` edits whatever is under the cursor, steps or no steps.
        app.cursor = Glory(i);
        play(&mut app, "e now\n");
        assert!(app.glories[i].text.ends_with("now"));
    }

    /// A finger travelling `n` cells one way from a cell, then lifted.
    fn swipe(app: &mut App, (col, row): (i32, i32), kind: ratatui::crossterm::event::MouseEventKind, n: i32) {
        app.draw(120, 40);
        for _ in 0..n {
            app.mouse(ratatui::crossterm::event::MouseEvent { kind, column: col as u16, row: row as u16, modifiers: KeyModifiers::NONE });
        }
        app.tick(LIFT + 0.01);
        app.draw(120, 40);
    }

    /// The middle of the front mission's card.
    fn front(app: &mut App) -> (i32, i32) {
        // Past the opening animation, so the cards are where they stay.
        for _ in 0..200 { app.tick(0.05) }
        app.draw(120, 40);
        let c = *app.cards.last().unwrap();
        (c.1 + c.3 / 2, c.2 + c.4 / 2)
    }

    #[test]
    fn a_tap_on_a_card_focuses_it_and_a_swipe_down_lets_go_of_it() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        let at = front(&mut app);
        app.tap(at.0, at.1);
        assert!(app.open);
        swipe(&mut app, at, MK::ScrollUp, THROW_Y);
        assert!(!app.open);
    }

    #[test]
    fn a_focused_card_is_thrown_left_and_turns_back_to_the_right() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        app.press(KeyCode::Right, KeyModifiers::NONE);
        play(&mut app, "\n");
        let (at, here, n) = (front(&mut app), app.at, app.shown().len());
        swipe(&mut app, at, MK::ScrollRight, THROW_X);
        assert_eq!((app.at, app.open, app.shown().len()), (here - 1, true, n));
        swipe(&mut app, at, MK::ScrollLeft, THROW_X - 1);
        assert_eq!(app.shown().len(), n, "short of a throw it springs back");
        swipe(&mut app, at, MK::ScrollLeft, THROW_X);
        assert_eq!(app.shown().len(), n - 1);
    }

    #[test]
    fn a_swipe_up_from_a_glory_finishes_that_glory() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        play(&mut app, "\n");
        let i = app.current().unwrap();
        app.draw(120, 40);
        let (x, y) = app.spot_of(Glory(i));
        swipe(&mut app, (x + 3, y), MK::ScrollDown, THROW_Y);
        assert!(app.glories[i].done.is_some());
    }

    /// Finish everything on the front mission, and leave the cursor at home.
    fn all_done(app: &mut App) -> usize {
        let p = app.shown()[app.at];
        for it in app.glories.iter_mut().filter(|i| i.mission == p) {
            it.done = Some(0.0);
            for s in &mut it.steps { s.done = Some(0.0) }
        }
        p
    }

    #[test]
    fn a_swipe_up_on_the_carousel_finishes_the_mission_without_scrolling() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        let at = front(&mut app);
        let (p, win) = (app.shown()[app.at], app.picked_win());
        swipe(&mut app, at, MK::ScrollDown, THROW_Y * 3);
        assert_eq!((app.picked_win(), app.at), (win, 0), "open work: it stays, and nothing scrolls");
        assert_ne!(app.missions[p].status, DONE);
        all_done(&mut app);
        swipe(&mut app, at, MK::ScrollDown, THROW_Y);
        assert_eq!(app.missions[p].status, DONE);
    }

    #[test]
    fn a_swipe_up_on_a_finished_glory_closes_the_mission_instead_of_reopening_it() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        front(&mut app);
        play(&mut app, "\n");
        let p = all_done(&mut app);
        for _ in 0..200 { app.tick(0.05) }
        app.draw(120, 40);
        let i = app.mission_glories(p)[0];
        let (x, y) = app.spot_of(Glory(i));
        swipe(&mut app, (x + 3, y), MK::ScrollDown, THROW_Y);
        assert!(app.glories[i].done.is_some());
        assert_eq!(app.missions[p].status, DONE);
    }

    #[test]
    fn a_swipe_up_reported_a_row_late_still_finishes_the_glory_under_the_finger() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        play(&mut app, "\n");
        for _ in 0..200 { app.tick(0.05) }
        let i = app.current().unwrap();
        app.draw(120, 40);
        let (x, y) = app.spot_of(Glory(i));
        swipe(&mut app, (x + 3, y - 1), MK::ScrollDown, THROW_Y);
        assert!(app.glories[i].done.is_some());
    }

    #[test]
    fn browsing_turns_one_card_a_swipe_and_a_gimme_can_be_put_away() {
        use ratatui::crossterm::event::MouseEventKind as MK;
        let mut app = app("demo");
        let at = front(&mut app);
        swipe(&mut app, at, MK::ScrollLeft, THROW_X * 2);
        assert_eq!(app.at, 1);
        swipe(&mut app, at, MK::ScrollLeft, THROW_X / 2 + NEXT_CARD * 2);
        assert_eq!(app.at, 4, "a long swipe goes further");
        // Down on the front card puts the mission away for the day.
        let n = app.shown().len();
        swipe(&mut app, at, MK::ScrollUp, THROW_Y);
        assert_eq!(app.shown().len(), n - 1);
        app.press(KeyCode::Char('u'), KeyModifiers::NONE);
        assert_eq!(app.shown().len(), n);
        app.press(KeyCode::Char('g'), KeyModifiers::NONE);
        let first = app.offer.as_ref().unwrap().glory;
        swipe(&mut app, at, MK::ScrollLeft, THROW_X);
        assert_ne!(app.offer.as_ref().unwrap().glory, first);
        swipe(&mut app, at, MK::ScrollUp, THROW_Y);
        assert!(app.offer.is_none());
    }

    #[test]
    fn tap_on_a_glorys_mark_ticks_it_without_moving_the_cursor() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let i = app.current().unwrap();
        app.draw(80, 40);
        let &(_, x, y) = app.spots.iter().find(|s| s.0 == Glory(i)).unwrap();
        assert!(app.glories[i].done.is_none());
        app.tap(x.floor() as i32, ((y - 1.0) / 2.0).round() as i32);
        assert!(app.glories[i].done.is_some());
    }

    #[test]
    fn tap_on_the_picked_glorys_text_does_what_enter_does() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let i = app.current().unwrap();
        assert!(!app.glories[i].steps.is_empty() && !app.stepped(i));
        app.draw(80, 40);
        let &(_, x, y) = app.spots.iter().find(|s| s.0 == Glory(i)).unwrap();
        // A few cells to the right of the mark, still on the same row, lands on the text instead.
        app.tap(x.floor() as i32 + 6, ((y - 1.0) / 2.0).round() as i32);
        assert!(app.stepped(i));
    }

    #[test]
    fn shift_down_marks_rows_for_y_to_copy_as_written() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let p = app.shown()[app.at];
        app.cursor = Now(p);
        app.press(KeyCode::Down, KeyModifiers::SHIFT);
        assert!(app.mark == Some(Now(p)) && app.cursor == About(p));
        assert_eq!(app.marked_text(p), Some(format!("{}\n{}", app.missions[p].now, app.missions[p].about)));
        // A plain arrow afterwards drops the mark instead of extending it.
        app.press(KeyCode::Down, KeyModifiers::NONE);
        assert!(app.mark.is_none());
    }

    #[test]
    fn ctrl_a_marks_every_row_in_the_mission() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let p = app.shown()[app.at];
        let rows = app.rows(p);
        app.press(KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(app.marked_range(p), Some((0, rows.len() - 1)));
        // Esc lets go of it along with the mission.
        app.key(KeyCode::Esc, false);
        assert!(app.mark.is_none());
    }

    #[test]
    fn ctrl_a_twice_selects_all_the_typed_text_and_a_key_replaces_it() {
        let mut app = app("demo");
        let p = app.shown()[app.at];
        app.start(Now(p));
        app.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
        play(&mut app, "hello");
        app.press(KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(app.edit.as_ref().unwrap().cur, 0);
        app.press(KeyCode::Char('a'), KeyModifiers::CONTROL);
        assert_eq!(app.edit.as_ref().unwrap().anchor, Some(5));
        app.press(KeyCode::Char('x'), KeyModifiers::NONE);
        assert_eq!(app.edit.as_ref().unwrap().text.iter().collect::<String>(), "x");
        assert!(app.edit.as_ref().unwrap().anchor.is_none());
    }

    #[test]
    fn shift_left_selects_text_for_backspace_to_take_all_at_once() {
        let mut app = app("demo");
        let p = app.shown()[app.at];
        app.start(Now(p));
        app.press(KeyCode::Char('u'), KeyModifiers::CONTROL);
        play(&mut app, "hello");
        app.press(KeyCode::Left, KeyModifiers::SHIFT);
        app.press(KeyCode::Left, KeyModifiers::SHIFT);
        assert_eq!(app.edit.as_ref().unwrap().anchor, Some(5));
        app.press(KeyCode::Backspace, KeyModifiers::NONE);
        assert_eq!(app.edit.as_ref().unwrap().text.iter().collect::<String>(), "hel");
    }

    #[test]
    fn base64_matches_known_vectors() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    fn outline(app: &App) -> Vec<(usize, &str)> { app.notes.iter().map(|n| (n.depth, n.text.as_str())).collect() }

    #[test]
    fn notes_are_an_outline() {
        let mut app = app("demo");
        let before = app.notes.len();
        play(&mut app, "\tgig\n\tbring cables\nand tape\n\ncall sam\x1b");
        assert_eq!(outline(&app)[..4], [(0, "gig"), (1, "bring cables"), (1, "and tape"), (0, "call sam")]);
        assert_eq!(app.notes.len(), before + 4);
        assert_eq!(app.notes[0].hue, app.notes[2].hue);
        assert_ne!(app.notes[0].hue, app.notes[3].hue);
    }

    #[test]
    fn notes_can_be_changed_joined_and_emptied() {
        let mut app = app("demo");
        play(&mut app, "\t↓!\x1b");
        assert_eq!(app.notes[0].text, "ask about the bench power supply!");
        play(&mut app, "\t↓");
        app.key(KeyCode::Char('u'), true);
        play(&mut app, "\x1b");
        assert_eq!(outline(&app)[..2], [(0, "@radio stations by mood?"), (1, "_rainy_, late, cooking")]);
        play(&mut app, "\tab\ncd");
        app.key(KeyCode::Home, false);
        app.key(KeyCode::Backspace, false);
        play(&mut app, "-\x1b");
        assert_eq!(app.notes[0].text, "ab-cd");
    }

    #[test]
    fn ctrl_u_twice_joins_the_line_above_like_cmd_backspace_does() {
        // ctrl+u clears to the start, like a shell; cmd+⌫ sends exactly that, so once the line is already
        // clear a second ctrl+u must not sit there silently — it joins into the line above.
        let mut app = app("demo");
        play(&mut app, "\tab\ncd");
        app.key(KeyCode::Char('u'), true);
        assert_eq!(app.notes[1].text, "");
        app.key(KeyCode::Char('u'), true);
        play(&mut app, "\x1b");
        assert_eq!(app.notes[0].text, "ab");
    }

    #[test]
    fn a_whole_note_can_be_deleted_and_undone() {
        let mut app = app("demo");
        let before = app.notes.len();
        play(&mut app, "\tgig\n\tbring cables\x1b");
        assert_eq!(outline(&app)[..2], [(0, "gig"), (1, "bring cables")]);
        play(&mut app, "\t");
        app.key(KeyCode::Down, false);
        app.key(KeyCode::Home, false);
        app.press(KeyCode::Backspace, KeyModifiers::CONTROL);
        assert_eq!(app.notes.len(), before + 1); // just the blank line this reopened with
        play(&mut app, "\x1b");
        assert_eq!(app.notes.len(), before);
        app.key(KeyCode::Char('u'), false);
        assert!(app.notes_open);
        assert_eq!(outline(&app)[..2], [(0, "gig"), (1, "bring cables")]);
        assert_eq!(app.notes.len(), before + 2);
    }

    #[test]
    fn ticking_a_note_marks_its_points_and_round_trips_through_storage() {
        use std::{cell::RefCell, rc::Rc};
        struct Heard(Rc<RefCell<Vec<Change>>>);
        impl source::Source for Heard {
            fn load(&self) -> data::Day { data::work() }
            fn send(&self, c: &Change) -> Result<Option<u32>, String> { self.0.borrow_mut().push(c.clone()); Ok(None) }
        }
        let heard = Rc::new(RefCell::new(vec![]));
        let mut app = App::new(Profile { source: Box::new(Heard(heard.clone())), ..profile("work").unwrap() });
        play(&mut app, "\tgig\n\tbring cables\x1b");
        play(&mut app, "\t");
        app.key(KeyCode::Down, false);
        app.press(KeyCode::Char('d'), KeyModifiers::CONTROL);
        assert!(app.notes[1].done && app.notes[2].done, "ticking a note ticks its points too");
        play(&mut app, "\x1b");
        assert!(app.notes[0].done && app.notes[1].done);
        let Some(Change::Notes(lines)) = heard.borrow().last().cloned() else { panic!("no notes change sent") };
        assert!(lines.iter().any(|l| l == "[x] gig"), "ticked notes are stored with a mark: {lines:?}");
        // Reloading those exact lines (what a restart does) brings the tick back.
        app.take_notes(&lines);
        assert!(app.notes[0].done && app.notes[1].done);
        assert_eq!(outline(&app)[..2], [(0, "gig"), (1, "bring cables")]);
        // Ticking it off again takes it back.
        play(&mut app, "\t");
        app.key(KeyCode::Down, false);
        app.press(KeyCode::Char('d'), KeyModifiers::CONTROL);
        play(&mut app, "\x1b");
        assert!(!app.notes[0].done);
    }

    #[test]
    fn the_top_line_grows_and_only_undo_shortens_it() {
        let mut app = app("demo");
        let start = app.line(0);
        app.close(Step(0, 0));
        app.tick(0.03);
        let stepped = app.line(0);
        assert!(stepped.0 > start.0);
        app.close(Glory(0));
        app.tick(0.03);
        let closed = app.line(0);
        assert!(closed.0 > stepped.0 && closed.1 == 0.0);
        // More work on the mission leaves the line where it was.
        app.glories.push(data::Glory { mission: 0, n: 99, text: "More".into(), detail: vec![], done_name: None, mins: 5, yours: true, quick: false, done: None, declined: false, steps: vec![], left: None });
        app.tick(0.03);
        assert_eq!(app.line(0), closed);
        app.reopen(Glory(0));
        assert!(app.line(0).0 < closed.0);
        // One glory is all the reverb box has. Finished, it goes all the way and turns to glory; new work takes the colours back.
        app.close(Glory(10));
        assert_eq!(app.line(6), (1.0, 1.0));
        for _ in 0..200 { app.tick(0.03) }
        assert_eq!(app.lines[6], (1.0, 1.0));
        app.reopen(Glory(10));
        assert_eq!(app.line(6).1, 0.0);
    }

    #[test]
    fn people_can_be_mentioned() {
        let mut app = app("demo");
        play(&mut app, "\tcable for @no\t\x1b");
        assert_eq!(app.notes[0].text, "cable for @noor");
        assert_eq!(app.rich("@noor", hex(TEXT))[0].1, hex(PERSON));
        assert_eq!(app.rich("@nobody", hex(TEXT))[0].1, hex(TEXT));
        play(&mut app, "\t@");
        assert!(app.suggest().1.iter().any(|h| h.insert == "@noor") && app.suggest().1.iter().any(|h| h.insert == "@radio"));
    }

    #[test]
    fn missions_can_be_mentioned_with_hash_too() {
        let mut app = app("demo");
        play(&mut app, "\t#rad");
        assert!(app.suggest().1.iter().any(|h| h.insert == "#radio"), "a mission suggestion follows the glories");
        play(&mut app, "io\x1b");
        assert_eq!(app.notes[0].text, "#radio");
        let p = app.missions.iter().position(|m| m.key == "radio").unwrap();
        assert_eq!(app.rich("#radio", hex(TEXT))[0].1, accent(&app.missions[p]), "#radio takes the mission's colour");
        assert!(app.resolve("#radio") == Some(Now(p)));
    }

    #[test]
    fn a_glory_id_wins_over_a_mission_key_that_reads_the_same() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|g| g.mission == 0 && g.done.is_none() && !g.declined).unwrap();
        let gid = app.id(i);
        // A mission whose key is, letter for letter, some other glory's id.
        app.missions.push(data::Mission {
            key: gid.clone(), name: "Decoy".into(), types: vec!["dev".into()], status: 0,
            moved: String::new(), now: String::new(), about: String::new(), repo: None, hidden: false, closed: None, held: 0.0, created: None,
        });
        assert!(app.resolve(&format!("#{gid}")) == Some(Glory(i)), "the glory answers first");
        assert_eq!(app.refers(&format!("#{gid}")), Some(accent(&app.missions[app.glories[i].mission])), "the glory's own colour, not the decoy mission's");
    }

    #[test]
    fn markdown_reads_well() {
        let app = app("demo");
        let look = |s: &str| app.rich(s, hex(TEXT)).iter().map(|l| (l.0, l.2)).collect::<Vec<_>>();
        assert_eq!(look("a **b** _c_"), [('a', 0), (' ', 0), ('b', BOLD), (' ', 0), ('c', ITAL)]);
        assert_eq!(app.bare("run synth_stats() and 2*3*4 or `a_b_`"), "run synth_stats() and 2*3*4 or a_b_");
        assert_eq!(look("**_x_**"), [('x', BOLD | ITAL)]);
        assert_eq!(app.bare("** _ ` ~~ *"), "** _ ` ~~ *");
        assert_eq!(app.rich("**@radio**", hex(TEXT))[0].1, accent(&app.missions[1]));
    }

    #[test]
    fn a_mission_closes_only_when_everything_on_it_is_done() {
        let mut app = app("demo");
        play(&mut app, "cc");
        assert_eq!(app.deck.len(), 8);
        // Finishing a glory finishes its steps too.
        play(&mut app, "\n ↓c");
        assert!(app.glories[0].steps.iter().all(|s| s.done.is_some()) && app.deck.len() == 8);
        app.cursor = Glory(1);
        play(&mut app, " c");
        assert!(app.deck.len() == 7 && app.missions[0].status == DONE);
        play(&mut app, "u");
        assert!(app.deck[0] == 0 && app.missions[0].status == 0 && app.finished.is_empty());
        // A step added to a finished glory is something left to do.
        play(&mut app, "\n");
        app.cursor = Glory(0);
        play(&mut app, "+one more\nc");
        assert_eq!(app.deck.len(), 8);
    }

    #[test]
    fn the_deck_follows_the_picked_glory() {
        let mut app = app("demo");
        play(&mut app, "↓↓");
        let i = app.picked_win().unwrap();
        assert_eq!(app.shown()[app.at], app.glories[i].mission);
        play(&mut app, "\n");
        assert!(app.open && app.cursor == Glory(i));
        // A mission put away for the day takes its glories along.
        play(&mut app, "\x1bx");
        assert!(!app.wins().contains(&i));
    }

    #[test]
    fn the_picked_glory_belongs_to_the_front_mission() {
        let mut app = app("demo");
        let agrees = |app: &App| app.picked_win().is_none_or(|i| app.shown()[app.at] == app.glories[i].mission);
        for k in [KeyCode::Right, KeyCode::Right, KeyCode::Right, KeyCode::Left, KeyCode::Down, KeyCode::Up, KeyCode::Char('x'), KeyCode::Char('u'), KeyCode::Char('f')] {
            app.key(k, false);
            assert!(agrees(&app), "after {k:?}");
        }
        // The editor has no small things and just one glory: nothing is picked, and space finishes that glory.
        play(&mut app, "0");
        for _ in 0..3 { app.key(KeyCode::Right, false) }
        assert!(app.missions[app.shown()[app.at]].key == "editor" && app.picked_win().is_none());
        play(&mut app, " ");
        assert!(app.glories[6].done.is_some() && app.missions[app.shown()[app.at]].key == "editor");
        play(&mut app, "cu");
        assert!(app.missions[3].status == 0);
        // The drum pads have two: space asks instead of guessing.
        for _ in 0..2 { app.key(KeyCode::Right, false) }
        play(&mut app, " ");
        assert!(app.glories[8].done.is_none() && app.glories[9].done.is_none() && app.said.as_ref().unwrap().0.contains("two things"));
        // After closing one, the deck catches up by itself.
        play(&mut app, "↓ ");
        for _ in 0..80 { app.tick(0.025) }
        assert!(app.picked_win().is_some() && app.follow.is_none() && agrees(&app));
    }

    #[test]
    fn tab_opens_and_closes_notes_and_help_is_everywhere() {
        let mut app = app("demo");
        play(&mut app, "\t\t");
        assert!(!app.notes_open && app.edit.is_none());
        play(&mut app, "\tmilk\n\teggs\t");
        assert!(!app.notes_open);
        assert_eq!(outline(&app)[..2], [(0, "milk"), (1, "eggs")]);
        for open in ["", "\n", "\x1bg", "\x1b\t"] {
            play(&mut app, open);
            play(&mut app, "?");
            assert!(app.help.is_some(), "no help after {open:?}");
            play(&mut app, "?");
            assert!(app.help.is_none());
        }
        play(&mut app, "why?\t");
        assert_eq!(app.notes[0].text, "why?");
    }

    #[test]
    fn a_type_filters_missions_and_wins() {
        let mut app = app("demo");
        let music = app.types().iter().position(|t| t == "music").unwrap() + 1;
        play(&mut app, &music.to_string());
        assert!(!app.shown().is_empty() && app.shown().iter().all(|&p| app.missions[p].types.contains(&"music".to_string())));
        assert!(app.wins().iter().all(|&i| app.missions[app.glories[i].mission].types.contains(&"music".to_string())));
        play(&mut app, "xu0");
        assert_eq!(app.shown().len(), 8);
        for _ in 0..=app.types().len() { play(&mut app, "f") }
        assert!(app.only.is_none());
    }

    #[test]
    fn a_side_is_only_a_filter() {
        let mut app = app("demo");
        let top = |app: &mut App| { let cv = app.draw(140, 42); (0..8 * cv.w).map(|i| cv.px[i as usize].ch).collect::<String>() };
        assert!(app.shown().len() == 8 && top(&mut app).contains("Five things are rolling. "));
        let wins = app.wins();
        play(&mut app, "z");
        assert!(app.shown().len() == 5 && app.shown().iter().all(|&p| app.awake(p)) && app.wins() == wins);
        play(&mut app, "z");
        assert!(app.shown().len() == 3 && !app.shown().iter().any(|&p| app.awake(p)) && app.wins() == wins);
        assert!(top(&mut app).contains("Three things are napping. No rush."));
        // A type that only naps goes along to everything, but not to the awake side.
        let learning = app.types().iter().position(|t| t == "learning").unwrap() + 1;
        play(&mut app, &format!("{learning}z"));
        assert!(app.side.is_none() && app.only.is_some() && app.shown().len() == 1);
        play(&mut app, "z");
        assert!(app.only.is_none() && app.shown().len() == 5);
        // A mission you put to sleep stays until you put it down.
        let p = app.shown()[0];
        play(&mut app, "\ns");
        assert!(app.open && app.shown()[app.at] == p && !app.awake(p));
        play(&mut app, "\x1b");
        assert!(!app.shown().contains(&p) && app.shown().len() == 4 && app.said.as_ref().unwrap().0.contains("napping now"));
        // With everything napping, there are no sides to pick.
        for q in &mut app.missions { q.status = 2 }
        play(&mut app, "z");
        assert!(app.side.is_none() && !top(&mut app).contains("awake  napping"));
    }

    #[test]
    fn the_focus_row_folds() {
        let mut app = app("demo");
        let row = |app: &mut App, w: i32| {
            let cv = app.draw(w, 42);
            assert!(app.types().len() == 5 || app.side.is_some());
            (0..w).map(|x| cv.px[(6 * cv.w + x) as usize].ch).collect::<String>().split("little").next().unwrap().trim().to_string()
        };
        let wait = |app: &mut App, s: f32| for _ in 0..(s / 0.025) as i32 { app.tick(0.025) };
        wait(&mut app, 1.0);
        let few = row(&mut app, 140);
        assert!(few.starts_with("all   dev   hardware   music   machine learning   +1") && few.ends_with("+1"), "{few}");
        // The last one shows while you're choosing, and also once it's picked.
        play(&mut app, "F");
        wait(&mut app, 1.0);
        assert!(row(&mut app, 140).contains("machine learning   learning") && !row(&mut app, 140).contains('+') && app.moving());
        wait(&mut app, 3.0);
        assert!(app.row == 0.0 && row(&mut app, 140).contains("   learning"));
        // In little room the picked one stays and the rest is counted.
        app.side = Some(Side::Napping);
        let cv = app.draw(46, 42);
        let narrow = (0..46).map(|x| cv.px[(6 * cv.w + x) as usize].ch).collect::<String>();
        assert!(narrow.contains("learning") && narrow.contains('+') && narrow.contains(SHUT) && !narrow.contains(EYE), "{narrow}");
    }

    #[test]
    fn napping_glories_take_turns_and_bring_their_mission() {
        let mut app = app("demo");
        let wins = app.open_wins();
        let naps: Vec<bool> = wins.iter().map(|&i| !app.awake(app.glories[i].mission)).collect();
        assert_eq!(naps[..4], [false, true, false, true]);
        play(&mut app, "z");
        for _ in 0..wins.len() {
            play(&mut app, "↓");
            let p = app.glories[app.picked_win().unwrap()].mission;
            assert_eq!(app.shown()[app.at], p);
            assert_eq!(app.shown().len(), if app.awake(p) { 5 } else { 6 });
        }
        // Moving on sends the visitor home, and the side stays picked.
        while app.guest.is_none() { play(&mut app, "↓") }
        app.key(KeyCode::Right, false);
        assert!(app.guest.is_none() && app.shown().len() == 5 && app.side == Some(Side::Awake) && app.awake(app.shown()[app.at]));
    }

    #[test]
    fn changes_reach_the_source() {
        use std::{cell::RefCell, rc::Rc};
        struct Heard(Rc<RefCell<Vec<Change>>>);
        impl source::Source for Heard {
            fn load(&self) -> data::Day { data::work() }
            fn send(&self, c: &Change) -> Result<Option<u32>, String> { self.0.borrow_mut().push(c.clone()); Ok(None) }
        }
        let heard = Rc::new(RefCell::new(vec![]));
        let mut app = App::new(Profile { source: Box::new(Heard(heard.clone())), ..profile("work").unwrap() });
        let i = app.picked_win().unwrap();
        let steps: Vec<String> = app.glories[i].steps.iter().map(|s| s.text.clone()).collect();
        play(&mut app, " u\ns");
        assert_eq!(*heard.borrow(), [
            Change::Closed("gateway-2".into(), Some(steps.clone())), Change::Reopened("gateway-2".into(), steps), Change::Status("gateway".into(), "waiting".into()),
        ]);
    }

    #[test]
    fn quick_wins_go_round_both_ways() {
        let mut app = app("demo");
        let first = app.picked_win();
        play(&mut app, "↑");
        assert_eq!(app.picked_win(), app.open_wins().last().copied());
        play(&mut app, "↓");
        assert_eq!(app.picked_win(), first);
        play(&mut app, "g");
        let offered = app.offer.as_ref().unwrap().glory;
        play(&mut app, "lh");
        assert_eq!(app.offer.as_ref().unwrap().glory, offered);
    }

    #[test]
    fn a_gimme_passed_over_is_not_offered_first_again() {
        let mut app = app("demo");
        let first = app.next_offer(None, false).unwrap();
        app.press(KeyCode::Char('g'), KeyModifiers::NONE);
        app.press(KeyCode::Right, KeyModifiers::NONE);
        let second = app.offer.as_ref().unwrap().glory;
        assert_ne!(second, first);
        app.press(KeyCode::Esc, KeyModifiers::NONE);
        app.press(KeyCode::Char('g'), KeyModifiers::NONE);
        let third = app.offer.as_ref().map(|o| o.glory).unwrap();
        assert!(third != first && third != second);
    }

    #[test]
    fn enter_or_a_tap_opens_the_gimmes_mission() {
        use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind as MK};
        for tap in [false, true] {
            let mut app = app("demo");
            for _ in 0..200 { app.tick(0.05) }
            app.press(KeyCode::Char('g'), KeyModifiers::NONE);
            let i = app.offer.as_ref().unwrap().glory;
            app.draw(120, 40);
            if tap {
                let c = *app.cards.last().unwrap();
                app.mouse(MouseEvent { kind: MK::Down(MouseButton::Left), column: (c.1 + c.3 / 2) as u16, row: (c.2 + c.4 / 2) as u16, modifiers: KeyModifiers::NONE });
            } else {
                app.press(KeyCode::Enter, KeyModifiers::NONE);
            }
            assert!(app.offer.is_none() && app.open && app.cursor == Glory(i));
            assert!(app.glories[i].done.is_none(), "opening doesn't finish it");
        }
    }

    #[test]
    fn a_folded_note_takes_no_room_on_an_open_card() {
        let mut app = app("demo");
        for _ in 0..200 { app.tick(0.05) }
        app.press(KeyCode::Enter, KeyModifiers::NONE);
        let p = app.shown()[app.at];
        let ids = app.mission_glories(p);
        assert!(ids.len() > 1);
        app.cursor = Glory(ids[0]);
        app.glories[ids[1]].detail = vec!["a long note ".repeat(200)];
        let spots = app.face(p, 100, 40, true).1.spots;
        assert!(spots.iter().any(|s| s.0 == Glory(ids[1])));
    }

    #[test]
    fn what_runs_out_soon_comes_first() {
        let mut app = app("demo");
        let i = (0..app.glories.len()).find(|&i| !app.glories[i].quick && app.glories[i].done.is_none() && app.missions[app.glories[i].mission].status != DONE).unwrap();
        assert!(!app.small().contains(&i));
        app.glories[i].left = Some(SOON + 1);
        assert!(!app.small().contains(&i));
        app.glories[i].left = Some(3);
        assert_eq!(app.small()[0], i);
        // With more of them on one mission, only one goes first; bigger ones stay out of the list.
        let p = app.glories[i].mission;
        for k in 0..app.glories.len() { if app.glories[k].mission == p { app.glories[k].left = Some(3) } }
        let small = app.small();
        assert!(app.glories[small[0]].mission == p && app.glories[small[1]].mission != p);
        assert!(small.iter().filter(|&&k| !app.glories[k].quick).count() <= 1);
        let cv = app.draw(140, 42);
        assert!((0..cv.h).any(|y| (0..cv.w).map(|x| cv.px[(y * cv.w + x) as usize].ch).collect::<String>().contains("3 days left")));
        assert_ne!(app.next_offer(None, false), Some(i), "a gimme is still small");
    }

    #[test]
    fn gimme_leaves_agent_work_to_agents() {
        let mut app = app("demo");
        assert!(app.next_offer(None, false).is_some());
        for it in &mut app.glories { it.yours = false; it.quick = true; it.mins = 5 }
        assert_eq!(app.next_offer(None, false), None);
    }

    #[test]
    fn work_never_says_you_are_done_while_things_are_open() {
        for (name, relaxed) in [("demo", true), ("work", false)] {
            let mut app = app(name);
            for _ in 0..app.open_wins().len() { play(&mut app, " ") }
            assert_eq!(app.said.as_ref().unwrap().0.contains("music"), relaxed);
        }
    }

    #[test]
    fn exaltations_line_under_greeting() {
        let row = |cv: &Canvas, s: &str| (0..cv.h).find(|&y| (0..cv.w).map(|x| cv.px[(y * cv.w + x) as usize].ch).collect::<String>().contains(s));
        let mut a = app("demo");
        assert!(row(&a.draw(140, 40), "today:").is_none());
        for i in 0..a.glories.len().min(3) { a.glories[i].done = Some(-2.0); }
        let cv = a.draw(140, 40);
        let y = row(&cv, "today:").unwrap();
        assert_eq!(y, 3);
        assert!(row(&cv, "✦ 3 today:").is_some());
        // A long note does not push the line away.
        a.notes.push(Line { text: "a very long note that wraps over several lines and keeps going and going and going".into(), depth: 0, hue: 1, done: false });
        let cv = a.draw(140, 40);
        assert!(row(&cv, "today:").is_some());
        // Small and narrow windows still show it.
        let cv = a.draw(120, 24);
        assert!(row(&cv, "today:").is_some());
        let cv = a.draw(60, 24);
        assert!(row(&cv, "today:").is_some());
        // Nothing done today: no line.
        let mut a2 = app("demo");
        assert!(row(&a2.draw(140, 40), "today:").is_none());
    }

    #[test]
    fn finished_things_never_move_the_notes() {
        let row = |cv: &Canvas, s: &str| (0..cv.h).find(|&y| (0..cv.w).map(|x| cv.px[(y * cv.w + x) as usize].ch).collect::<String>().contains(s));
        for h in [24, 32, 42] {
            let mut app = app("demo");
            app.hi = false;
            let before = row(&app.draw(140, h), "notes");
            assert!(before.is_some());
            for i in 0..app.glories.len() { app.glories[i].done = Some(-100.0) }
            let after = row(&app.draw(140, h), "notes");
            assert!(after.is_some() && after <= before);
            if h == 42 { assert!(row(&app.draw(140, h), "today:").is_some()) }
        }
    }

    /// An app on real files, and a second way in, as an agent would have.
    fn shared(name: &str) -> (App, store::Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("glories-app-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("missions")).unwrap();
        for (key, work) in [("one", "- [ ] #one-1 First (10m)\n- [ ] #one-2 Second\n  - [ ] a step\n"), ("two", "- [ ] #two-1 Other (5m)\n")] {
            let f = dir.join(format!("missions/{key}.md"));
            std::fs::write(&f, format!("---\nslug: {key}\nstatus: active\ntypes: [dev]\nnow: Fine.\n---\n## Work\n{work}")).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(2)).unwrap();
        }
        let open = |who| store::Store::open(&dir, &dir.join("missions"), who).unwrap();
        let app = App::new(Profile { source: Box::new(open("you")), enough: true, hellos: data::HOME_HELLOS });
        (app, open("agent"), dir)
    }
    fn added(mission: &str, text: &str) -> Change { Change::Added { mission: mission.into(), text: text.into(), mins: None, agent: false } }

    fn type_text(app: &mut App, s: &str) { for c in s.chars() { app.press(KeyCode::Char(c), KeyModifiers::NONE) } }

    #[test]
    fn new_mission_name_is_required() {
        let mut app = app("demo");
        app.open_new_mission();
        // Reach the last field without typing a name, and try to create anyway.
        for _ in 0..6 { app.press(KeyCode::Enter, KeyModifiers::NONE) }
        assert!(app.new.is_some(), "the form stays up");
        assert_eq!(app.said.as_ref().unwrap().0, "a mission needs a name");
    }

    #[test]
    fn new_mission_key_is_derived_from_name() {
        let mut app = app("demo");
        app.open_new_mission();
        type_text(&mut app, "Radio Repairs");
        app.press(KeyCode::Tab, KeyModifiers::NONE);
        assert_eq!(app.new.as_ref().unwrap().field, NF_KEY);
        // Left empty, the key field hints the same key `store::new_mission` would derive.
        assert_eq!(app.new_hints(), vec!["radio-repairs".to_string()]);
    }

    #[test]
    fn new_mission_status_defaults_to_idea_and_rejects_unknown_words() {
        let (mut app, _agent, _dir) = shared("status-idea");
        app.open_new_mission();
        type_text(&mut app, "Radio");
        for _ in 0..6 { app.press(KeyCode::Enter, KeyModifiers::NONE) } // key, types, status, repo, about left empty, then create
        assert!(app.new.is_none());
        let p = app.missions.iter().position(|m| m.key == "radio").expect("the mission was made");
        assert_eq!(app.missions[p].status, 3, "someday/idea by default");

        // A status that isn't one of the five is refused, with the store's own words, and the form stays up.
        app.open_new_mission();
        type_text(&mut app, "Second");
        app.press(KeyCode::Tab, KeyModifiers::NONE); // key
        app.press(KeyCode::Tab, KeyModifiers::NONE); // types
        app.press(KeyCode::Tab, KeyModifiers::NONE); // status
        type_text(&mut app, "nonsense");
        for _ in 0..3 { app.press(KeyCode::Enter, KeyModifiers::NONE) } // repo, about, create
        assert!(app.new.is_some());
        assert!(app.said.as_ref().unwrap().0.contains("nonsense"), "{:?}", app.said);
        assert!(!app.missions.iter().any(|m| m.key == "second"));
    }

    #[test]
    fn new_mission_types_split_on_space_and_comma() {
        let (mut app, _agent, _dir) = shared("types-split");
        app.open_new_mission();
        type_text(&mut app, "Radio");
        app.press(KeyCode::Tab, KeyModifiers::NONE); // key
        app.press(KeyCode::Tab, KeyModifiers::NONE); // types
        type_text(&mut app, "dev, music kitchen");
        for _ in 0..4 { app.press(KeyCode::Enter, KeyModifiers::NONE) } // status, repo, about, create
        assert!(app.new.is_none());
        let p = app.missions.iter().position(|m| m.key == "radio").expect("the mission was made");
        assert_eq!(app.missions[p].types, vec!["dev".to_string(), "music".into(), "kitchen".into()]);
    }

    #[test]
    fn new_mission_type_suggestions_filter_by_what_is_typed() {
        let (mut app, _agent, _dir) = shared("suggest-filter");
        app.open_new_mission();
        app.press(KeyCode::Tab, KeyModifiers::NONE); // name -> key
        app.press(KeyCode::Tab, KeyModifiers::NONE); // key -> types
        type_text(&mut app, "de");
        assert_eq!(app.new_hints(), vec!["dev".to_string()]);
        // A full match offers nothing left to complete.
        app.press(KeyCode::Char('v'), KeyModifiers::NONE);
        assert!(app.new_hints().is_empty());
    }

    #[test]
    fn new_mission_repo_suggestions_filter_by_what_is_typed() {
        let dir = std::env::temp_dir().join(format!("glories-app-{}-repo-suggest", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("missions")).unwrap();
        for (key, repo) in [("one", "~/code/radio"), ("two", "~/code/other")] {
            let f = dir.join(format!("missions/{key}.md"));
            std::fs::write(&f, format!("---\nslug: {key}\nstatus: active\ntypes: [dev]\nnow: Fine.\nrepo: {repo}\n---\n## Work\n")).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(2)).unwrap();
        }
        let store = store::Store::open(&dir, &dir.join("missions"), "you").unwrap();
        let mut app = App::new(Profile { source: Box::new(store), enough: true, hellos: data::HOME_HELLOS });
        app.open_new_mission();
        for _ in 0..4 { app.press(KeyCode::Tab, KeyModifiers::NONE) } // name -> key -> types -> status -> repo
        type_text(&mut app, "~/code/ra");
        assert_eq!(app.new_hints(), vec!["~/code/radio".to_string()]);
        // A full match offers nothing left to complete.
        type_text(&mut app, "dio");
        assert!(app.new_hints().is_empty());
    }

    #[test]
    fn new_mission_esc_changes_nothing() {
        let (mut app, _agent, dir) = shared("esc-no-op");
        let before = app.missions.len();
        app.open_new_mission();
        type_text(&mut app, "Radio");
        app.press(KeyCode::Tab, KeyModifiers::NONE);
        type_text(&mut app, "ignored key");
        app.press(KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.new.is_none());
        assert_eq!(app.missions.len(), before);
        assert!(!dir.join("missions/radio.md").exists());
    }

    #[test]
    fn new_mission_creation_is_read_back_by_the_store() {
        let (mut app, agent, _dir) = shared("creation-read-back");
        app.open_new_mission();
        type_text(&mut app, "Kitchen Radio");
        for _ in 0..6 { app.press(KeyCode::Enter, KeyModifiers::NONE) } // key, types, status, repo, about left empty, then create
        assert!(app.new.is_none());
        let p = app.missions.iter().position(|m| m.key == "kitchen-radio").expect("the new mission is on screen");
        assert_eq!(app.shown()[app.at], p, "it's the front card");
        assert_eq!(app.said.as_ref().unwrap().0, "Kitchen Radio is on the deck.");
        // A second way in, as an agent would have, reads the very same mission back.
        assert_eq!(agent.show("kitchen-radio").unwrap().lines().next().unwrap(), "Kitchen Radio (idea)");
    }

    #[test]
    fn new_mission_duplicate_key_fails_with_the_stores_own_words() {
        let (mut app, _agent, _dir) = shared("duplicate-key");
        app.open_new_mission();
        type_text(&mut app, "Second One");
        app.press(KeyCode::Enter, KeyModifiers::NONE); // move past name without taking its key hint
        type_text(&mut app, "one"); // already a mission from `shared`
        for _ in 0..5 { app.press(KeyCode::Enter, KeyModifiers::NONE) } // types, status, repo, about, create
        assert!(app.new.is_some(), "the form stays up to fix it");
        assert!(app.said.as_ref().unwrap().0.contains("already a mission called one"), "{:?}", app.said);
    }

    #[test]
    fn changes_from_elsewhere_arrive_without_moving_the_screen() {
        let (mut app, agent, dir) = shared("arrive");
        app.draw(120, 40);
        play(&mut app, "l\n");
        assert_eq!((app.missions[app.shown()[app.at]].key.as_str(), app.open), ("two", true));
        assert!(!app.look(), "nothing new");
        agent.change(&added("two", "Fresh")).unwrap();
        agent.change(&Change::Closed("one-1".into(), None)).unwrap();
        assert!(app.look());
        app.draw(120, 40);
        assert_eq!((app.missions[app.shown()[app.at]].key.as_str(), app.open), ("two", true));
        assert!(app.glories.iter().any(|i| i.text == "Fresh") && app.glories.iter().filter(|i| i.done.is_some()).count() == 1);
        // Typing is never interrupted; the news waits for the end of it.
        play(&mut app, "AMine");
        agent.change(&added("two", "Meanwhile")).unwrap();
        assert!(!app.look() && app.edit.is_some());
        play(&mut app, "\n");
        assert!(app.look());
        let mut two: Vec<(u32, &str)> = app.glories.iter().filter(|i| app.missions[i.mission].key == "two").map(|i| (i.n, i.text.as_str())).collect();
        two.sort();
        assert_eq!(two, [(1, "Other"), (2, "Fresh"), (3, "Meanwhile"), (4, "Mine")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_mission_does_not_close_over_glories_you_have_not_seen() {
        let (mut app, agent, dir) = shared("close");
        app.draw(120, 40);
        let two = app.missions.iter().position(|p| p.key == "two").unwrap();
        let i = app.glories.iter().position(|i| i.mission == two).unwrap();
        app.close(Glory(i));
        agent.change(&added("two", "Fresh")).unwrap();
        app.finish(two);
        assert!(app.deck.contains(&two) && app.said.as_ref().unwrap().0.contains("Fresh"));
        app.look();
        assert!(app.glories.iter().any(|i| i.text == "Fresh"));
        // A step that just arrived stops the glory it's on, and shows up.
        agent.change(&Change::StepAdded("one-2".into(), "another".into())).unwrap();
        let i = app.glories.iter().position(|i| i.text == "Second").unwrap();
        app.close(Glory(i));
        assert!(app.glories[i].done.is_none() && app.said.as_ref().unwrap().0.contains("another"));
        app.look();
        let i = app.glories.iter().position(|i| i.text == "Second").unwrap();
        assert_eq!(app.glories[i].steps.len(), 2);
        // A glory taken away meanwhile comes back finished.
        let gone = app.glories.iter().position(|i| i.text == "First").unwrap();
        agent.change(&Change::Removed("one-1".into())).unwrap();
        app.close(Glory(gone));
        app.look();
        assert!(app.glories.iter().any(|i| i.text == "First" && i.done.is_some()));
        // Undo still finds it after all that.
        play(&mut app, "u");
        assert!(app.glories.iter().any(|i| i.text == "First" && i.done.is_none()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_mission_says_when_there_is_more() {
        let mut app = app("demo");
        app.hi = false;
        let text = |f: &Face| {
            let mut rows = vec![vec![' '; f.w as usize]; f.h as usize];
            for l in &f.letters { rows[l.1 as usize][l.0 as usize] = l.2 }
            rows.into_iter().map(|r| r.into_iter().collect::<String>()).collect::<Vec<_>>().join("\n")
        };
        assert!(!text(&app.face(0, 50, 12, false).0).contains("more"));
        for n in 10..22 {
            app.glories.push(data::Glory { mission: 0, n, text: format!("Extra {n}"), detail: vec![], done_name: None, mins: 5, yours: true, quick: true, done: None, declined: false, steps: vec![], left: None });
        }
        let all = app.mission_glories(0);
        // The picked glory is on the mission wherever it is in the list, and what's shown plus what's counted is everything.
        for i in app.open_wins().into_iter().filter(|&i| app.glories[i].mission == 0).collect::<Vec<_>>() {
            app.win = Some(i);
            let (f, m) = app.face(0, 50, 12, false);
            assert!(m.spots.iter().any(|s| s.0 == Glory(i)));
            assert!(text(&f).contains(&format!("and {} more", all.len() - m.spots.len())), "{}", text(&f));
        }
        app.open = true;
        for h in [14, 20, 30] {
            for &i in &all {
                app.cursor = Glory(i);
                let (f, m) = app.face(0, 80, h, true);
                assert!(m.spots.iter().any(|s| s.0 == Glory(i)), "{i} at {h}");
                let shown = m.spots.iter().filter(|s| matches!(s.0, Glory(_))).count();
                assert_eq!(shown < all.len(), text(&f).contains(&format!("and {} more", all.len() - shown)));
            }
        }
    }

    #[test]
    fn many_little_glories_leave_room_for_notes() {
        let mut app = app("demo");
        app.hi = false;
        for n in 10..50 {
            app.glories.push(data::Glory { mission: 1, n, text: format!("Extra {n}"), detail: vec![], done_name: None, mins: 5, yours: true, quick: true, done: None, declined: false, steps: vec![], left: None });
        }
        for h in [24, 30, 42, 60] {
            for _ in 0..50 {
                play(&mut app, "↓");
                let cv = app.draw(140, h);
                let rows: Vec<String> = (0..h).map(|y| (0..140).map(|x| cv.px[(y * 140 + x) as usize].ch).collect()).collect();
                assert!(rows.iter().any(|r| r.contains("notes")) && rows.iter().any(|r| r.contains(" more")));
                let picked = Glory(app.picked_win().unwrap());
                assert!(app.spots.iter().any(|s| s.0 == picked && s.1 > 90.0), "the picked one is in the list");
            }
        }
    }

    #[test]
    fn the_deck_goes_round() {
        let mut app = app("demo");
        let n = app.shown().len();
        app.draw(120, 40);
        let settle = |app: &mut App| for _ in 0..80 { app.tick(0.03); app.draw(120, 40); };
        settle(&mut app);
        play(&mut app, "h");
        assert_eq!(app.at, n - 1);
        assert!((app.pos - n as f32).abs() < 0.01, "one mission back, not all the way across");
        settle(&mut app);
        assert_eq!((app.pos, app.away(0, n), app.away(n - 2, n)), ((n - 1) as f32, 1.0, -1.0));
        play(&mut app, "l");
        assert_eq!((app.at, app.pos), (0, -1.0));
        for _ in 0..n { play(&mut app, "l"); settle(&mut app) }
        assert_eq!((app.at, app.pos), (0, 0.0));
        // Down to two missions, one, and none.
        for left in (0..n).rev() {
            play(&mut app, "xllhl");
            settle(&mut app);
            assert_eq!(app.shown().len(), left);
            assert!(left == 0 || app.away(app.at, left) == 0.0);
        }
    }

    #[test]
    fn a_full_day_keeps_its_times() {
        let mut app = app("demo");
        app.hi = false;
        app.week = vec![((0..9).map(|n| ("A very long title for a meeting".to_string(), format!("1{n}:00"))).collect(), String::new()); 7];
        let cv = app.draw(140, 42);
        let rows: Vec<String> = (0..42).map(|y| (0..140).map(|x| cv.px[(y * 140 + x) as usize].ch).collect()).collect();
        assert!(rows.iter().any(|r| r.matches("14:00").count() == 7) && rows.iter().any(|r| r.contains("and 4 more")));
        assert!(rows.last().unwrap().contains("missions"));
    }

    #[test]
    fn links_keep_their_width_and_colour() {
        let app = app("demo");
        let ink = app.rich("see [docs](https://example.com/x) now", hex(TEXT));
        assert_eq!(ink.iter().map(|l| l.0).collect::<String>(), "see docs now");
        let d = ink[ink.iter().position(|l| l.0 == 'd').unwrap()];
        assert!(link_id(d.2) != 0 && d.1 == hex(LINK_COLOR));
        let bare = app.rich("call me at a party, not http://x.test/y!", hex(TEXT));
        assert_eq!(bare.iter().map(|l| l.0).collect::<String>(), "call me at a party, not http://x.test/y!");
        assert!(link_id(bare[bare.iter().position(|l| l.0 == 'h').unwrap()].2) != 0, "a bare link is tagged too");
        // Trailing punctuation and a closing bracket stay outside it.
        let dot = app.rich("(see http://x.test/y.)", hex(TEXT));
        let last_h = dot.iter().rposition(|l| link_id(l.2) != 0).unwrap();
        assert_eq!(dot[last_h].0, 'y');
        // javascript: and other unsafe schemes are left as plain text, not opened.
        let unsafe_ = app.rich("javascript:alert(1)", hex(TEXT));
        assert!(unsafe_.iter().all(|l| link_id(l.2) == 0));
        // A link long enough to wrap keeps one id across the rows it lands on.
        let long = format!("look at http://example.test/{}", "a".repeat(80));
        let wrapped = flow(&app.rich(&long, hex(TEXT)), 20);
        let ids: Vec<u8> = wrapped.iter().flatten().map(|l| link_id(l.2)).filter(|&id| id != 0).collect();
        assert!(!ids.is_empty() && ids.iter().all(|&id| id == ids[0]), "the same link keeps one id across wrapped rows");
    }

    #[test]
    fn links_keep_their_place_and_style_on_a_full_card() {
        let mut app = app("demo");
        app.glories[0].text = "~~old~~ **[日本](https://example.com/a)** #x".into();
        app.glories[0].detail = vec!["more at https://example.com/b".into()];
        // Laying the text out again and again takes no more ids.
        for _ in 0..100 { app.rich(&app.glories[0].text, hex(TEXT)); app.rich(&app.glories[0].detail[0], hex(TEXT)); }
        assert_eq!(app.link_hrefs.borrow().len(), 2);
        let text = app.target_text(Glory(0)).unwrap();
        assert_eq!(app.first_link(&text).as_deref(), Some("https://example.com/a"));
        app.glories[0].text = "plain".into();
        assert_eq!(app.first_link(&app.target_text(Glory(0)).unwrap()).as_deref(), Some("https://example.com/b"));

        let mut f = Canvas::new(12, 1);
        f.hrefs = vec!["https://example.com/a".into()];
        for (x, ch) in [(2, '日'), (3, canvas::REST), (4, 'b')] { f.px[x].ch = ch; f.px[x].style = with_link(BOLD | STRIKE, 1) }
        let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 12, 1));
        f.write(&mut buf);
        let mut out = vec![];
        emit_links(&f, &buf, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.starts_with("\x1b[1;3H\x1b]8;id=1;https://example.com/a\x1b\\") && out.ends_with("\x1b]8;;\x1b\\"), "{out:?}");
        // One real space ends the address; the rest stays half blocks.
        assert_eq!((buf[(5, 0)].symbol(), buf[(6, 0)].symbol(), buf[(1, 0)].symbol()), (" ", "▀", "▀"));
        assert!(!out.contains('\0') && out.contains('日') && out.matches("\x1b[1m").count() == 2 && out.matches("\x1b[9m").count() == 2, "{out:?}");
    }

    #[test]
    fn a_mention_is_the_whole_reference() {
        let mut app = app("demo");
        let id = app.id(1);
        app.notes.clear();
        app.glories[0].text = format!("after #{id}0 and #{id}-b");
        assert!(app.mentioned(&id, 1).is_empty());
        app.glories[0].text = format!("after #{id}, then rest");
        assert_eq!(app.mentioned(&id, 1), [format!("#{}", app.id(0))]);
    }

    #[test]
    fn references_can_be_followed_and_leave_a_trace() {
        let mut app = app("demo");
        let id1 = app.id(1);
        // `e` used to fall out of typing "mentions" by chance; `m` now opens the row's menu first, so edit it on purpose.
        play(&mut app, "\n\n");
        app.press(KeyCode::Char('e'), KeyModifiers::NONE);
        play(&mut app, " mentions #");
        play(&mut app, &format!("{id1}\n"));
        assert!(app.glories[0].text.contains(&format!("#{id1}")));
        // A live reference follows, and the mentioned glory shows where else it's named.
        assert!(app.cursor == Glory(0));
        play(&mut app, "t");
        assert!(app.cursor == Glory(1));
        for _ in 0..80 { app.tick(0.03); app.draw(120, 40); }
        let cv = app.draw(120, 40);
        let rows: Vec<String> = (0..40).map(|y| (0..120).map(|x| cv.px[(y * 120 + x) as usize].ch).collect::<String>()).collect();
        assert!(rows.iter().any(|r| r.contains("also in")), "the referenced glory shows a back-mention");
        // A dead reference just sits there and does nothing.
        play(&mut app, "\n also #not-a-real-one\n");
        let (before_cursor, before_open) = (app.cursor, app.open);
        play(&mut app, "t");
        assert!(app.cursor == before_cursor && app.open == before_open, "a reference to nothing does not move the cursor");
    }

    #[test]
    fn draws_at_any_size() {
        for (w, h) in [(20, 8), (60, 16), (80, 24), (99, 30), (100, 30), (240, 70)] {
            let mut app = app("demo");
            app.draw(w, h);
            for k in "\n\t#c\x1b\x1bgq".chars() { play(&mut app, &k.to_string()); app.tick(0.1); app.draw(w, h); }
        }
    }

    #[test]
    fn m_opens_a_menu_gated_to_what_the_row_can_do_now() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let i = app.glories.iter().position(|g| g.done.is_none() && !g.declined && g.steps.is_empty()).unwrap();
        app.cursor = Glory(i);
        app.press(KeyCode::Char('m'), KeyModifiers::NONE);
        let items = app.menu.as_ref().unwrap().items.clone();
        // No steps yet: no "tab" row, but "space" and "d" (it isn't done or declined) are there.
        assert!(!items.iter().any(|it| it.key == "tab"));
        assert!(items.iter().any(|it| it.key == "space"));
        assert!(items.iter().any(|it| it.key == "d"));
        // Pressing the row's own key, through the menu, does what that key does.
        let pick = items.iter().position(|it| it.key == "space").unwrap();
        app.menu.as_mut().unwrap().pick = pick;
        app.press(KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.menu.is_none());
        assert!(app.glories[i].done.is_some());
    }

    #[test]
    fn esc_or_a_click_outside_closes_the_menu_like_it_was_never_opened() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let i = app.glories.iter().position(|g| g.done.is_none() && !g.declined).unwrap();
        app.cursor = Glory(i);
        app.press(KeyCode::Char('m'), KeyModifiers::NONE);
        assert!(app.menu.is_some());
        app.press(KeyCode::Esc, KeyModifiers::NONE);
        assert!(app.menu.is_none() && app.glories[i].done.is_none());
    }

    #[test]
    fn up_and_down_wrap_around_the_menus_rows() {
        let mut app = app("demo");
        play(&mut app, "\n");
        let i = app.glories.iter().position(|g| g.done.is_none() && !g.declined).unwrap();
        app.cursor = Glory(i);
        app.press(KeyCode::Char('m'), KeyModifiers::NONE);
        let n = app.menu.as_ref().unwrap().items.len();
        app.press(KeyCode::Up, KeyModifiers::NONE);
        assert_eq!(app.menu.as_ref().unwrap().pick, n - 1);
        for _ in 0..n { app.press(KeyCode::Down, KeyModifiers::NONE); }
        assert_eq!(app.menu.as_ref().unwrap().pick, n - 1);
    }

    #[test]
    fn a_note_offers_copy_tick_and_delete_only_from_its_own_menu() {
        let mut app = app("demo");
        app.open_menu(Note(0), 0, 0);
        let items = app.menu.take().unwrap().items;
        assert_eq!(items.iter().map(|it| it.key).collect::<Vec<_>>(), ["ctrl c", "ctrl d", "ctrl ⌫"]);
        assert_eq!(items[1].label, "tick it off");
        app.toggle_note(0);
        app.open_menu(Note(0), 0, 0);
        assert_eq!(app.menu.unwrap().items[1].label, "take it back");
    }

    #[test]
    fn m_keeps_typing_in_a_note_and_only_a_right_click_or_long_press_opens_its_menu() {
        let mut app = app("demo");
        app.start(Note(0));
        play(&mut app, "m");
        assert!(app.menu.is_none());
        assert!(app.edit.as_ref().unwrap().text.iter().collect::<String>().ends_with('m'));
    }

    #[test]
    fn notes_face_reports_a_spot_for_every_note_row() {
        let app = app("demo");
        let (_, _, spots) = app.notes_face(60, 20);
        assert!(spots.iter().any(|&(n, _, _)| n == 0));
        assert_eq!(spots.len(), app.notes.len());
    }

    #[test]
    fn long_press_opens_the_same_menu_a_right_click_does() {
        let mut app = app("demo");
        play(&mut app, "\n");
        app.size = (120, 40);
        app.draw(120, 40);
        let (t, x, y) = *app.spots.last().unwrap();
        let (col, row) = (x.round() as i32, ((y - 1.0) / 2.0).round() as i32);
        app.press = Some(Press { col, row, hit: Some((t, false)), moved: false, at: 0.0, long: false });
        app.now = LONG_PRESS + 0.1;
        app.tick(0.0);
        assert!(app.menu.is_some());
        assert!(app.menu.unwrap().target == t);
    }
}

#[cfg(test)]
mod wrap_tests {
    use super::*;
    fn app(name: &str) -> App { App::new(profile(name).unwrap()) }

    fn rows(f: &Face) -> Vec<String> {
        let mut out = vec![vec![' '; f.w as usize]; f.h as usize];
        for l in &f.letters { out[l.1 as usize][l.0 as usize] = l.2; }
        out.into_iter().map(|r| r.into_iter().collect::<String>()).collect()
    }

    fn face_rows(app: &App, p: usize, w: i32, h: i32) -> Vec<String> { rows(&app.face(p, w, h, true).0) }

    /// Every word that made it onto the rows, caret stripped, so a torn word shows up as a run that
    /// isn't in the original text.
    fn visible_words(rs: &[String]) -> std::collections::HashSet<String> {
        rs.iter().flat_map(|r| r.replace('▏', " ").split_whitespace().map(str::to_string).collect::<Vec<_>>()).collect()
    }

    #[test]
    fn a_adds_a_step_under_the_picked_glory_and_shift_a_a_glory() {
        let mut a = app("demo");
        a.press(KeyCode::Enter, KeyModifiers::NONE);
        let i = a.mission_glories(a.deck[a.at])[0];
        a.cursor = Glory(i);
        a.press(KeyCode::Char('a'), KeyModifiers::NONE);
        assert!(a.editing(NewStep(i)));
        a.press(KeyCode::Esc, KeyModifiers::NONE);
        a.press(KeyCode::Char('A'), KeyModifiers::SHIFT);
        assert!(a.edit.as_ref().is_some_and(|e| matches!(e.target, NewGlory(_))));
    }

    #[test]
    fn a_line_under_a_glory_is_edited_and_cleared() {
        let mut a = app("demo");
        a.press(KeyCode::Enter, KeyModifiers::NONE);
        let p = a.deck[a.at];
        let i = a.mission_glories(p)[0];
        a.glories[i].detail = vec!["why".into()];
        a.cursor = Glory(i);
        a.press(KeyCode::Down, KeyModifiers::NONE);
        assert!(a.cursor == Detail(i, 0) && a.rows(p).contains(&Detail(i, 0)));
        a.press(KeyCode::Enter, KeyModifiers::NONE);
        a.press(KeyCode::Char('!'), KeyModifiers::NONE);
        a.press(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(a.glories[i].detail, ["why!"]);
        a.draw(130, 36);
        a.press(KeyCode::Char('e'), KeyModifiers::NONE);
        for _ in 0..4 { a.press(KeyCode::Backspace, KeyModifiers::NONE) }
        a.press(KeyCode::Enter, KeyModifiers::NONE);
        assert!(a.glories[i].detail.is_empty() && a.cursor == Glory(i));
    }

    #[test]
    fn a_tagline_that_isnt_drawn_cannot_be_clicked() {
        let mut a = app("demo");
        a.press(KeyCode::Enter, KeyModifiers::NONE);
        for p in &mut a.missions { p.now.clear() }
        for _ in 0..80 { a.tick(0.05) }
        a.draw(130, 36);
        assert!(!a.spots.iter().any(|s| matches!(s.0, Now(_))));
    }

    #[test]
    fn a_click_stays_in_its_own_column() {
        let mut app = app("demo");
        app.spots = vec![(Note(0), 90.5, 21.0), (Glory(0), 6.5, 21.0), (Step(0, 0), 8.5, 23.0)];
        assert!(app.hit(12, 10).unwrap().0 == Glory(0));
        assert!(app.hit(12, 11).unwrap().0 == Step(0, 0));
        assert!(app.hit(95, 11).unwrap().0 == Note(0));
    }

    #[test]
    fn typing_never_splits_a_word_in_a_mission_glory_or_step() {
        let mut app = app("demo");
        let phrase = "alpha bravo charlielong delta echofoxtrot golf hotelindia";
        let words: Vec<&str> = phrase.split_whitespace().collect();
        let glory = app.glories.iter().position(|g| !g.steps.is_empty()).unwrap();
        for w in [12usize, 14, 20, 30] {
            for target in [Now(0), Glory(glory), Step(glory, 0)] {
                app.start(target);
                let e = app.edit.as_mut().unwrap();
                e.text = phrase.chars().collect();
                e.cur = e.text.len();
                let mut f = Face::new(60, 20);
                let mut m = Marks::default();
                app.typed_into(&mut f, &mut m, 3, 1, w);
                let rs = rows(&f);
                let seen = visible_words(&rs);
                for &word in &words {
                    assert!(seen.contains(word), "width {w}: {word} split across rows\n{rs:?}");
                }
            }
        }
    }

    #[test]
    fn typing_a_note_never_splits_a_word_either() {
        let mut app = app("demo");
        let phrase = "alpha bravo charlielong delta echofoxtrot golf hotelindia";
        let words: Vec<&str> = phrase.split_whitespace().collect();
        app.start(Note(0));
        let e = app.edit.as_mut().unwrap();
        e.text = phrase.chars().collect();
        e.cur = e.text.len();
        for w in [20, 28, 40] {
            let (f, _, _) = app.notes_face(w, 20);
            let rs = rows(&f);
            let seen = visible_words(&rs);
            for &word in &words {
                assert!(seen.contains(word), "note at width {w}: {word} split across rows\n{rs:?}");
            }
        }
    }

    #[test]
    fn text_at_rest_still_never_splits_a_word() {
        let mut app = app("demo");
        let phrase = "alpha bravo charlielong delta echofoxtrot golf hotelindia";
        app.missions[0].now = phrase.into();
        let rs = face_rows(&app, 0, 46, 20);
        let seen = visible_words(&rs);
        for word in phrase.split_whitespace() {
            assert!(seen.contains(word), "{word} split across rows at rest\n{rs:?}");
        }
    }

    #[test]
    fn up_and_down_keep_the_cursor_right_on_word_wrapped_lines() {
        let mut app = app("demo");
        app.start(Now(0));
        let e = app.edit.as_mut().unwrap();
        e.text = "radio reverb tape".chars().collect();
        e.cur = e.text.len();
        e.wrap.set(8);
        // At width 8 the rows are "radio ", "reverb " and "tape": column 4 (after the cursor at the
        // end of "tape") going up should land on column 4 of "reverb", then of "radio".
        assert!(input::vertical(&e.text.clone(), &mut e.cur, false, 8));
        assert_eq!(e.cur, 10, "column 4 of the row that holds reverb");
        assert!(input::vertical(&e.text.clone(), &mut e.cur, false, 8));
        assert_eq!(e.cur, 4, "column 4 of the row that holds radio");
    }

    #[test]
    fn a_long_step_shows_all_its_words_over_several_rows() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|it| {
            if it.done.is_some() || !it.steps.is_empty() { return false }
            let order = app.mission_glories(it.mission);
            let pos = order.iter().position(|&j| j == app.glories.iter().position(|x| std::ptr::eq(x, it)).unwrap()).unwrap();
            order[pos + 1..].iter().any(|&j| app.glories[j].done.is_none())
        }).unwrap();
        app.glories[i].steps.push(data::Step { text: "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima".into(), done: None });
        (app.cursor, app.expanded) = (Glory(i), Some(i));
        let rs = face_rows(&app, app.glories[i].mission, 70, 30);
        let text: String = rs.join("\n");
        for w in ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima"] {
            assert!(text.contains(w), "{w}");
        }
        let first = rs.iter().position(|r| r.contains("alpha")).unwrap();
        let last = rs.iter().position(|r| r.contains("lima")).unwrap();
        assert!(last > first, "one row: {rs:?}");
    }

    #[test]
    fn a_finished_long_step_is_struck_through_on_each_row() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|it| {
            if it.done.is_some() || !it.steps.is_empty() { return false }
            let order = app.mission_glories(it.mission);
            let pos = order.iter().position(|&j| j == app.glories.iter().position(|x| std::ptr::eq(x, it)).unwrap()).unwrap();
            order[pos + 1..].iter().any(|&j| app.glories[j].done.is_none())
        }).unwrap();
        app.glories[i].steps.push(data::Step { text: "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima".into(), done: Some(app.now - 2.0) });
        (app.cursor, app.expanded) = (Glory(i), Some(i));
        let (f, _) = app.face(app.glories[i].mission, 70, 30, true);
        // Only the rows that carry the step's words.
        let rs = rows(&f);
        let first = rs.iter().position(|r| r.contains("alpha")).unwrap();
        let last = rs.iter().rposition(|r| r.contains("lima")).unwrap();
        for y in first..=last {
            let struck = f.letters.iter().filter(|l| l.1 as usize == y && l.0 >= 7 && l.2 != ' ').all(|l| l.4 & STRIKE != 0);
            assert!(struck, "row {y}");
        }
    }

    #[test]
    fn a_short_step_takes_one_row() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|it| {
            if it.done.is_some() || !it.steps.is_empty() { return false }
            let order = app.mission_glories(it.mission);
            let pos = order.iter().position(|&j| j == app.glories.iter().position(|x| std::ptr::eq(x, it)).unwrap()).unwrap();
            order[pos + 1..].iter().any(|&j| app.glories[j].done.is_none())
        }).unwrap();
        app.glories[i].steps.push(data::Step { text: "short".into(), done: None });
        (app.cursor, app.expanded) = (Glory(i), Some(i));
        let rs = face_rows(&app, app.glories[i].mission, 70, 30);
        let first = rs.iter().position(|r| r.contains("short")).unwrap();
        assert!(!rs[first + 1].contains("short"));
    }

    #[test]
    fn a_long_step_does_not_overlap_following_glories() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|it| {
            if it.done.is_some() || !it.steps.is_empty() { return false }
            let order = app.mission_glories(it.mission);
            let pos = order.iter().position(|&j| j == app.glories.iter().position(|x| std::ptr::eq(x, it)).unwrap()).unwrap();
            order[pos + 1..].iter().any(|&j| app.glories[j].done.is_none())
        }).unwrap();
        let p = app.glories[i].mission;
        let order = app.mission_glories(p);
        let pos = order.iter().position(|&j| j == i).unwrap();
        let next = order[pos + 1..].iter().copied().find(|&j| app.glories[j].done.is_none()).unwrap();
        app.glories[i].steps.push(data::Step { text: "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima".into(), done: None });
        (app.cursor, app.expanded) = (Glory(i), Some(i));
        let rs = face_rows(&app, p, 70, 40);
        let step_last = rs.iter().rposition(|r| r.contains("lima")).unwrap();
        let next_row = rs.iter().position(|r| r.contains(app.glories[next].text.split_whitespace().next().unwrap())).unwrap();
        assert!(next_row > step_last, "step ends at {step_last}, next at {next_row}");
    }

    #[test]
    fn a_closed_card_shows_the_created_date_under_the_moved_date() {
        let mut app = app("demo");
        app.missions[0].created = Some("2026-01-15".into());
        let rs = rows(&app.face(0, 60, 12, false).0);
        let moved = rs.iter().position(|r| r.contains(app.missions[0].moved.as_str())).unwrap();
        let since = rs.iter().position(|r| r.contains("since 15 Jan")).unwrap();
        assert!(since > moved, "{rs:?}");
    }

    #[test]
    fn the_greeting_only_appears_with_no_focus_and_one_type_today() {
        let mut app = app("demo");
        let p = 0;
        let ids: Vec<usize> = app.glories.iter().enumerate().filter(|(_, g)| g.mission == p && g.done.is_none()).map(|(i, _)| i).collect();
        assert!(ids.len() >= 2);
        for &i in &ids[..2] { app.glories[i].done = Some(-2.0); }
        app.now = 0.0;
        let line = |app: &mut App| { let cv = app.draw(140, 42); (0..8 * cv.w).map(|i| cv.px[i as usize].ch).collect::<String>() };
        assert!(line(&mut app).contains("day."), "{:?}", line(&mut app));
        let t = app.missions[p].types[0].clone(); let tc = format!("{}{}", t[..1].to_uppercase(), &t[1..]);
        assert!(line(&mut app).contains(&format!("{} day.", tc)), "{:?}", line(&mut app));
        // With a focus chosen, no greeting.
        app.only = Some(t.clone());
        assert!(!line(&mut app).contains("day."));
        // With glories of two types done today, no greeting either.
        app.only = None;
        app.glories[ids[0]].mission = 1;
        if app.missions[1].types.iter().all(|t| !app.missions[p].types.contains(t)) {
            assert!(app.greeting_type().is_none());
        } else {
            app.glories[ids[0]].mission = 1;
            app.missions[1].types = vec!["zzz".into()];
            assert!(app.greeting_type().is_none());
        }
    }

    #[test]
    fn the_glory_under_the_cursor_wraps_its_whole_text() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|g| g.done.is_none() && !g.declined).unwrap();
        app.glories[i].text = "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima".into();
        app.cursor = Glory(i);
        let rs = face_rows(&app, app.glories[i].mission, 70, 30);
        let text: String = rs.join("\n");
        for w in ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima"] {
            assert!(text.contains(w), "{w}");
        }
    }

    #[test]
    fn steps_past_the_bottom_of_the_card_are_reachable() {
        let mut app = app("demo");
        let i = app.glories.iter().position(|g| g.done.is_none() && !g.declined && g.steps.is_empty()).unwrap();
        app.glories[i].steps = (0..8).map(|k| data::Step { text: format!("step number {k} alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima"), done: None }).collect();
        app.cursor = Step(i, 6);
        app.expanded = Some(i);
        let rs = face_rows(&app, app.glories[i].mission, 70, 12);
        let text: String = rs.join("\n");
        assert!(text.contains("step number 6"), "{text}");
        assert!(text.contains("lima"), "{text}");
    }

    #[test]
    fn the_picked_little_glory_wraps_on_the_main_screen() {
        let mut app = app("demo");
        let i = app.small().into_iter().next().unwrap();
        app.win = Some(i);
        app.glories[i].text = "alpha bravo charlie delta echo foxtrot golf hotel india".into();
        let cv = app.draw(120, 40);
        let rows: Vec<String> = (0..40).map(|y| (0..120).map(|x| cv.px[(y * 120 + x) as usize].ch).collect::<String>()).collect();
        let text = rows.join("\n");
        assert!(text.contains("alpha"), "{text}");
        assert!(text.contains("india"), "{text}");
    }

}
