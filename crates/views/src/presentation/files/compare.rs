//! Mark what differs between two captured texts, within a fixed amount of work.
use super::super::close::escape_native_character;
use crate::en::file::{ALSO_HIDDEN, CHANGED_TEXT, ONLY_HIDDEN, spaces, special_spaces, tabs};
use std::{collections::HashMap, iter, mem, ops::Range};

/// Comparisons and saved positions allowed for lines, and again for words.
const STEPS: usize = 1 << 19;
/// Later changes share the last mark, so styling stays bounded too.
const MARKS: usize = 256;
const SPOKEN_CHANGES: usize = 5;
const SPOKEN_CHARS: usize = 80;
const SPOKEN_RUNS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Disk,
    Draft,
}

/// Token or byte ranges in the disk version and in the draft.
type Change = (Range<usize>, Range<usize>);

/// Byte ranges to mark in each version. Every range is in order, nonempty and
/// on character boundaries of the text it was made from.
#[derive(Default)]
pub struct Comparison {
    disk: Vec<Range<usize>>,
    draft: Vec<Range<usize>>,
    first: Option<(Side, usize)>,
    /// Something differs that looks like something else.
    visible: bool,
    hidden: bool,
}

impl Comparison {
    /// Compare lines first, then words within the lines that changed. Work
    /// beyond the limit marks a larger area instead of missing a change.
    pub fn between(disk: &str, draft: &str) -> Self {
        let mut found = Self::default();
        if disk == draft {
            return found;
        }
        let mut changes = Vec::new();
        let (old, new) = (lines(disk), lines(draft));
        let (old_at, new_at) = (offsets(&old), offsets(&new));
        let (changed_lines, endings) = align(&old, &new, &mut { STEPS });
        found.hidden = endings;
        let mut steps = STEPS;
        for (a, b) in changed_lines {
            let (a, b) = (
                old_at[a.start]..old_at[a.end],
                new_at[b.start]..new_at[b.end],
            );
            let (old, new) = (words(&disk[a.clone()]), words(&draft[b.clone()]));
            let (old_at, new_at) = (offsets(&old), offsets(&new));
            let (changed_words, endings) = align(&old, &new, &mut steps);
            found.hidden |= endings;
            for (x, y) in changed_words {
                let change = (
                    a.start + old_at[x.start]..a.start + old_at[x.end],
                    b.start + new_at[y.start]..b.start + new_at[y.end],
                );
                let (old, new) = (&disk[change.0.clone()], &draft[change.1.clone()]);
                let looks_same = shown(old).eq(shown(new));
                found.visible |= !looks_same;
                found.hidden |= looks_same || !stray(old).eq(stray(new));
                // Added lines show their breaks. One in place of a space does not.
                found.hidden |= is_blank(old) && is_blank(new) && !breaks(old).eq(breaks(new));
                // A mark on the word helps to find a hidden character in it.
                if shown(old).chain(shown(new)).next().is_some() {
                    changes.push(change);
                }
            }
        }
        if changes.len() > MARKS
            && let Some(last) = changes.last().cloned()
        {
            changes.truncate(MARKS);
            let rest = &mut changes[MARKS - 1];
            rest.0.end = last.0.end;
            rest.1.end = last.1.end;
        }
        for (a, b) in changes {
            let (a, b) = (mark(disk, a), mark(draft, b));
            if found.first.is_none() {
                found.first = a
                    .as_ref()
                    .map(|a| (Side::Disk, a.start))
                    .or_else(|| b.as_ref().map(|b| (Side::Draft, b.start)));
            }
            found.disk.extend(a);
            found.draft.extend(b);
        }
        found
    }

    pub fn marks(&self, side: Side) -> &[Range<usize>] {
        match side {
            Side::Disk => &self.disk,
            Side::Draft => &self.draft,
        }
    }

    /// Where the first change is marked. If both versions mark it, this is the
    /// disk version, which is read first.
    pub fn first(&self) -> Option<(Side, usize)> {
        self.first
    }

    /// Say what marks cannot show.
    pub fn note(&self) -> Option<&'static str> {
        self.hidden.then_some(if self.visible {
            ALSO_HIDDEN
        } else {
            ONLY_HIDDEN
        })
    }

    /// The marks in words, for people who cannot see them. `text` is the
    /// version this side was made from.
    pub fn spoken(&self, side: Side, text: &str) -> Option<String> {
        let marks = self.marks(side);
        if marks.is_empty() {
            return None;
        }
        let mut spoken = marks
            .iter()
            .take(SPOKEN_CHANGES)
            .map(|range| excerpt(&text[range.clone()]))
            .collect::<Vec<_>>()
            .join(", ");
        if marks.len() > SPOKEN_CHANGES {
            spoken.push_str(", …");
        }
        Some(format!("{CHANGED_TEXT}: {spoken}"))
    }
}

fn excerpt(text: &str) -> String {
    if is_blank(text) {
        return blank(text);
    }
    let mut chars = text.chars();
    let mut excerpt: String = chars.by_ref().take(SPOKEN_CHARS).collect();
    if chars.next().is_some() {
        excerpt.push('…');
    }
    excerpt
}

/// Speech skips blank text, so count each kind of space in order.
fn blank(text: &str) -> String {
    let mut runs: Vec<(char, usize)> = Vec::new();
    let mut more = false;
    for c in shown(text) {
        let kind = if matches!(c, ' ' | '\t') { c } else { '\u{A0}' };
        let full = runs.len() == SPOKEN_RUNS;
        match runs.last_mut() {
            Some((last, count)) if *last == kind => *count += 1,
            _ if full => {
                more = true;
                break;
            }
            _ => runs.push((kind, 1)),
        }
    }
    let mut parts: Vec<_> = runs
        .into_iter()
        .map(|(kind, count)| match kind {
            ' ' => spaces(count),
            '\t' => tabs(count),
            _ => special_spaces(count),
        })
        .collect();
    if more {
        parts.push("…".into());
    }
    parts.join(" + ")
}

fn hides(c: char) -> bool {
    c != '\t' && escape_native_character(c)
}

fn shown(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|&c| !hides(c))
}

/// Nothing but spaces and hidden characters.
fn is_blank(text: &str) -> bool {
    shown(text).all(char::is_whitespace)
}

fn breaks(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter(|c| matches!(c, '\r' | '\n'))
}

/// Hidden characters to report beside a visible change. Line breaks belong to
/// added lines, and joiners and variation selectors shape emoji and scripts.
fn stray(text: &str) -> impl Iterator<Item = char> {
    let mut previous = ' ';
    let found = text.char_indices().filter(move |&(at, c)| {
        let before = mem::replace(&mut previous, c);
        let shapes = matches!(
            c,
            '\u{200C}'..='\u{200D}'
                | '\u{FE00}'..='\u{FE0F}'
                | '\u{E0020}'..='\u{E007F}'
                | '\u{E0100}'..='\u{E01EF}'
        );
        let keycap = c == '\u{FE0F}'
            && matches!(before, '0'..='9' | '#' | '*')
            && text[at + c.len_utf8()..].starts_with('\u{20E3}');
        let expected = keycap || shapes && !before.is_ascii();
        hides(c) && !matches!(c, '\r' | '\n') && !expected
    });
    found.map(|(_, c)| c)
}

/// Hidden characters alone, and line breaks at either end, have nothing to paint.
fn mark(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    const BREAKS: [char; 2] = ['\r', '\n'];
    let changed = text[range.clone()].trim_end_matches(BREAKS);
    let end = range.start + changed.len();
    let start = end - changed.trim_start_matches(BREAKS).len();
    shown(&text[start..end]).next()?;
    Some(start..end)
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// Words, runs of spaces and single punctuation marks. Combining marks, joiners
/// and other non-ASCII text stay with what they follow, so a mark does not
/// divide a visible character. Scripts without spaces split by character.
fn words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (at, c) in text.char_indices() {
        if previous.is_some_and(|previous| !continues(previous, c)) {
            words.push(&text[start..at]);
            start = at;
        }
        previous = Some(c);
    }
    if start < text.len() {
        words.push(&text[start..]);
    }
    words
}

fn continues(previous: char, c: char) -> bool {
    match (previous, c) {
        ('\r', '\n') | ('\u{200D}', _) => true,
        ('\r' | '\n', _) | (_, '\r' | '\n') => false,
        _ if previous.is_whitespace() || c.is_whitespace() => {
            previous.is_whitespace() && c.is_whitespace()
        }
        _ if c.is_ascii() => {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            word(c) && (word(previous) || !previous.is_ascii() && !stands_alone(previous))
        }
        _ => !stands_alone(c),
    }
}

/// Dashes, quotes and CJK text, without the marks that combine with it.
fn stands_alone(c: char) -> bool {
    matches!(
        c,
        '\u{2010}'..='\u{2027}'
            | '\u{2030}'..='\u{205E}'
            | '\u{2E80}'..='\u{3029}'
            | '\u{3030}'..='\u{3098}'
            | '\u{309B}'..='\u{A4CF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF01}'..='\u{FF9D}'
            | '\u{20000}'..='\u{3FFFF}'
    )
}

/// The start of each token, then the end of the text.
fn offsets(tokens: &[&str]) -> Vec<usize> {
    iter::once(0)
        .chain(tokens.iter().scan(0, |at, token| {
            *at += token.len();
            Some(*at)
        }))
        .collect()
}

/// Changed token ranges, and whether any matched line ends differently. Changes
/// with only blank space between them become one.
fn align(old: &[&str], new: &[&str], steps: &mut usize) -> (Vec<Change>, bool) {
    let mut seen = HashMap::new();
    let old_ids = identify(old, &mut seen);
    let new_ids = identify(new, &mut seen);
    let mut joined: Vec<Change> = Vec::new();
    let mut endings = false;
    let (mut a, mut b) = (0, 0);
    for (x, y) in changes(&old_ids, &new_ids, steps) {
        let same = &old[a..x.start];
        endings |= same != &new[b..y.start];
        (a, b) = (x.end, y.end);
        match joined.last_mut() {
            Some(last) if same.iter().all(|token| token.trim().is_empty()) => {
                last.0.end = x.end;
                last.1.end = y.end;
            }
            _ => joined.push((x, y)),
        }
    }
    endings |= old[a..] != new[b..];
    (joined, endings)
}

/// Tokens that differ only in the kind of line ending share a number.
fn identify<'a>(tokens: &[&'a str], seen: &mut HashMap<&'a str, usize>) -> Vec<usize> {
    tokens
        .iter()
        .map(|&token| {
            let content = token
                .strip_suffix("\r\n")
                .or_else(|| token.strip_suffix('\n'))
                .unwrap_or(token);
            let next = seen.len();
            *seen.entry(content).or_insert(next)
        })
        .collect()
}

fn changes(old: &[usize], new: &[usize], steps: &mut usize) -> Vec<Change> {
    let lead = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (a, b) = (&old[lead..], &new[lead..]);
    let tail = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (&a[..a.len() - tail], &b[..b.len() - tail]);
    if a.is_empty() && b.is_empty() {
        return Vec::new();
    }
    let within = |range: Range<usize>| lead + range.start..lead + range.end;
    let edits = if a.is_empty() || b.is_empty() {
        None
    } else {
        shortest(a, b, steps)
    };
    edits
        .unwrap_or_else(|| vec![(0..a.len(), 0..b.len())])
        .into_iter()
        .map(|(a, b)| (within(a), within(b)))
        .collect()
}

/// Myers' shortest edit script, one token per edit. Row `d` holds how far `old`
/// is read after `d` edits. Its entry `i` has made `i` removals more than it has
/// left, so the place in `new` follows from both.
fn shortest(old: &[usize], new: &[usize], steps: &mut usize) -> Option<Vec<Change>> {
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for distance in 0..=old.len() + new.len() {
        let mut row = Vec::with_capacity(distance + 1);
        for i in 0..=distance {
            let start = match rows.last() {
                None => 0,
                Some(before) if inserts(before, i) => before[i],
                Some(before) => before[i - 1] + 1,
            };
            let mut x = start;
            let mut y = x + distance - 2 * i;
            while x < old.len() && y < new.len() && old[x] == new[y] {
                x += 1;
                y += 1;
            }
            *steps = steps.checked_sub(1 + x - start)?;
            if x == old.len() && y == new.len() {
                return Some(retrace(&rows, i));
            }
            row.push(x);
        }
        rows.push(row);
    }
    None
}

fn inserts(before: &[usize], i: usize) -> bool {
    i == 0 || i < before.len() && before[i - 1] < before[i]
}

fn retrace(rows: &[Vec<usize>], mut i: usize) -> Vec<Change> {
    let mut edits = Vec::with_capacity(rows.len());
    for (distance, row) in rows.iter().enumerate().rev() {
        let inserted = inserts(row, i);
        if !inserted {
            i -= 1;
        }
        let x = row[i];
        let y = x + distance - 2 * i;
        edits.push(if inserted {
            (x..x, y..y + 1)
        } else {
            (x..x + 1, y..y)
        });
    }
    edits.reverse();
    edits
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked<'a>(disk: &'a str, draft: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
        let found = Comparison::between(disk, draft);
        let text = |side, text: &'a str| {
            found
                .marks(side)
                .iter()
                .map(|range| &text[range.clone()])
                .collect()
        };
        (text(Side::Disk, disk), text(Side::Draft, draft))
    }

    #[test]
    fn marks_the_changed_words_and_nothing_else() {
        assert_eq!(
            marked(
                "Same start.\nTwelve gulls by the west pier at dawn.\nSame end.\n",
                "Same start.\nFifteen gulls by the east pier at noon.\nSame end.\n",
            ),
            (
                vec!["Twelve", "west", "dawn"],
                vec!["Fifteen", "east", "noon"]
            ),
        );
        assert_eq!(
            marked("One.\nThree.\n", "One.\nTwo words.\nThree.\n"),
            (vec![], vec!["Two words."]),
        );
        assert_eq!(marked("", "New"), (vec![], vec!["New"]));
        assert_eq!(marked("same", "same"), (vec![], vec![]));
    }

    #[test]
    fn the_first_change_is_where_it_can_be_seen() {
        let first = |disk, draft| Comparison::between(disk, draft).first();
        assert_eq!(first("a west b", "a east b"), Some((Side::Disk, 2)));
        assert_eq!(
            first("one\ntwo\n", "one\nnew\ntwo\n"),
            Some((Side::Draft, 4))
        );
        assert_eq!(first("one\r\ntwo", "one\ntoo"), Some((Side::Disk, 5)));
        assert_eq!(first("one\r\n", "one\n"), None);
        assert_eq!(first("same", "same"), None);
    }

    #[test]
    fn distant_changes_keep_the_text_between_them_unmarked() {
        let middle = "An unchanged line.\n".repeat(2_000);
        assert_eq!(
            marked(
                &format!("a first\n{middle}a last\n"),
                &format!("b first\n{middle}b last\n"),
            ),
            (vec!["a", "a"], vec!["b", "b"]),
        );
    }

    #[test]
    fn marks_keep_visible_characters_whole() {
        assert_eq!(
            marked("cafe\u{301} open", "cafe\u{300} open"),
            (vec!["cafe\u{301}"], vec!["cafe\u{300}"]),
        );
        assert_eq!(marked("by 👩‍🚀 now", "by 👩‍🔬 now"), (vec!["👩‍🚀"], vec!["👩‍🔬"]),);
        assert_eq!(marked("明日は東へ", "明日は西へ"), (vec!["東"], vec!["西"]));
        assert_eq!(
            marked("か\u{3099}", "か\u{309A}"),
            (vec!["か\u{3099}"], vec!["か\u{309A}"]),
        );
    }

    #[test]
    fn line_endings_are_reported_without_marking_every_line() {
        let only = Comparison::between("one\r\ntwo\r\n", "one\ntwo\n");
        assert!(only.marks(Side::Disk).is_empty() && only.marks(Side::Draft).is_empty());
        assert_eq!(only.note(), Some(ONLY_HIDDEN));

        let also = Comparison::between("one\r\ntwo\r\n", "one\ntoo\n");
        assert_eq!(also.marks(Side::Disk), std::slice::from_ref(&(5..8)));
        assert_eq!(also.marks(Side::Draft), std::slice::from_ref(&(4..7)));
        assert_eq!(also.note(), Some(ALSO_HIDDEN));

        for draft in ["one\n\ntwo", "one\ntwo\n"] {
            assert_eq!(
                Comparison::between("one\ntwo", draft).note(),
                Some(ONLY_HIDDEN)
            );
        }
        assert_eq!(Comparison::between("a b", "a c").note(), None);
        assert_eq!(marked("a b", "a\tb"), (vec![" "], vec!["\t"]));
    }

    #[test]
    fn hidden_characters_in_words_are_marked_and_explained() {
        for (disk, draft) in [
            ("\u{FEFF}Hello world", "Hello world"),
            ("to pay\u{200B}pal now", "to paypal now"),
        ] {
            let found = Comparison::between(disk, draft);
            assert_eq!(found.note(), Some(ONLY_HIDDEN));
            assert_eq!(found.marks(Side::Disk).len(), 1);
            assert_eq!(found.marks(Side::Draft).len(), 1);
        }
        assert_eq!(
            Comparison::between("\u{FEFF}# Title", "# Title").note(),
            Some(ONLY_HIDDEN)
        );
    }

    #[test]
    fn hidden_characters_are_reported_beside_visible_changes() {
        for (disk, draft) in [
            ("\u{FEFF}Hello west", "Hello east"),
            ("\u{FEFF}Hello", "Howdy"),
            ("open", "open pay\u{200B}pal"),
        ] {
            assert_eq!(Comparison::between(disk, draft).note(), Some(ALSO_HIDDEN));
        }
        // These shape what is seen, and an added line brings its own break.
        for (disk, draft) in [
            ("by 👩‍🚀", "by cat"),
            ("سلام", "می\u{200C}روم"),
            ("one\n", "one\ntwo\n"),
            ("step", "step 1\u{FE0F}\u{20E3}"),
            ("press #", "press #\u{FE0F}\u{20E3}"),
        ] {
            assert_eq!(Comparison::between(disk, draft).note(), None);
        }
    }

    #[test]
    fn a_side_with_only_hidden_text_is_neither_marked_nor_spoken() {
        let (disk, draft) = ("a \u{200B} b", "a x b");
        let found = Comparison::between(disk, draft);
        assert_eq!(marked(disk, draft), (vec![], vec!["x"]));
        assert_eq!(found.first(), Some((Side::Draft, 2)));
        assert_eq!(found.spoken(Side::Disk, disk), None);
        assert_eq!(found.note(), Some(ALSO_HIDDEN));
        // Spaces beside a hidden character are still counted.
        assert_eq!(excerpt(" \u{200B} "), spaces(2));
    }

    #[test]
    fn a_line_break_in_place_of_a_space_is_reported() {
        for (disk, draft) in [("one two", "one\ntwo"), ("one\r\ntwo", "one two")] {
            assert_eq!(Comparison::between(disk, draft).note(), Some(ALSO_HIDDEN));
        }
        assert_eq!(Comparison::between("one two", "one  two").note(), None);
    }

    #[test]
    fn changed_spaces_are_counted_in_speech() {
        let spoken = |disk, draft| {
            let found = Comparison::between(disk, draft);
            [(Side::Disk, disk), (Side::Draft, draft)]
                .map(|(side, text)| found.spoken(side, text).expect("changed spaces"))
        };
        let say = |text: String| format!("{CHANGED_TEXT}: {text}");
        assert_eq!(spoken("a b", "a  b"), [say(spaces(1)), say(spaces(2))]);
        assert_eq!(
            spoken("a\tb", "a\u{A0}b"),
            [say(tabs(1)), say(special_spaces(1))]
        );
        let mixed = format!("{} + {}", spaces(2), tabs(1));
        assert_eq!(spoken("a b", "a  \tb")[1], say(mixed));
        let long = format!("a{}b", " \t".repeat(50));
        assert!(spoken("a b", &long)[1].ends_with(" + …"));
    }

    #[test]
    fn work_past_the_limit_marks_the_whole_changed_area() {
        let text = |word: &str| {
            let mut text = "same ".to_owned();
            for i in 0..12_000 {
                text.push_str(&format!("{word}{i} "));
            }
            text + "end"
        };
        let (disk, draft) = (text("a"), text("b"));
        let found = Comparison::between(&disk, &draft);
        assert_eq!(found.marks(Side::Disk).len(), 1);
        let range = found.marks(Side::Disk)[0].clone();
        assert_eq!(range.start, "same ".len());
        assert!(disk[range].ends_with("a11999"));
    }

    #[test]
    fn many_changes_share_the_last_mark() {
        let text = |word: &str| format!("{word} stays\n").repeat(MARKS + 40);
        let (disk, draft) = (text("old"), text("new"));
        let found = Comparison::between(&disk, &draft);
        for (side, text) in [(Side::Disk, &disk), (Side::Draft, &draft)] {
            let marks = found.marks(side);
            assert!(!marks.is_empty() && marks.len() <= MARKS);
            assert!(marks.windows(2).all(|pair| pair[0].end <= pair[1].start));
            let last = text.rfind(&text[..3]).expect("last change");
            assert!(marks.last().expect("mark").contains(&last));
        }
    }

    #[test]
    fn spoken_changes_are_named_and_bounded() {
        let draft = format!("east {}", "x".repeat(400));
        let found = Comparison::between("west", &draft);
        assert_eq!(
            found.spoken(Side::Disk, "west").as_deref(),
            Some("Changed text: west")
        );
        let spoken = found.spoken(Side::Draft, &draft).expect("changes");
        assert!(spoken.starts_with("Changed text: east "));
        assert!(spoken.ends_with('…') && spoken.chars().count() < 120);
        assert_eq!(
            Comparison::between("a", "a b").spoken(Side::Disk, "a"),
            None
        );
    }
}
