//! `/`: find any mission, glory or step by a few letters, and go there.

use super::*;

const ROWS: usize = 10;

pub struct Search { text: Vec<char>, cur: usize, pick: usize, pub at: f32 }
impl Search {
    pub fn new(at: f32) -> Self { Self { text: vec![], cur: 0, pick: 0, at } }
    /// Pasted text is typed in at the cursor, as text.
    pub fn paste(&mut self, s: &str) { input::insert(&mut self.text, &mut self.cur, s); self.pick = 0 }
}

/// How well one typed word fits: 0 starts a word, 1 is inside one, 2 has its letters in order within one.
fn fit(q: &str, text: &str) -> Option<usize> {
    if let Some(at) = text.find(q) {
        let starts = |at: usize| !text[..at].ends_with(char::is_alphanumeric);
        return Some(if starts(at) || text.match_indices(q).any(|(at, _)| starts(at)) { 0 } else { 1 });
    }
    let loose = |w: &str| {
        let mut left = w.chars();
        w.chars().next() == q.chars().next() && q.chars().all(|c| left.any(|l| l == c))
    };
    (q.chars().count() > 2 && text.split(|c: char| !c.is_alphanumeric()).any(loose)).then_some(2)
}
/// All typed words together; every one has to be there somewhere.
fn fits(words: &[&str], text: &str) -> Option<usize> { words.iter().map(|q| fit(q, text)).sum() }

impl App {
    /// What the typed words find, nearest first: missions, then open work, then what's finished. With nothing typed, the missions.
    pub fn hits(&self, typed: &str) -> Vec<Target> {
        let typed = typed.to_lowercase();
        // `@` and `#` are how you'd write it in a note; they're not needed here.
        let words: Vec<&str> = typed.split_whitespace().map(|w| w.trim_start_matches(['@', '#'])).filter(|w| !w.is_empty()).collect();
        let live = |p: usize| self.missions[p].status != DONE;
        let away = |p: usize| !self.deck.contains(&p);
        let mut hits: Vec<((usize, bool, usize), Target)> = vec![];
        for (n, p) in self.missions.iter().enumerate().filter(|p| live(p.0)) {
            if let Some(far) = fits(&words, &format!("{} {}", p.key, p.name).to_lowercase()) { hits.push(((0, away(n), far), Now(n))) }
        }
        for (i, it) in self.glories.iter().enumerate().filter(|i| !words.is_empty() && live(i.1.mission)) {
            let id = self.id(i);
            let around = format!("{id} {}", self.missions[it.mission].name).to_lowercase();
            let own = format!("{around} {}", self.bare(&it.text).to_lowercase());
            let group = |done: bool| 1 + done as usize;
            if let Some(far) = fits(&words, &own) {
                let exact = words == [id.as_str()];
                hits.push(((if exact { 0 } else { group(it.done.is_some()) }, false, far), Glory(i)));
                continue;
            }
            for (k, s) in it.steps.iter().enumerate() {
                if let Some(far) = fits(&words, &format!("{around} {}", self.bare(&s.text).to_lowercase())) {
                    hits.push(((group(it.done.is_some() || s.done.is_some()), true, far), Step(i, k)));
                }
            }
        }
        hits.sort_by_key(|h| h.0);
        hits.into_iter().map(|h| h.1).collect()
    }

    pub fn search_key(&mut self, k: KeyCode, m: KeyModifiers) {
        use KeyCode::*;
        let Some(s) = &mut self.search else { return };
        match k {
            Esc => return self.search = None,
            Up | Down | Enter => {
                let (typed, pick) = (s.text.iter().collect::<String>(), s.pick);
                let hits = self.hits(&typed);
                let n = hits.len();
                if n == 0 { return }
                let pick = pick.min(n - 1);
                if k == Enter { self.search = None; return self.go(hits[pick]) }
                if let Some(s) = &mut self.search { s.pick = (pick + if k == Down { 1 } else { n - 1 }) % n }
                return;
            }
            _ => { if input::edit(&mut s.text, &mut s.cur, k, m) { s.pick = 0 } }
        }
    }

    /// Open the mission something is on, with the cursor there, whatever was filtered out or put away.
    pub(crate) fn go(&mut self, to: Target) {
        let p = match to { Glory(i) | Step(i, _) => self.glories[i].mission, Now(p) => p, _ => return };
        self.let_go();
        if !self.deck.contains(&p) {
            self.send(Change::Hidden(self.missions[p].key.clone(), false));
            self.undo.retain(|u| !matches!(u, Undo::Hidden(_, o) if *o == p));
            self.return_mission(p, self.at);
        }
        self.reveal(p);
        if let Some(at) = self.shown().iter().position(|&d| d == p) {
            self.at = at;
            let n = self.shown().len() as f32;
            self.pos += ((at as f32 - self.pos) / n).round() * n;
        }
        self.pick_front();
        self.open = true;
        self.home();
        if !matches!(to, Now(_)) { self.cursor = to }
    }

    pub fn draw_search(&self, cv: &mut Canvas, night: C) {
        let Some(s) = &self.search else { return };
        let (w, h) = (cv.w, cv.h);
        let t = ease((self.now - s.at) / 0.45);
        cv.dim(hex(0x10171C), 0.72 * t);
        let (text, soft, faint) = (hex(TEXT), hex(SOFT), hex(FAINT));
        let typed: String = s.text.iter().collect();
        let hits = self.hits(&typed);
        let rows = ROWS.min((h - 7).max(1) as usize);
        let (sw, sh) = (72.min(w - 4), rows as i32 + 5);
        let inner = (sw - 6).max(8) as usize;
        let mut f = Face::new(sw, sh);
        // The caret is where you're typing; a long line scrolls to keep it on show.
        let mut shown = s.text.clone();
        shown.insert(s.cur, '▏');
        let over = (s.cur + 1).saturating_sub(inner.saturating_sub(8));
        let mut line: Ink = shown.iter().skip(over).map(|&c| (c, if c == '▏' { hex(GOLD) } else { text }, 0)).collect();
        if s.text.is_empty() { line.extend(plain("search", faint)) }
        f.ink(3, 1, &line, false);
        if !typed.trim().is_empty() { f.right(1, &hits.len().to_string(), faint) }
        let pick = s.pick.min(hits.len().saturating_sub(1));
        let from = (pick + 1).saturating_sub(rows);
        let name = |t: &Target| match *t { Glory(i) | Step(i, _) => self.id(i), Now(p) => self.missions[p].key.clone(), _ => String::new() };
        // Names line up, as wide as the widest on show.
        let col = hits.iter().skip(from).take(rows).map(|t| name(t).width()).max().unwrap_or(0).min(inner / 2);
        for (n, hit) in hits.iter().enumerate().skip(from).take(rows) {
            let y = 3 + (n - from) as i32;
            let on = n == pick;
            let (p, what, done) = match *hit {
                Now(p) => (p, self.missions[p].name.clone(), false),
                Glory(i) => (self.glories[i].mission, self.bare(&self.glories[i].text), self.glories[i].done.is_some()),
                Step(i, k) => (self.glories[i].mission, self.bare(&self.glories[i].steps[k].text), self.glories[i].done.is_some() || self.glories[i].steps[k].done.is_some()),
                _ => continue,
            };
            let mark = match *hit { Glory(_) => self.mark(done.then_some(-9.0), false, on), Step(..) => self.mark(done.then_some(-9.0), true, on), _ => " " };
            let a = accent(&self.missions[p]);
            f.put(3, y, mark, if done { faint } else { a }, false);
            f.put(5, y, &cut(&name(hit), col), if done { faint } else { a }, false);
            let tail = if done { "done" } else { "" };
            let x = 5 + col as i32 + 2;
            let room = (sw - 3 - x - if done { 6 } else { 0 }).max(4) as usize;
            f.put(x, y, &cut(&what, room), if on { text } else if done { faint } else { soft }, on);
            f.right(y, tail, faint);
        }
        if hits.is_empty() { f.put(3, 3, "Nothing like that.", faint, false) }
        let pose = Pose { x: w as f32 / 2.0, y: h as f32 / 2.0 + (1.0 - t) * 7.0, roll: 0.0 };
        cv.card(&f, pose, hex(GOLD), night, (1.0 - t) * 0.8, w);
    }
}
