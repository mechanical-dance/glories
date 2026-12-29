//! What the screen shows, and the samples. In the samples mission names are real; states, sizes, weather and
//! calendar events are made up.

pub struct Mission {
    /// Short name used in references: `@pedal`, `#pedal-1`.
    pub key: String,
    pub name: String,
    pub types: Vec<String>,
    pub status: usize,
    pub moved: String,
    pub now: String,
    pub about: String,
    /// Where its work lives, as the `repo:` line says it.
    pub repo: Option<String>,
    /// Put away for today; closed, and how long ago in negative seconds; how far its top line got today.
    pub hidden: bool,
    pub closed: Option<f32>,
    pub held: f32,
    /// YYYY-MM-DD; the day the mission was added, never changed.
    pub created: Option<String>,
}

/// Someone you can mention, as in `@noor`.
pub struct Person {
    pub key: String,
    pub name: String,
}

/// Per day: events with their times, and a suggestion.
pub type Week = Vec<(Vec<(String, String)>, String)>;

/// Everything the screen shows, whichever source it came from. Done times are in seconds, with now at 0.
#[derive(Default)]
pub struct Day {
    pub missions: Vec<Mission>,
    pub glories: Vec<Glory>,
    pub people: Vec<Person>,
    /// One line each; two leading spaces per level make a sub-point.
    pub notes: Vec<String>,
    /// Hellos for this day by part of the day, where there are any; the built-in ones do otherwise.
    pub hellos: [Option<String>; 4],
    /// The opening reminder, and the glory it's about.
    pub reminder: Option<(usize, String)>,
    pub weather: String,
    /// Per day from today: calendar events, then a suggestion.
    pub week: Week,
    /// Suggestions that go with a glory: days from today, the glory, the text.
    pub ideas: Vec<(usize, usize, String)>,
}

pub const STATUS: [&str; 5] = ["active", "waiting", "resting", "someday", "done"];
pub const DONE: usize = STATUS.len() - 1;

pub struct Step {
    pub text: String,
    pub done: Option<f32>,
}

pub struct Glory {
    pub mission: usize,
    /// Its number within the mission, as in `#pedal-1`.
    pub n: u32,
    pub text: String,
    pub detail: Vec<String>,
    /// How the glory is named in a sentence once it's done.
    pub done_name: Option<String>,
    /// 0 if nobody has judged it yet.
    pub mins: u32,
    pub yours: bool,
    pub quick: bool,
    pub done: Option<f32>,
    /// Decided against, without being finished.
    pub declined: bool,
    pub steps: Vec<Step>,
    /// Days left, if it has a date or its last agent session is going to be deleted.
    pub left: Option<i64>,
}

fn mission(key: &str, name: &str, types: &[&str], status: usize, now: &str, moved: &str, about: &str) -> Mission {
    Mission {
        key: key.into(), name: name.into(), types: types.iter().map(|t| t.to_string()).collect(), status,
        now: now.into(), about: about.into(), moved: moved.into(), hidden: false, closed: None, held: 0.0,
        created: Some("2026-09-14".into()), repo: None,
    }
}

/// Glories get their numbers from their order within a mission.
fn numbered(mut glories: Vec<Glory>) -> Vec<Glory> {
    for i in 0..glories.len() {
        let n = 1 + glories[..i].iter().filter(|o| o.mission == glories[i].mission).count();
        glories[i].n = n as u32;
    }
    glories
}

fn glory(mission: usize, text: &str, done_name: &str, mins: u32, yours: bool, quick: bool, steps: &[&str]) -> Glory {
    let steps = steps.iter().map(|s| Step { text: s.to_string(), done: None }).collect();
    Glory { mission, n: 0, text: text.into(), detail: vec![], done_name: Some(done_name.into()), mins, yours, quick, done: None, declined: false, steps, left: None }
}

fn people(names: &[(&str, &str)]) -> Vec<Person> {
    names.iter().map(|(key, name)| Person { key: key.to_string(), name: name.to_string() }).collect()
}

fn week(days: [(&[&str], &str); 7]) -> Week {
    let timed = |e: &str| match e.rsplit_once(' ') {
        Some((title, time)) if time.contains(':') => (title.to_string(), time.to_string()),
        _ => (e.to_string(), String::new()),
    };
    days.iter().map(|(events, idea)| (events.iter().map(|e| timed(e)).collect(), idea.to_string())).collect()
}

/// An invented day, to look around in.
pub fn home() -> Day {
    let missions = vec![
        mission("pedal", "Loop pedal", &["dev", "hardware"], 0, "It loops on the desk. The real pedalboard still needs its test.", "moved today",
          "A looper that never clicks when it wraps around. The undo switch is next, and that can go on without the pedalboard."),
        mission("radio", "Kitchen radio", &["dev", "music"], 0, "Changing stations still means editing a file.", "four days in a row",
          "An old radio with a new inside. Playback is solid; picking a station from the couch is the rough edge left."),
        mission("synth", "Pocket synth", &["hardware", "music"], 0, "The new firmware is built and ready to flash.", "moved today",
          "A synth that fits in a coat. The new filter reports its own load, so one evening at the bench settles most of it."),
        mission("editor", "Tiny editor", &["dev"], 0, "Undo after a paste is the last papercut.", "moved Monday",
          "Your own text editor. You live in it, so small fixes here pay off everywhere."),
        mission("birds", "Bird spotter", &["machine learning"], 0, "Trying the smaller model on the balcony.", "moved today",
          "A microphone that knows who's singing. No sparrow has been called an owl since the last training."),
        mission("drums", "Drum pads", &["hardware", "music"], 1, "One MIDI test decides what's next.", "napping for 25 days",
          "Eight pads made of old mouse mats. They play; the MIDI clock needs one more listen and two pads need gluing."),
        mission("reverb", "Reverb box", &["hardware", "music"], 1, "The boards are ready to order.", "napping for 47 days",
          "A small room in a small box. The design is finished and the files are packed. Only the order is left."),
        mission("spanish", "Talking in Spanish", &["learning", "machine learning"], 2, "Needs a new voice, then a real conversation.", "napping for 30 days",
          "Spoken practice with a patient computer. The lessons are there; the voice sounded like a train station."),
    ];
    let glories = numbered(vec![
        glory(0, "Run the pedalboard test", "The pedalboard test", 10, true, true, &["Plug in the guitar", "Play something for a minute", "Pull the power while it plays"]),
        glory(0, "Teach the undo switch two layers", "The undo switch", 120, false, false, &["Keep the last take", "Fade between them"]),
        glory(1, "Design a station picker", "The station picker", 60, true, false, &["Sketch the dial", "See what one knob can do"]),
        glory(1, "Check the station list for dead links", "The station list", 5, false, true, &[]),
        glory(2, "Flash the new firmware", "The new firmware", 15, true, true, &["Flash over USB", "Listen to the filter"]),
        glory(2, "Write down the filter's load", "The filter's load", 5, false, false, &[]),
        glory(3, "Fix undo after a paste", "Undo after a paste", 45, false, false, &[]),
        glory(4, "Note any wrong birds this week", "The bird check", 5, true, false, &[]),
        glory(5, "Repeat the MIDI clock test", "The MIDI clock test", 15, true, false, &[]),
        glory(5, "Glue pads 7 and 8", "The pad fix", 15, true, false, &[]),
        glory(6, "Order the reverb boards", "The board order", 10, true, true, &["Upload the zip", "Pick a color", "Order"]),
        glory(7, "Try the new voice", "The new voice", 5, false, true, &[]),
        glory(7, "Have one real conversation", "The first conversation", 20, true, false, &["Say hello", "Order a coffee", "Complain about the weather"]),
    ]);
    let notes = ["ask about the bench power supply", "@radio stations by mood?", "  _rainy_, late, cooking", "bring the **long** USB cable for #synth-1"];
    let week = week([
    (&["dinner 19:00"], "order the boards"),
    (&[], "synth at the bench"),
    (&["call home 11"], ""),
    (&["book club 18:00"], "pedal test"),
    (&["jam 20:00"], "station doodles"),
    (&["dentist 10:00"], ""),
    (&["fireworks"], ""),
    ]);
    Day {
        missions, glories, week, people: people(&[("noor", "Noor from the synth meetup"), ("teo", "Teo"), ("yuki", "Yuki, next door")]),
        notes: notes.map(String::from).to_vec(), weather: "6° and drizzling".into(),
        reminder: Some((10, "The reverb boards are still waiting for you to hit order, by the way.".into())),
        ..Day::default()
    }
}

/// An invented work day, to try the profile with.
pub fn work() -> Day {
    let missions = vec![
        mission("gateway", "Gateway timeouts", &["on call"], 0, "Quiet since the rollback. The write-up is still open.", "moved today",
          "Requests timed out for twenty minutes on Tuesday night. The rollback fixed it; the cause is known but not written down."),
        mission("quota", "Quota service", &["tickets"], 0, "Two of five tickets left before the beta.", "moved yesterday",
          "Per-team limits. The API is done, the admin page and the docs are not."),
        mission("reviews", "Reviews", &["people"], 0, "Two pull requests are waiting for you.", "moved today",
          "Everything other people need from you before they can go on."),
        mission("runners", "Bigger CI runners", &["tickets"], 1, "Waiting for the budget answer.", "quiet for 9 days",
          "Builds queue for too long in the afternoon. The new runners are picked and priced."),
    ];
    let glories = numbered(vec![
        glory(0, "Write up the gateway incident", "The write-up", 45, true, false, &["Timeline", "Cause", "What changes now"]),
        glory(0, "Lower the noisy latency alert", "The latency alert", 10, true, true, &[]),
        glory(1, "Finish the admin page", "The admin page", 120, true, false, &["Table", "Edit form", "Permissions"]),
        glory(1, "Draft the quota docs", "The docs draft", 15, false, true, &[]),
        glory(2, "Review the retry change", "The retry review", 15, true, true, &[]),
        glory(2, "Answer the schema question", "The schema answer", 5, true, true, &[]),
        glory(3, "Ask about the runner budget again", "The budget nudge", 5, true, true, &[]),
    ]);
    let week = week([
        (&["standup 9:30"], "write-up"),
        (&[], ""),
        (&[], ""),
        (&["planning 10:00"], "admin page"),
        (&["1:1 14:00"], ""),
        (&["on call"], ""),
        (&["on call"], "docs"),
    ]);
    Day {
        missions, glories, week, people: people(&[("imani", "Imani, platform"), ("ravi", "Ravi, on call this week")]),
        notes: vec!["bring up #runners-1 in planning".into()], weather: "6° and drizzling".into(),
        reminder: Some((4, "Someone can't merge until the retry change is reviewed.".into())),
        ..Day::default()
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum When { Any, Night, Did }

/// Goodbyes: phrase, how it sounds, what it means. The local model was tried for these, and its were empty or plain.
pub const BYES: [(&str, &str, &str, When); 18] = [
    ("seeya later", "", "", When::Any),
    ("またね", "mata ne", "see you", When::Any),
    ("じゃあね", "jā ne", "later, then", When::Any),
    ("また明日", "mata ashita", "see you tomorrow", When::Any),
    ("バイバイキン", "baibaikin", "Baikinman's exit line, usually from the sky", When::Any),
    ("お疲れさま", "otsukaresama", "you put the effort in today", When::Did),
    ("おやすみ", "oyasumi", "good night", When::Night),
    ("nos vemos", "", "we'll see each other", When::Any),
    ("chao, pescao", "", "bye, fish", When::Any),
    ("hasta luego, cocodrilo", "", "see you later, alligator", When::Any),
    ("hasta mañana", "", "until tomorrow", When::Any),
    ("bien hecho, nos vemos", "", "nicely done, see you", When::Did),
    ("que descanses", "", "rest well", When::Night),
    ("拜拜", "báibái", "bye-bye", When::Any),
    ("回头见", "huítóu jiàn", "turn your head and we'll meet again", When::Any),
    ("明天见", "míngtiān jiàn", "see you tomorrow", When::Any),
    ("慢走", "màn zǒu", "walk slowly, as hosts tell their guests", When::Any),
    ("晚安", "wǎn'ān", "good night", When::Night),
];

pub const WORK_HELLOS: [[&str; 3]; 4] = [
    ["Morning. Coffee first.", "Oh good, you're up.", "Hey. Easy start."],
    ["Hey, you.", "Oh, hi. Perfect timing.", "There you are."],
    ["Evening. Still at it?", "Hey, you.", "There you are."],
    ["Still up, huh?", "Psst. It's late.", "The owls say hi."],
];

pub const HOME_HELLOS: [[&str; 3]; 4] = [
    ["Oh good, you're up.", "Morning. Coffee first, toys second.", "Hey, sleepyhead."],
    ["Hey, you.", "Oh, hi. Perfect timing.", "There you are."],
    ["Evening. The rack is warm.", "Hey, the night's young.", "There you are."],
    ["Still up, huh?", "Psst. It's late.", "The owls say hi."],
];
