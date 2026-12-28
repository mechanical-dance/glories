//! A pixel canvas for the terminal: every cell is two stacked square-ish pixels (drawn with a half block)
//! plus an optional letter on top, so soft light and tilted cards can sit behind crisp text.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use ratatui::{buffer::Buffer, style::{Color, Modifier, Style}};

pub type C = [f32; 3];

/// Letter styles, combined as bits.
pub const BOLD: u8 = 1;
pub const ITAL: u8 = 2;
pub const STRIKE: u8 = 4;
/// Bits 3..7 of the style byte carry a (hyper)link's id for this frame (0 is no link; `App::link_id`
/// hands them out, up to 31), so a wrapped link stays one id across the rows it lands on once drawn,
/// underlined, and opened on command+click.
const LINK_MASK: u8 = 0b1111_1000;
pub fn link_id(style: u8) -> u8 { style >> 3 }
pub fn with_link(style: u8, id: u8) -> u8 { (style & !LINK_MASK) | (id.min(31) << 3) }

/// Letters that each have their own colour and style.
pub type Ink = Vec<(char, C, u8)>;

pub fn hex(h: u32) -> C {
    [(h >> 16 & 255) as f32, (h >> 8 & 255) as f32, (h & 255) as f32]
}
pub fn mix(a: C, b: C, t: f32) -> C {
    let t = t.clamp(0.0, 1.0);
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// The colours of a glory, from the shadow outwards.
pub fn spectrum(t: f32) -> C {
    const RING: [u32; 6] = [0x6F7FD8, 0x5DB8E0, 0x7CCFB0, 0xE6CF8C, 0xE59A86, 0xA67FC4];
    let t = t.rem_euclid(1.0) * RING.len() as f32;
    let i = t as usize % RING.len();
    let f = t.fract();
    mix(hex(RING[i]), hex(RING[(i + 1) % RING.len()]), f * f * (3.0 - 2.0 * f))
}

#[derive(Clone, Copy)]
pub struct Px {
    pub half: [C; 2],
    pub ch: char,
    pub fg: C,
    pub style: u8,
}

#[derive(Clone)]
pub struct Canvas {
    pub w: i32,
    pub h: i32,
    pub px: Vec<Px>,
    /// (Hyper)links drawn this frame, by id (1-based; index 0 is id 1). `App::link_id` hands out the ids.
    pub hrefs: Vec<String>,
}

/// Letters of a card, laid out flat before the card is posed.
pub struct Face {
    pub w: i32,
    pub h: i32,
    pub letters: Vec<(i32, i32, char, C, u8)>,
}

impl Face {
    pub fn new(w: i32, h: i32) -> Self {
        Self { w, h, letters: vec![] }
    }
    pub fn put(&mut self, x: i32, y: i32, s: &str, fg: C, bold: bool) {
        self.ink(x, y, &s.chars().map(|c| (c, fg, 0)).collect::<Vec<_>>(), bold);
    }
    /// Letters that each have their own colour.
    pub fn ink(&mut self, mut x: i32, y: i32, s: &[(char, C, u8)], bold: bool) {
        for &(ch, fg, style) in s {
            if x < self.w - 1 && y < self.h && y >= 0 {
                self.letters.push((x, y, ch, fg, style | bold as u8));
            }
            x += wide(ch);
        }
    }
    pub fn right(&mut self, y: i32, s: &str, fg: C) {
        self.put(self.w - 3 - s.width() as i32, y, s, fg, false);
    }
}

/// Where a card is. `x`,`y` are its centre in cells, `roll` in degrees.
#[derive(Clone, Copy)]
pub struct Pose {
    pub x: f32,
    pub y: f32,
    pub roll: f32,
}

/// Signed distance to a rounded box centred on the origin (pixels; negative inside).
pub fn round_box(u: f32, v: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let (qx, qy) = (u.abs() - hw + r, v.abs() - hh + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Self {
        let px = Px { half: [[0.0; 3]; 2], ch: ' ', fg: [255.0; 3], style: 0 };
        Self { w, h, px: vec![px; (w * h) as usize], hrefs: vec![] }
    }

    /// Repaint every pixel from its position (x, y in pixels; a row is two pixels tall).
    pub fn shade(&mut self, f: impl Fn(f32, f32, C) -> C) {
        for y in 0..self.h {
            for x in 0..self.w {
                let p = &mut self.px[(y * self.w + x) as usize];
                for k in 0..2 {
                    p.half[k] = f(x as f32 + 0.5, (y * 2) as f32 + k as f32 + 0.5, p.half[k]);
                }
            }
        }
    }

    /// Dim everything drawn so far, letters included.
    pub fn dim(&mut self, to: C, t: f32) {
        for p in &mut self.px {
            p.half = [mix(p.half[0], to, t), mix(p.half[1], to, t)];
            p.fg = mix(p.fg, to, t);
        }
    }

    pub fn put(&mut self, x: i32, y: i32, s: &str, fg: C, bold: bool, ital: bool) -> i32 {
        let style = bold as u8 * BOLD | ital as u8 * ITAL;
        s.chars().fold(x, |x, ch| self.set(x, y, ch, fg, style))
    }

    /// Place one letter; returns the column after it.
    pub fn set(&mut self, x: i32, y: i32, ch: char, fg: C, style: u8) -> i32 {
        if x >= 0 && x < self.w && y >= 0 && y < self.h {
            let p = &mut self.px[(y * self.w + x) as usize];
            (p.ch, p.fg, p.style) = (ch, fg, style);
            if wide(ch) == 2 && x + 1 < self.w {
                self.px[(y * self.w + x + 1) as usize].ch = REST;
            }
        }
        x + wide(ch)
    }

    pub fn ink(&mut self, mut x: i32, y: i32, s: &[(char, C, u8)], bold: bool) {
        for &(ch, fg, style) in s {
            x = self.set(x, y, ch, fg, style | bold as u8);
        }
    }

    /// A tiny glory: soft light around the middle of a cell.
    pub fn glow(&mut self, x: i32, y: i32, c: C, strength: f32) {
        let (cx, cy) = (x as f32 + 0.5, y as f32 * 2.0 + 1.0);
        for yy in (y - 1).max(0)..(y + 2).min(self.h) {
            for xx in (x - 2).max(0)..(x + 3).min(self.w) {
                let p = &mut self.px[(yy * self.w + xx) as usize];
                for k in 0..2 {
                    let d = (xx as f32 + 0.5 - cx).hypot((yy * 2) as f32 + k as f32 + 0.5 - cy);
                    p.half[k] = mix(p.half[k], c, strength * (-d * d / 1.3).exp());
                }
            }
        }
    }

    /// Draw a posed card over what is there. `fade` mixes it toward `bg` (0 is solid colour).
    pub fn card(&mut self, face: &Face, pose: Pose, accent: C, bg: C, fade: f32, clip: i32) {
        self.lined_card(face, pose, accent, bg, fade, clip, None)
    }

    /// A card whose top line shows progress: how far along it is lit, and how much of it is in glory colours (both 0 to 1).
    #[allow(clippy::too_many_arguments)]
    pub fn lined_card(&mut self, face: &Face, pose: Pose, accent: C, bg: C, fade: f32, clip: i32, line: Option<(f32, f32)>) {
        // Cards in the background dissolve toward the sides instead of being cut off.
        let behind = (fade / 0.5).min(1.0);
        let edge = |x: i32| 1.0 - behind * (1.0 - (x.min(clip - 1 - x) as f32 / 16.0).clamp(0.0, 1.0));
        let (sin, cos) = pose.roll.to_radians().sin_cos();
        let (hw, hh) = (face.w as f32 / 2.0, face.h as f32);
        let (cx, cy) = (pose.x, pose.y * 2.0);
        let reach = hw.hypot(hh) + 6.0;
        let x0 = ((cx - reach) as i32).max(0);
        let x1 = ((cx + reach) as i32).min(clip).min(self.w);
        let y0 = (((cy - reach) / 2.0) as i32).max(0);
        let y1 = (((cy + reach) / 2.0) as i32 + 1).min(self.h);
        for y in y0..y1 {
            for x in x0..x1 {
                let p = &mut self.px[(y * self.w + x) as usize];
                let solid = edge(x);
                let mut cover = 0.0;
                for k in 0..2 {
                    let (dx, dy) = (x as f32 + 0.5 - cx, (y * 2) as f32 + k as f32 + 0.5 - cy);
                    let (u, v) = (dx * cos + dy * sin, -dx * sin + dy * cos);
                    // A soft shadow, a little below the card.
                    let sd = round_box(u, v - 1.5, hw, hh, 3.0).max(0.0);
                    p.half[k] = mix(p.half[k], hex(0x0C1216), 0.42 * solid * (-sd / 2.2).exp());
                    let d = round_box(u, v, hw, hh, 2.6);
                    let c = (0.5 - d).clamp(0.0, 1.0);
                    if c > 0.0 {
                        let down = (v + hh) / (2.0 * hh);
                        let light = (1.0 - down) * 0.75 + (0.5 - u / (4.0 * hw)) * 0.25;
                        let mut s = mix(hex(0x24323B), hex(0x34464F), light);
                        s = mix(s, accent, 0.13 * (1.0 - down).powi(2));
                        // Light catches the top edge only.
                        let top = (1.0 - (v + hh)).clamp(0.0, 1.0);
                        s = mix(s, accent, 0.05 * (1.0 + d).clamp(0.0, 1.0));
                        let (c_top, bright) = line.map_or((accent, 0.5), |(far, glory)| {
                            let along = u + hw;
                            // The lit part ends softly, two pixels wide.
                            let lit = ((far * (2.0 * hw + 2.0) - along) / 2.0).clamp(0.0, 1.0);
                            (mix(accent, spectrum(0.02 + along / (2.0 * hw) * 0.86), glory), 0.26 + 1.2 * lit)
                        });
                        s = mix(s, c_top, bright * top);
                        p.half[k] = mix(p.half[k], mix(s, bg, fade), c * solid);
                    }
                    cover += c / 2.0;
                }
                if cover > 0.4 {
                    p.ch = ' ';
                }
            }
        }
        for &(lx, ly, ch, fg, style) in &face.letters {
            if ch == ' ' {
                continue;
            }
            let (u, v) = (lx as f32 + 0.5 - hw, (ly as f32 + 0.5) * 2.0 - hh);
            let x = (cx + u * cos - v * sin).floor() as i32;
            let y = ((cy + u * sin + v * cos) / 2.0).floor() as i32;
            if x < clip && edge(x) > 0.15 {
                self.set(x, y, ch, mix(bg, mix(fg, bg, fade), edge(x)), style);
            }
        }
    }

    pub fn write(&self, buf: &mut Buffer) {
        // Ordered dither, so slow gradients do not band.
        const BAYER: [f32; 4] = [-0.375, 0.125, 0.375, -0.125];
        for y in 0..self.h {
            // Zellij looks for addresses in the text by itself, and only a real space ends one. Without it, the
            // half blocks and the words behind them would end up in the address.
            let mut link = false;
            for x in 0..self.w {
                let p = &self.px[(y * self.w + x) as usize];
                link |= link_id(p.style) != 0;
                let rgb = |c: C, k: i32| {
                    let n = BAYER[((x & 1) + 2 * (k & 1)) as usize] + 0.5;
                    Color::Rgb((c[0] + n) as u8, (c[1] + n) as u8, (c[2] + n) as u8)
                };
                let Some(cell) = buf.cell_mut((x as u16, y as u16)) else { continue };
                // A wide letter whose second half was covered shows as blank.
                let torn = wide(p.ch) == 2 && (x + 1 >= self.w || self.px[(y * self.w + x + 1) as usize].ch != REST);
                if p.ch == ' ' && std::mem::take(&mut link) {
                    cell.set_char(' ').set_style(Style::new().bg(rgb(mix(p.half[0], p.half[1], 0.5), 0)));
                } else if p.ch == ' ' || p.ch == REST || torn {
                    cell.set_char('▀').set_style(Style::new().fg(rgb(p.half[0], 0)).bg(rgb(p.half[1], 1)));
                } else {
                    let mut m = Modifier::empty();
                    m.set(Modifier::BOLD, p.style & BOLD != 0);
                    m.set(Modifier::ITALIC, p.style & ITAL != 0);
                    m.set(Modifier::CROSSED_OUT, p.style & STRIKE != 0);
                    m.set(Modifier::UNDERLINED, link_id(p.style) != 0);
                    let bg = mix(p.half[0], p.half[1], 0.5);
                    cell.set_char(p.ch).set_style(Style::new().fg(rgb(p.fg, 0)).bg(rgb(bg, 0)).add_modifier(m));
                }
            }
        }
    }
}

/// Marks the second cell of a wide letter.
pub const REST: char = '\0';

pub fn wide(c: char) -> i32 {
    c.width().unwrap_or(0) as i32
}

pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in s.split_whitespace() {
        let line = out.last_mut().unwrap();
        if line.is_empty() {
            line.push_str(word);
        } else if line.width() + 1 + word.width() <= w {
            line.push(' ');
            line.push_str(word);
        } else {
            out.push(word.into());
        }
    }
    out
}

/// Break letters into lines at spaces; a word longer than a line is split.
pub fn flow(ink: &Ink, w: usize) -> Vec<Ink> {
    let long = |i: &[(char, C, u8)]| i.iter().map(|l| wide(l.0)).sum::<i32>();
    let mut out: Vec<Ink> = vec![vec![]];
    for word in ink.split(|l| l.0 == ' ').filter(|word| !word.is_empty()) {
        for part in chunks(&word.to_vec(), w) {
            let line = out.last_mut().unwrap();
            if line.is_empty() {
                line.extend(part);
            } else if long(line) + 1 + long(&part) <= w as i32 {
                line.push((' ', part[0].1, 0));
                line.extend(part);
            } else {
                out.push(part);
            }
        }
    }
    out
}

/// Break letters into lines exactly `w` wide, keeping every space, for text being typed.
pub fn chunks(ink: &Ink, w: usize) -> Vec<Ink> {
    let (mut out, mut used) = (vec![vec![]], 0);
    for &l in ink {
        if used + wide(l.0) > w as i32 && used > 0 {
            out.push(vec![]);
            used = 0;
        }
        out.last_mut().unwrap().push(l);
        used += wide(l.0);
    }
    out
}

/// Where lines break for text `w` cells wide, as spans of character index: before a word that would
/// not fit, keeping the space that ends the line before it. Only a word longer than the line is cut,
/// cell by cell. Shared by the row math for the cursor (`input::rows`) and the lines drawn while
/// typing (`wrapped`), so the two always agree on where a line breaks.
pub fn breaks(chars: &[char], w: usize) -> Vec<(usize, usize)> {
    if w == 0 || chars.is_empty() {
        return vec![(0, chars.len())];
    }
    let w = w as i32;
    // A token too wide for an empty line is cut into full-width pieces, keeping the short last one.
    let force = |start: usize, end: usize, out: &mut Vec<(usize, usize)>| -> (usize, i32) {
        let (mut seg, mut used) = (start, 0);
        for i in start..end {
            let cw = wide(chars[i]);
            if used + cw > w && used > 0 {
                out.push((seg, i));
                seg = i;
                used = 0;
            }
            used += cw;
        }
        (seg, used)
    };
    let (mut out, mut line, mut used, mut i) = (vec![], 0usize, 0i32, 0usize);
    while i < chars.len() {
        let start = i;
        let gap = chars[i] == ' ';
        while i < chars.len() && (chars[i] == ' ') == gap { i += 1 }
        let width: i32 = chars[start..i].iter().map(|&c| wide(c)).sum();
        if used > 0 && used + width > w {
            out.push((line, start));
            (line, used) = (start, 0);
        }
        if used == 0 && width > w {
            (line, used) = force(start, i, &mut out);
        } else {
            used += width;
        }
    }
    out.push((line, chars.len()));
    out
}

/// Break letters into lines at spaces, keeping every character, for text being typed; only a word
/// longer than the line is split. Uses the same breaks as `input::rows`, so the cursor stays lined up.
pub fn wrapped(ink: &Ink, w: usize) -> Vec<Ink> {
    let chars: Vec<char> = ink.iter().map(|l| l.0).collect();
    breaks(&chars, w).into_iter().map(|(s, e)| ink[s..e].to_vec()).collect()
}

/// One line of letters, shortened to fit.
pub fn clip(mut ink: Ink, w: usize) -> Ink {
    if ink.iter().map(|l| wide(l.0)).sum::<i32>() <= w as i32 {
        return ink;
    }
    let mut room = w as i32 - 1;
    let keep = ink.iter().take_while(|l| { room -= wide(l.0); room >= 0 }).count();
    ink.truncate(keep);
    let c = ink.last().map_or([0.0; 3], |l| l.1);
    ink.push(('…', c, 0));
    ink
}

pub fn cut(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.into();
    }
    let mut room = w as i32 - 1;
    let kept: String = s.chars().take_while(|&c| { room -= wide(c); room >= 0 }).collect();
    kept.trim_end().to_string() + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(s: &str) -> Ink { s.chars().map(|c| (c, [0.0; 3], 0)).collect() }
    fn text(i: &Ink) -> String { i.iter().map(|l| l.0).collect() }

    #[test]
    fn breaks_at_a_space_instead_of_mid_word() {
        // At width 8, cutting exactly would split "reverb" as "ra re" / "verb"; wrapping at the
        // space keeps it whole, even though that leaves room unused on the line before it.
        let spans = breaks(&"radio reverb".chars().collect::<Vec<_>>(), 8);
        assert_eq!(spans, vec![(0, 6), (6, 12)]);
    }

    #[test]
    fn only_a_word_longer_than_the_line_is_split() {
        let spans = breaks(&"abcdefghij".chars().collect::<Vec<_>>(), 4);
        assert_eq!(spans, vec![(0, 4), (4, 8), (8, 10)], "no spaces to break at, so the word is cut");
    }

    #[test]
    fn wrapped_matches_the_same_breaks_as_chars() {
        let lines = wrapped(&ink("radio reverb"), 8);
        assert_eq!(lines.iter().map(text).collect::<Vec<_>>(), vec!["radio ".to_string(), "reverb".to_string()]);
    }
}
