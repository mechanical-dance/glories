//! Web and mail (hyper)links in plain text and in Markdown `[text](address)`.
//!
//! Only `http://`, `https://` and `mailto:` are ever handed back; anything else is left as plain
//! text. A Markdown link shows only its label; a bare address shows itself, trimmed of whatever
//! punctuation was only there to end the sentence.

use std::ops::Range;

/// A link found in a slice of characters. `show` is what to colour and open: a Markdown link's
/// label, or a bare address's own text. `whole` is everything the link uses up, brackets and
/// address included, so the caller knows what else there is to draw around it.
pub struct Found {
    pub whole: Range<usize>,
    pub show: Range<usize>,
    pub url: String,
}

const SCHEMES: [&str; 3] = ["http://", "https://", "mailto:"];

/// Keep only `http`, `https` and `mailto`, with control characters stripped from the address.
fn safe(url: &str) -> Option<String> {
    let url: String = url.chars().filter(|c| !c.is_control()).collect();
    let low = url.to_ascii_lowercase();
    SCHEMES.iter().any(|s| low.starts_with(s)).then_some(url)
}

/// How far a bare address reaches from its first character: up to whitespace, then trimmed of
/// trailing punctuation and of a closing bracket or parenthesis that never opened within it.
fn bare_len(rest: &[char]) -> usize {
    let mut end = rest.iter().position(|c| c.is_whitespace()).unwrap_or(rest.len());
    loop {
        match end.checked_sub(1).and_then(|i| rest.get(i)) {
            Some('.' | ',' | ';' | ':' | '!' | '?' | '\'' | '"' | '*' | '_') => end -= 1,
            Some(')') if !rest[..end - 1].contains(&'(') => end -= 1,
            Some(']') if !rest[..end - 1].contains(&'[') => end -= 1,
            _ => break,
        }
    }
    end
}

/// Find every link in `c`, left to right.
pub fn find(c: &[char]) -> Vec<Found> {
    let n = c.len();
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        // Markdown: `[label](address)`.
        if c[i] == '[' {
            if let Some(close) = (i + 1..n).find(|&j| c[j] == ']')
                && c.get(close + 1) == Some(&'(')
                && let Some(end) = (close + 2..n).find(|&j| c[j] == ')')
            {
                let url: String = c[close + 2..end].iter().collect();
                if let Some(url) = safe(&url) {
                    out.push(Found { whole: i..end + 1, show: i + 1..close, url });
                    i = end + 1;
                    continue;
                }
            }
        }
        // A bare address, not glued to whatever came before it.
        let loose = i == 0 || !(c[i - 1].is_alphanumeric() || c[i - 1] == '/');
        if loose && let Some(&scheme) = SCHEMES.iter().find(|s| c[i..].iter().take(8).collect::<String>().to_ascii_lowercase().starts_with(**s)) {
            let len = bare_len(&c[i..]);
            if len > scheme.len() {
                let url: String = c[i..i + len].iter().collect();
                if let Some(url) = safe(&url) {
                    out.push(Found { whole: i..i + len, show: i..i + len, url });
                    i += len;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Row-major runs of the same non-zero id, as (row, start column, end column, id). A run that
/// reaches the end of one row and starts again at the beginning of the next keeps whatever id
/// `id_at` gives it there; same id in, same link out, however many rows it spans.
pub fn runs(w: i32, h: i32, id_at: impl Fn(i32, i32) -> u8) -> Vec<(i32, i32, i32, u8)> {
    let mut out = vec![];
    for y in 0..h {
        let mut run: Option<(i32, u8)> = None;
        for x in 0..=w {
            let id = if x < w { id_at(x, y) } else { 0 };
            match run {
                Some((_, rid)) if rid == id => {}
                Some((start, rid)) => {
                    out.push((y, start, x, rid));
                    run = (id != 0).then_some((x, id));
                }
                None if id != 0 => run = Some((x, id)),
                None => {}
            }
        }
    }
    out
}

/// OSC 8: wraps whatever is printed between `open` and `close` in a (hyper)link to `href`. `id`
/// groups several sequences (a link split over rows) into the one link a terminal shows.
pub fn open(id: u8, href: &str) -> String { format!("\x1b]8;id={id};{href}\x1b\\") }
pub fn close() -> &'static str { "\x1b]8;;\x1b\\" }

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Vec<(String, String)> {
        let c: Vec<char> = s.chars().collect();
        find(&c).into_iter().map(|f| (c[f.show].iter().collect(), f.url)).collect()
    }

    #[test]
    fn bare_url() {
        assert_eq!(at("see https://example.com for more"), [("https://example.com".into(), "https://example.com".into())]);
    }

    #[test]
    fn trailing_punctuation_is_not_part_of_the_link() {
        assert_eq!(at("see https://example.com, it helps."), [("https://example.com".into(), "https://example.com".into())]);
        assert_eq!(at("ends here: https://example.com/page!"), [("https://example.com/page".into(), "https://example.com/page".into())]);
    }

    #[test]
    fn an_unmatched_closing_bracket_is_trimmed_a_matched_one_is_kept() {
        assert_eq!(at("(https://example.com)"), [("https://example.com".into(), "https://example.com".into())]);
        assert_eq!(at("see https://en.wikipedia.org/wiki/Foo_(bar)"), [("https://en.wikipedia.org/wiki/Foo_(bar)".into(), "https://en.wikipedia.org/wiki/Foo_(bar)".into())]);
        assert_eq!(at("[odd] https://example.com/x]"), [("https://example.com/x".into(), "https://example.com/x".into())]);
    }

    #[test]
    fn markdown_link_shows_only_its_label() {
        assert_eq!(at("read [the docs](https://example.com) first"), [("the docs".into(), "https://example.com".into())]);
    }

    #[test]
    fn markdown_label_can_have_spaces_and_the_rest_reads_normally() {
        let s = "before [two words](https://example.com/a) after";
        let c: Vec<char> = s.chars().collect();
        let found = find(&c);
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!(c[f.whole.clone()].iter().collect::<String>(), "[two words](https://example.com/a)");
        assert_eq!(c[f.show.clone()].iter().collect::<String>(), "two words");
    }

    #[test]
    fn mailto_is_allowed() {
        assert_eq!(at("write to mailto:a@b.com now"), [("mailto:a@b.com".into(), "mailto:a@b.com".into())]);
    }

    #[test]
    fn unsafe_schemes_are_never_emitted() {
        assert_eq!(at("run ftp://example.com/x now"), []);
        assert_eq!(at("click [here](javascript:alert(1)) please"), []);
        assert_eq!(at("local file:///etc/passwd"), []);
    }

    #[test]
    fn control_characters_are_stripped_from_the_address() {
        let s = "go https://example.com/\u{7}x now";
        let c: Vec<char> = s.chars().collect();
        let found = find(&c);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].url, "https://example.com/x");
    }

    #[test]
    fn several_links_in_one_line() {
        assert_eq!(
            at("https://a.com and [b](https://b.com)"),
            [("https://a.com".into(), "https://a.com".into()), ("b".into(), "https://b.com".into())]
        );
    }

    #[test]
    fn runs_finds_each_row_major_span() {
        // Two separate links (ids 1 and 2) on the first row, nothing on the second.
        let grid = [[0, 1, 1, 0, 2, 2], [0, 0, 0, 0, 0, 0]];
        let found = runs(6, 2, |x, y| grid[y as usize][x as usize]);
        assert_eq!(found, [(0, 1, 3, 1), (0, 4, 6, 2)]);
    }

    #[test]
    fn runs_keeps_one_id_across_rows() {
        // A link that wraps: id 1 ends row 0, picks up again at the start of row 1.
        let grid = [[0, 0, 1], [1, 1, 0]];
        let found = runs(3, 2, |x, y| grid[y as usize][x as usize]);
        assert_eq!(found, [(0, 2, 3, 1), (1, 0, 2, 1)]);
    }

    #[test]
    fn osc8_wraps_with_a_grouping_id() {
        assert_eq!(open(3, "https://example.com"), "\x1b]8;id=3;https://example.com\x1b\\");
        assert_eq!(close(), "\x1b]8;;\x1b\\");
    }
}
