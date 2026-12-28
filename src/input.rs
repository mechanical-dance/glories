//! Keys for a line of text, the same in every field: mission files, notes and search.

use super::canvas::{breaks, wide};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

/// A word is letters and digits; everything else is a gap or a mark.
fn is_word(c: char) -> bool { c.is_alphanumeric() }

/// Where one word to the left of `cur` starts: past any gap, then to the start of the word.
pub fn word_left(text: &[char], cur: usize) -> usize {
    let mut at = cur;
    while at > 0 && !is_word(text[at - 1]) { at -= 1 }
    while at > 0 && is_word(text[at - 1]) { at -= 1 }
    at
}

/// Where one word to the right of `cur` ends: past any gap, then to the end of the word.
pub fn word_right(text: &[char], cur: usize) -> usize {
    let mut at = cur;
    while at < text.len() && !is_word(text[at]) { at += 1 }
    while at < text.len() && is_word(text[at]) { at += 1 }
    at
}

/// Type `s` at the cursor. Line breaks become spaces, so pasted text stays one line.
pub fn insert(text: &mut Vec<char>, cur: &mut usize, s: &str) {
    for c in s.chars().filter(|&c| c != '\r') {
        text.insert(*cur, if c.is_control() { ' ' } else { c });
        *cur += 1;
    }
}

/// Keys that edit the line at the cursor. False for anything else, so the caller can use it.
/// Up and Down are left to `vertical`, which needs the width the text is drawn in.
pub fn edit(text: &mut Vec<char>, cur: &mut usize, k: KeyCode, m: KeyModifiers) -> bool {
    use KeyCode::*;
    let (ctrl, alt) = (m.contains(KeyModifiers::CONTROL), m.contains(KeyModifiers::ALT));
    let (c, n) = (*cur, text.len());
    match k {
        Char(ch) if ctrl => match ch.to_ascii_lowercase() {
            'a' => *cur = 0,
            'e' => *cur = n,
            'b' => *cur = c.saturating_sub(1),
            'f' => *cur = (c + 1).min(n),
            'd' if c < n => { text.remove(c); }
            'h' => return back(text, cur),
            'u' if c > 0 => { text.drain(..c); *cur = 0 }
            'k' => text.truncate(c),
            'w' => { let to = word_left(text, c); text.drain(to..c); *cur = to }
            _ => return false,
        },
        // Option with a letter is a shortcut, and those are only the word keys; other letters are not typed.
        Char(ch) if alt && matches!(ch.to_ascii_lowercase(), 'b' | 'f' | 'd') => match ch.to_ascii_lowercase() {
            'b' => *cur = word_left(text, c),
            'f' => *cur = word_right(text, c),
            _ => { let to = word_right(text, c); text.drain(c..to); }
        },
        Char(ch) if alt && ch.is_ascii_alphanumeric() => return false,
        // Option types accents and symbols as characters of their own.
        Char(ch) => insert(text, cur, &ch.to_string()),
        Backspace if ctrl || alt => { let to = word_left(text, c); if to == c { return false } text.drain(to..c); *cur = to }
        Backspace => return back(text, cur),
        Delete if c < n => { text.remove(c); }
        Left if ctrl || alt => *cur = word_left(text, c),
        Left => *cur = c.saturating_sub(1),
        Right if ctrl || alt => *cur = word_right(text, c),
        Right => *cur = (c + 1).min(n),
        Home => *cur = 0,
        End => *cur = n,
        _ => return false,
    }
    true
}

/// Delete the character before the cursor; false at the start, so a note can join the line above.
fn back(text: &mut Vec<char>, cur: &mut usize) -> bool {
    if *cur == 0 { return false }
    *cur -= 1;
    text.remove(*cur);
    true
}

/// The rows the text takes `w` columns wide, as the span of characters each holds, breaking at a
/// space and only splitting a word longer than a row. A full row that ends where the cursor is
/// leaves the cursor a row of its own, so the caret is always on show. Width 0 means no wrapping.
pub fn rows(text: &[char], w: usize, cur: usize) -> Vec<(usize, usize)> {
    let mut out = breaks(text, w);
    let last = out.last().copied().unwrap_or((0, 0));
    let used: i32 = text[last.0..last.1].iter().map(|&c| wide(c)).sum();
    if cur == text.len() && w != 0 && used >= w as i32 { out.push((text.len(), text.len())) }
    out
}

/// The row the cursor is on.
pub fn row_of(rows: &[(usize, usize)], cur: usize) -> usize { rows.iter().rposition(|r| r.0 <= cur).unwrap_or(0) }

/// Up or down one row, keeping the column as near as it can. False, and the cursor stays, when
/// there is no row that way, so the caller can use the key for something else.
pub fn vertical(text: &[char], cur: &mut usize, down: bool, w: usize) -> bool {
    let rows = rows(text, w, *cur);
    let r = row_of(&rows, *cur);
    let to = if down { r + 1 } else { r.wrapping_sub(1) };
    if to >= rows.len() { return false }
    let col: i32 = text[rows[r].0..*cur].iter().map(|&c| wide(c)).sum();
    let (s, e) = rows[to];
    // A row that isn't the last ends before its last character's cell, so the cursor stays on that row.
    let last = to + 1 == rows.len();
    let (mut at, mut used) = (s, 0);
    while at < e && (last || at + 1 < e) && used + wide(text[at]) <= col {
        used += wide(text[at]);
        at += 1;
    }
    *cur = at;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    fn chars(s: &str) -> Vec<char> { s.chars().collect() }
    fn text(t: &[char]) -> String { t.iter().collect() }
    const NONE: KeyModifiers = KeyModifiers::NONE;
    const ALT: KeyModifiers = KeyModifiers::ALT;
    const CTRL: KeyModifiers = KeyModifiers::CONTROL;

    /// Press keys on a line that starts with `at` as the cursor; `|` in the text is where the cursor is.
    fn press(s: &str, keys: &[(KeyCode, KeyModifiers)]) -> (String, usize) {
        let at = s.find('|').unwrap_or(s.len());
        let mut t = chars(&s.replace('|', ""));
        let mut cur = s[..at].chars().count();
        for &(k, m) in keys { edit(&mut t, &mut cur, k, m); }
        (text(&t), cur)
    }

    #[test]
    fn word_keys_move_and_delete_by_word() {
        assert_eq!(press("radio reverb|", &[(Left, ALT)]), ("radio reverb".into(), 6));
        assert_eq!(press("radio| reverb", &[(Right, ALT)]), ("radio reverb".into(), 12));
        assert_eq!(press("radio reverb|", &[(Char('b'), ALT), (Char('b'), ALT)]), ("radio reverb".into(), 0));
        assert_eq!(press("|radio reverb", &[(Char('f'), ALT)]), ("radio reverb".into(), 5));
        assert_eq!(press("radio reverb|", &[(Backspace, ALT)]), ("radio ".into(), 6));
        assert_eq!(press("radio reverb|", &[(Char('w'), CTRL)]), ("radio ".into(), 6));
        assert_eq!(press("|radio reverb", &[(Char('d'), ALT)]), (" reverb".into(), 0));
        assert_eq!(press("radio |reverb", &[(Char('d'), ALT)]), ("radio ".into(), 6));
        // Gaps and marks are skipped, not counted as words.
        assert_eq!(press("@radio, reverb  |", &[(Char('w'), CTRL)]), ("@radio, ".into(), 8));
    }

    #[test]
    fn word_keys_work_on_non_ascii_and_at_both_ends() {
        assert_eq!(press("café ünter|", &[(Left, ALT)]), ("café ünter".into(), 5));
        assert_eq!(press("café| ünter", &[(Right, CTRL)]), ("café ünter".into(), 10));
        assert_eq!(press("日本 語|", &[(Backspace, ALT)]), ("日本 ".into(), 3));
        assert_eq!(press("|", &[(Backspace, ALT), (Char('w'), CTRL), (Left, ALT), (Char('d'), ALT)]), (String::new(), 0));
        assert_eq!(press("x|", &[(Right, ALT), (Right, ALT)]), ("x".into(), 1));
        assert_eq!(press("|x", &[(Left, ALT), (Left, ALT)]), ("x".into(), 0));
    }

    #[test]
    fn emacs_keys_move_and_delete() {
        assert_eq!(press("radio| reverb", &[(Char('a'), CTRL)]), ("radio reverb".into(), 0));
        assert_eq!(press("radio| reverb", &[(Char('e'), CTRL)]), ("radio reverb".into(), 12));
        assert_eq!(press("radio| reverb", &[(Char('u'), CTRL)]), (" reverb".into(), 0));
        assert_eq!(press("radio| reverb", &[(Char('k'), CTRL)]), ("radio".into(), 5));
        assert_eq!(press("radio| reverb", &[(Char('b'), CTRL)]), ("radio reverb".into(), 4));
        assert_eq!(press("radio| reverb", &[(Char('f'), CTRL)]), ("radio reverb".into(), 6));
        assert_eq!(press("radio| reverb", &[(Char('d'), CTRL)]), ("radio reverb".replacen(" ", "", 1), 5));
        assert_eq!(press("radio| reverb", &[(Delete, NONE)]), ("radioreverb".into(), 5));
        assert_eq!(press("radio |reverb", &[(Char('h'), CTRL)]), ("radioreverb".into(), 5));
        assert_eq!(press("radio reverb|", &[(Home, NONE)]), ("radio reverb".into(), 0));
        assert_eq!(press("radio| reverb", &[(End, NONE)]), ("radio reverb".into(), 12));
        // Nothing to delete at either end.
        assert_eq!(press("|radio", &[(Backspace, NONE), (Delete, NONE)]), ("adio".into(), 0));
        assert_eq!(press("radio|", &[(Delete, NONE)]), ("radio".into(), 5));
    }

    #[test]
    fn stray_ctrl_and_option_letters_are_not_typed() {
        for ch in ['x', 'q', 'z', 'j', 'v', 'g'] {
            assert_eq!(press("ab|", &[(Char(ch), CTRL)]), ("ab".into(), 2), "ctrl+{ch}");
            assert_eq!(press("ab|", &[(Char(ch), ALT)]), ("ab".into(), 2), "alt+{ch}");
        }
        assert_eq!(press("ab|", &[(Char('B'), ALT)]), ("ab".into(), 0), "alt+B moves by word");
        // Option-typed characters that arrive as characters are typed.
        assert_eq!(press("ab|", &[(Char('é'), NONE)]), ("abé".into(), 3));
        assert_eq!(press("ab|", &[(Char('•'), ALT)]), ("ab•".into(), 3));
        assert_eq!(press("ab|", &[(Char('ü'), ALT)]), ("abü".into(), 3));
        // Keys that aren't editing come back as false, and the line is left alone.
        let mut t = chars("ab");
        let mut cur = 1;
        assert!(!edit(&mut t, &mut cur, Esc, NONE));
        assert!(!edit(&mut t, &mut cur, Enter, NONE));
        assert_eq!((text(&t), cur), ("ab".into(), 1));
    }

    #[test]
    fn backspace_at_the_start_is_left_to_the_caller() {
        let mut t = chars("ab");
        let mut cur = 0;
        assert!(!edit(&mut t, &mut cur, Backspace, NONE));
        assert!(!edit(&mut t, &mut cur, Backspace, ALT));
        assert_eq!(text(&t), "ab");
    }

    #[test]
    fn ctrl_u_clears_to_the_start_then_is_left_to_the_caller() {
        // cmd+⌫ usually sends this; once there's nothing left to clear, the caller can join the line above.
        let mut t = chars("ab");
        let mut cur = 2;
        assert!(edit(&mut t, &mut cur, Char('u'), CTRL));
        assert_eq!((text(&t), cur), (String::new(), 0));
        assert!(!edit(&mut t, &mut cur, Char('u'), CTRL));
        assert_eq!((text(&t), cur), (String::new(), 0));
    }

    #[test]
    fn rows_break_before_a_char_that_does_not_fit() {
        let t = chars("abcdefghij");
        assert_eq!(rows(&t, 4, 0), vec![(0, 4), (4, 8), (8, 10)]);
        // A wide letter is never split: 日本語 at width 5 is two letters, then one.
        assert_eq!(rows(&chars("日本語"), 5, 0), vec![(0, 2), (2, 3)]);
        // A full last row with the cursor at the end gets a row of its own for the caret.
        assert_eq!(rows(&chars("abcd"), 4, 4), vec![(0, 4), (4, 4)]);
        assert_eq!(rows(&chars("abcd"), 4, 2), vec![(0, 4)]);
        assert_eq!(rows(&chars(""), 4, 0), vec![(0, 0)]);
        assert_eq!(rows(&chars("abc"), 0, 3), vec![(0, 3)]);
        assert_eq!(row_of(&rows(&chars("abcd"), 4, 4), 4), 1);
        assert_eq!(row_of(&rows(&chars("abcdefgh"), 4, 4), 4), 1);
    }

    #[test]
    fn rows_break_at_a_space_even_off_the_exact_width() {
        // Width 8 would cut "reverb" mid-word if it just cut at the width; it breaks at the space
        // before it instead, so "radio " (with its trailing space) is a row of its own.
        let t = chars("radio reverb");
        assert_eq!(rows(&t, 8, 0), vec![(0, 6), (6, 12)]);
    }

    #[test]
    fn up_and_down_keep_the_column_through_wrapped_text() {
        let t = chars("radio reverb tape");
        // Width 6 gives "radio ", "reverb", " tape" as rows 0..=2.
        assert_eq!(rows(&t, 6, 0), vec![(0, 6), (6, 12), (12, 17)]);
        let mut cur = 9; // "reverb" column 3
        assert!(vertical(&t, &mut cur, true, 6));
        assert_eq!(cur, 15, "down lands in the column it was in");
        assert!(!vertical(&t, &mut cur, true, 6), "no row below, so the cursor stays");
        assert_eq!(cur, 15);
        assert!(vertical(&t, &mut cur, false, 6));
        assert_eq!(cur, 9, "back up to column 3");
        assert!(vertical(&t, &mut cur, false, 6));
        assert_eq!(cur, 3, "column 3 of the first row");
        assert!(!vertical(&t, &mut cur, false, 6), "nothing above the first row");
        assert_eq!(cur, 3);
    }

    #[test]
    fn up_and_down_stop_short_of_the_next_row_start() {
        // "abcdefgh" wrapped at 3 is "abc", "def", "gh": down from column 2 must stop before "f".
        let t = chars("abcdefgh");
        let mut cur = 2;
        assert!(vertical(&t, &mut cur, true, 3));
        assert_eq!(cur, 5, "column 2 of the middle row is its last letter");
        let mut cur = 6;
        assert!(vertical(&t, &mut cur, false, 3));
        assert_eq!(cur, 3, "column 0 of the middle row");
    }

    #[test]
    fn up_and_down_count_wide_letters_by_their_width() {
        // 日本 is 4 columns wide and 語 is 2; going down from column 2 lands on 語, from column 1 on 日.
        let t = chars("日本語語");
        let w = 4;
        assert_eq!(rows(&t, w, 0), vec![(0, 2), (2, 4)]);
        let mut cur = 1; // after 日, column 2
        assert!(vertical(&t, &mut cur, true, w));
        assert_eq!(cur, 3, "column 2 of the row below is after 語");
        let mut cur = 0;
        assert!(vertical(&t, &mut cur, true, w));
        assert_eq!(cur, 2);
    }

    #[test]
    fn paste_is_text_and_line_breaks_become_spaces() {
        let mut t = chars("ab");
        let mut cur = 1;
        insert(&mut t, &mut cur, "x y\r\nz\t");
        assert_eq!((text(&t), cur), ("ax y z b".into(), 7));
    }
}
