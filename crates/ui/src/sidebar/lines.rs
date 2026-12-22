//! The lines of a folder's name. GPUI wraps shaped glyphs from left to right,
//! which puts the end of a right-to-left name first. This divides the name in
//! reading order and leaves only the order within a line to shaping.
use gpui::{
    Div, IndentAdjustment, LineFragment, Pixels, SharedString, TextRun, WindowTextSystem, div,
    prelude::*, px,
};
use std::ops::Range;

/// How much wider than its shaped line the separate characters can be. Joined
/// letters and combining marks take less room together.
const WIDEST: f32 = 4.;
/// Enough halvings to find a break to within half a pixel.
const TRIES: usize = 12;

/// Divide a name into the lines to paint, shaped with the same fonts. A break
/// comes between words if it can, and never inside a character.
pub(super) fn wrap(
    text: &WindowTextSystem,
    name: &str,
    size: f32,
    run: &TextRun,
    width: f32,
) -> Vec<SharedString> {
    let mut wrapper = text.line_wrapper(run.font.clone(), px(size));
    divide(
        name,
        width,
        |rest, room| {
            let fragments = [LineFragment::text(rest)];
            let mut breaks = wrapper.wrap_line(&fragments, px(room), IndentAdjustment::NoIndent);
            breaks.next().map_or(rest.len(), |found| found.ix)
        },
        |line| {
            let run = TextRun {
                len: line.len(),
                ..run.clone()
            };
            let shaped = text.shape_line(line.clone(), px(size), &[run], None);
            shaped.width().into()
        },
    )
}

/// Stack these lines, each this tall. They have no accessible names, so an
/// element around them gives the whole one.
pub(super) fn stack(lines: Vec<SharedString>, height: Pixels) -> Div {
    div().whitespace_nowrap().line_height(height).children(
        lines
            .into_iter()
            .map(|line| div().h(height).child(gpui::Text::new_inaccessible(line))),
    )
}

/// `first_break` finds the first break for a given room from the widths of
/// separate characters. Each line takes the last such break that `measure`
/// confirms, or one character if none fits.
fn divide(
    name: &str,
    width: f32,
    mut first_break: impl FnMut(&str, f32) -> usize,
    mut measure: impl FnMut(&SharedString) -> f32,
) -> Vec<SharedString> {
    let reading = Reading::new(name);
    let painted = |line| painted(name, reading.as_ref(), line);
    let mut lines = Vec::new();
    let mut start = 0;
    loop {
        let rest = &name[start..];
        let mut end = first_break(rest, 0.);
        let mut over = usize::MAX;
        let (mut low, mut high) = (0., width * WIDEST);
        let mut room = width;
        for _ in 0..TRIES {
            if end == rest.len() {
                break;
            }
            let next = first_break(rest, room);
            let fits =
                next <= end || next < over && measure(&painted(start..start + next)) <= width;
            if fits {
                end = end.max(next);
                low = room;
            } else {
                over = over.min(next);
                high = room;
            }
            room = f32::midpoint(low, high);
        }
        if let Some(reading) = &reading {
            end = reading.settle(start, start + end) - start;
        }
        lines.push(painted(start..start + end));
        start += end;
        if start >= name.len() {
            return lines;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

/// What a character does to the direction of the text around it. These follow
/// the Unicode Bidirectional Algorithm, for the characters names commonly have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Left,
    Right,
    /// Right to left, and digits after it order their signs that way too.
    Arabic,
    /// A digit, which takes its direction from the letters before it.
    Digit,
    ArabicDigit,
    /// A sign that belongs to the digits beside it, such as # and %.
    Sign,
    Neutral,
}

impl Class {
    fn of(character: char) -> Self {
        match character {
            '0'..='9' | '\u{6f0}'..='\u{6f9}' | '\u{ff10}'..='\u{ff19}' => Self::Digit,
            '\u{660}'..='\u{669}' | '\u{66b}' | '\u{66c}' => Self::ArabicDigit,
            '#'
            | '$'
            | '%'
            | '\u{a2}'..='\u{a5}'
            | '\u{b0}'
            | '\u{b1}'
            | '\u{66a}'
            | '\u{2030}'..='\u{2034}'
            | '\u{20a0}'..='\u{20cf}' => Self::Sign,
            _ if !character.is_alphabetic() => Self::Neutral,
            '\u{600}'..='\u{7bf}'
            | '\u{860}'..='\u{8ff}'
            | '\u{fb50}'..='\u{fdff}'
            | '\u{fe70}'..='\u{feff}'
            | '\u{10d00}'..='\u{10d3f}'
            | '\u{1ec70}'..='\u{1ecbf}'
            | '\u{1ed00}'..='\u{1ed4f}'
            | '\u{1ee00}'..='\u{1eeff}' => Self::Arabic,
            '\u{590}'..='\u{85f}'
            | '\u{fb1d}'..='\u{fb4f}'
            | '\u{10800}'..='\u{10fff}'
            | '\u{1e800}'..='\u{1efff}' => Self::Right,
            _ => Self::Left,
        }
    }

    /// The direction of a letter. Nothing else sets one on its own.
    fn side(self) -> Option<Side> {
        match self {
            Self::Left => Some(Side::Left),
            Self::Right | Self::Arabic => Some(Side::Right),
            _ => None,
        }
    }
}

impl Side {
    fn class(self) -> Class {
        match self {
            Self::Left => Class::Left,
            Self::Right => Class::Right,
        }
    }
}

/// An invisible character that acts as a letter of this class.
fn mark(letter: Class) -> char {
    match letter {
        Class::Arabic => '\u{61c}',
        Class::Right => '\u{200f}',
        _ => '\u{200e}',
    }
}

struct Character {
    at: usize,
    character: char,
    class: Class,
    /// The direction it gives to neutral characters beside it.
    side: Option<Side>,
    /// The other bracket of a pair.
    pair: Option<usize>,
}

/// How a whole name reads, if any of it reads from right to left.
struct Reading {
    base: Side,
    characters: Vec<Character>,
}

impl Reading {
    fn new(name: &str) -> Option<Self> {
        let mut characters: Vec<_> = name
            .char_indices()
            .map(|(at, character)| Character {
                at,
                character,
                class: Class::of(character),
                side: None,
                pair: None,
            })
            .collect();
        let right =
            |c: &Character| matches!(c.class, Class::Right | Class::Arabic | Class::ArabicDigit);
        if !characters.iter().any(right) {
            return None;
        }
        let base = characters.iter().find_map(|c| c.class.side());
        let base = base.unwrap_or(Side::Left);
        let mut letters = base;
        let mut open: Vec<(usize, char)> = Vec::new();
        for at in 0..characters.len() {
            let Character {
                character, class, ..
            } = characters[at];
            if let Some(side) = class.side() {
                letters = side;
            }
            characters[at].side = match class {
                Class::Digit => Some(letters),
                Class::ArabicDigit => Some(Side::Right),
                _ => class.side(),
            };
            let closing = match character {
                '(' => ')',
                '[' => ']',
                '{' => '}',
                _ => {
                    let first = open.iter().rposition(|(_, closing)| *closing == character);
                    if let Some(first) = first {
                        let (start, _) = open[first];
                        open.truncate(first);
                        characters[start].pair = Some(at);
                        characters[at].pair = Some(start);
                    }
                    continue;
                }
            };
            open.push((at, closing));
        }
        let mut reading = Self { base, characters };
        reading.join_brackets();
        Some(reading)
    }

    /// Both brackets of a pair take one direction. It is the name's own if
    /// anything between them has that, and otherwise that of the text before.
    fn join_brackets(&mut self) {
        for start in 0..self.characters.len() {
            let Some(end) = self.characters[start].pair.filter(|end| *end > start) else {
                continue;
            };
            let inside = self.characters[start + 1..end].iter();
            let mut inside = inside.filter(|c| c.pair.is_none()).filter_map(|c| c.side);
            let Some(first) = inside.next() else {
                continue;
            };
            let side = if first == self.base || inside.any(|side| side == self.base) {
                self.base
            } else {
                self.before(start)
            };
            self.characters[start].side = Some(side);
            self.characters[end].side = Some(side);
        }
    }

    /// The direction that neutral text after the characters up to here meets.
    fn before(&self, end: usize) -> Side {
        let side = self.characters[..end].iter().rev().find_map(|c| c.side);
        side.unwrap_or(self.base)
    }

    fn index(&self, byte: usize) -> usize {
        self.characters.partition_point(|c| c.at < byte)
    }

    /// Whether a sign or separator belongs to a number across this break. At the
    /// edge of a line it would lose that number and could move to the other end.
    fn divides_number(&self, at: usize) -> bool {
        let class = |at: Option<usize>| at.and_then(|at| self.characters.get(at)).map(|c| c.class);
        let digit = |at| class(at) == Some(Class::Digit);
        let separator = |at: Option<usize>| {
            let character = at.and_then(|at| self.characters.get(at));
            character.is_some_and(|c| matches!(c.character, '-' | '+' | '.' | ',' | ':' | '/'))
        };
        let sign = |at| class(at) == Some(Class::Sign);
        let (before, after) = (at.checked_sub(1), Some(at));
        digit(before) && (sign(after) || separator(after) && digit(Some(at + 1)))
            || digit(after) && (sign(before) || separator(before) && digit(at.checked_sub(2)))
    }

    /// Move a break that would leave part of a number at the edge of a line back
    /// between two digits or to the number's start. Without a place nearby it
    /// stays, so a line always keeps some of the name.
    fn settle(&self, start: usize, end: usize) -> usize {
        const NEAR: usize = 4;
        let (first, last) = (self.index(start), self.index(end));
        let near = last.saturating_sub(NEAR).max(first + 1);
        let place = (near..=last).rev().find(|at| !self.divides_number(*at));
        match place.and_then(|at| self.characters.get(at)) {
            Some(character) => character.at,
            None => end,
        }
    }

    /// Part of the name, with marks wherever the rest of the name decided a
    /// direction that this part would not have alone.
    fn part(&self, line: Range<usize>) -> String {
        let (start, end) = (self.index(line.start), self.index(line.end));
        let shown = &self.characters[start..end];
        let mut marked = String::with_capacity(line.len() + 16);

        // The last letter that this line's digits follow, in the whole name and
        // in the text so far.
        let letters = self.characters[..start].iter().rev();
        let mut letter = letters
            .map(|c| c.class)
            .find(|class| class.side().is_some())
            .unwrap_or(self.base.class());
        let mut seen = self.before(start).class();
        // A letter at the start replaces whatever came before it.
        let letter_first = shown.first().is_some_and(|c| c.class.side().is_some());
        if !letter_first && seen != self.base.class() {
            marked.push(mark(seen));
        }
        for (at, c) in shown.iter().enumerate() {
            if c.class.side().is_some() {
                letter = c.class;
                seen = letter;
            }
            // Signs join their digits, except after Arabic.
            let digits = match c.class {
                Class::Digit => true,
                Class::Sign if letter != Class::Arabic => {
                    let mut rest = shown[at..].iter().map(|c| c.class);
                    rest.find(|class| *class != Class::Sign) == Some(Class::Digit)
                }
                _ => false,
            };
            if digits && seen != letter {
                marked.push(mark(letter));
                seen = letter;
            }
            let split = c.pair.is_some_and(|pair| !(start..end).contains(&pair));
            if let Some(side) = c.side.filter(|_| split) {
                seen = side.class();
                marked.extend([mark(seen), c.character, mark(seen)]);
            } else {
                marked.push(c.character);
            }
        }
        // Neutral text at the end leads to what the next line starts with.
        let next = self.characters[end..].iter().find_map(|c| c.side);
        let next = next.filter(|next| *next != self.base);
        let neutral = shown
            .last()
            .is_some_and(|c| matches!(c.class, Class::Neutral | Class::Sign));
        if let Some(next) = next.filter(|_| neutral) {
            marked.push(mark(next.class()));
        }

        let first = marked.chars().find_map(|character| match character {
            '\u{200e}' => Some(Side::Left),
            '\u{200f}' => Some(Side::Right),
            // This turns a line around too. Where that is the name's direction,
            // do not rely on it alone.
            '\u{61c}' if self.base == Side::Left => Some(Side::Right),
            _ => Class::of(character).side(),
        });
        if first != Some(self.base) {
            marked.insert(0, mark(self.base.class()));
        }
        marked
    }
}

/// The text to paint for one line, without the spaces it breaks after. Shaping
/// sees only this line, so `reading` keeps the order it has in the whole name.
fn painted(name: &str, reading: Option<&Reading>, line: Range<usize>) -> SharedString {
    if line == (0..name.len()) {
        return name.to_owned().into();
    }
    let mut text = &name[line.clone()];
    if line.end < name.len() {
        text = text.trim_end_matches(' ');
    }
    match reading {
        Some(reading) => reading.part(line.start..line.start + text.len()).into(),
        None => text.to_owned().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{NoopTextSystem, TextSystem};
    use std::sync::Arc;

    const MARKS: [char; 3] = ['\u{200e}', '\u{200f}', '\u{61c}'];

    /// Every character here is 6 px wide, and an emoji twice that.
    fn lines(name: &str, width: f32) -> Vec<String> {
        let fonts = Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new())));
        let text = WindowTextSystem::new(fonts);
        let run = gpui::TextStyle::default().to_run(name.len());
        let lines = wrap(&text, name, 10., &run, width);
        lines.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_right_to_left_name_starts_on_its_first_line() {
        let words = "ראשון שני שלישי רביעי אחרון";
        assert_eq!(lines(words, 67.), ["ראשון שני", "שלישי רביעי", "אחרון"]);
        // One long word breaks in the same order.
        assert_eq!(lines("אבגדהוזח", 19.), ["אבג", "דהו", "זח"]);
        assert_eq!(lines("ابتثجح", 25.), ["ابتث", "جح"]);
    }

    #[test]
    fn a_line_keeps_its_characters_whole() {
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        for part in ["שׁ", "e\u{301}", family, "\u{1f1e9}\u{1f1f0}", "界"] {
            let name = part.repeat(9);
            for width in [0., 7., 25., 40., 90.] {
                let lines = lines(&name, width);
                assert_eq!(lines.concat(), name);
                for line in lines {
                    assert!(!line.is_empty());
                    assert_eq!(line.len() % part.len(), 0, "{part} at {width}");
                }
            }
        }
        assert_eq!(lines("", 60.), [""]);
    }

    #[test]
    fn a_line_has_the_room_its_shaped_text_leaves() {
        // Marks take no room once shaped, though they have a width alone.
        let first_break = |rest: &str, room: f32| {
            let mut used = 0.;
            for (at, letter) in rest.char_indices() {
                used += 6.;
                if used > room && at > 0 && letter != '\u{5b8}' {
                    return at;
                }
            }
            rest.len()
        };
        let letters = |line: &str| line.chars().filter(|c| *c != '\u{5b8}').count();
        let measure = |line: &SharedString| letters(line) as f32 * 6.;
        let name = "\u{5d1}\u{5b8}".repeat(25);
        let lines = divide(&name, 60., first_break, measure);
        let counts: Vec<_> = lines.iter().map(|line| letters(line)).collect();
        assert_eq!(counts, [10, 10, 5]);
        assert_eq!(lines.concat(), name);
        // A line that shapes wider than its characters breaks sooner.
        let wide = |line: &SharedString| letters(line) as f32 * 12.;
        let lines = divide(&name, 60., first_break, wide);
        assert!(lines.iter().all(|line| letters(line) == 5));
    }

    fn part(name: &str, line: &str) -> String {
        let start = name.find(line).expect("line");
        let reading = Reading::new(name);
        painted(name, reading.as_ref(), start..start + line.len()).to_string()
    }

    #[test]
    fn a_mixed_name_keeps_its_direction_on_every_line() {
        // The name reads left to right, so a Hebrew line does too.
        let name = "Notes שלום 12 עולם - end";
        assert_eq!(part(name, "Notes "), "Notes");
        assert_eq!(part(name, "שלום "), "\u{200e}שלום");
        // The number and the dash still belong to the letters around them.
        assert_eq!(part(name, "12 עולם "), "\u{200e}\u{200f}12 עולם");
        assert_eq!(part(name, "שלום 12 "), "\u{200e}שלום 12");
        assert_eq!(part(name, "- end"), "\u{200e}\u{200f}- end");
        // Here Latin is the exception.
        let name = "שלום Pell (one) עולם";
        assert_eq!(part(name, "Pell (one) "), "\u{200f}Pell (one)");
        assert_eq!(part(name, "עולם"), "עולם");
        assert_eq!(part(name, "Pell "), "\u{200f}Pell");
        // A whole name, and one without right-to-left text, stay as they are.
        for name in ["Notes שלום", "שלום Pell", "2026 - Notes"] {
            assert_eq!(part(name, name), name);
        }
        assert_eq!(part("one - two", "- two"), "- two");

        let name = "Plan שלום (עולם 2026) مرحبا 50% Pell שני 界 #7 end".repeat(3);
        for width in [30., 60., 120.] {
            let plain = lines(&name, width).concat().replace(MARKS, "");
            assert_eq!(plain.replace(' ', ""), name.replace(' ', ""));
        }
    }

    #[test]
    fn numbers_on_a_new_line_still_follow_the_letters_before_them() {
        // After Arabic, a date runs from right to left and the percent sign and
        // number sign change sides, as they do when the name fits on one line.
        for (number, painted) in [
            ("2026-12-22", "\u{61c}2026-12-22"),
            ("50%", "\u{61c}50%"),
            ("#7", "#\u{61c}7"),
        ] {
            let name = format!("مرحبا بكم {number} نهاية");
            let line = format!("{number} نهاية");
            assert_eq!(part(&name, &line), format!("{painted} نهاية"));
            // The mark alone might not set the direction of a line.
            let name = format!("مرحبا بكم {number}");
            assert_eq!(part(&name, number), format!("\u{200f}{painted}"));
            // Hebrew and Latin leave them in order.
            let name = format!("שלום {number} עולם");
            let line = format!("{number} עולם");
            assert_eq!(part(&name, &line), line);
            let name = format!("Notes {number} end");
            let line = format!("{number} end");
            assert_eq!(part(&name, &line), line);
        }
        // The closest letters count, not those the name starts with.
        let name = "Notes مرحبا 2026-12-22 end";
        let line = "\u{200e}\u{200f}\u{61c}2026-12-22 end";
        assert_eq!(part(name, "2026-12-22 end"), line);
        // Brackets can leave the Arabic mark as the only one before a number.
        for (name, line, expected) in [
            (
                "Report (مرحبا) 2026 final",
                "2026 final",
                "\u{200e}\u{61c}2026 final",
            ),
            (
                "Report notes and transcripts survey (مرحبا) 2026 final",
                "2026 final",
                "\u{200e}\u{61c}2026 final",
            ),
            (
                "Report (مرحبا) 50% final",
                "50% final",
                "\u{200e}\u{61c}50% final",
            ),
            (
                "Report (مرحبا) 2026-12-22 final",
                "2026-12-22 final",
                "\u{200e}\u{61c}2026-12-22 final",
            ),
            (
                "Report (مرحبا) #7 final",
                "#7 final",
                "\u{200e}#\u{61c}7 final",
            ),
            // Hebrew and Latin have their own marks there.
            (
                "Report (שלום) 2026 final",
                "2026 final",
                "\u{200e}\u{200f}2026 final",
            ),
            ("שלום Report (one) 2026", "2026", "\u{200f}\u{200e}2026"),
            // A name that starts in Arabic already reads the way the mark does.
            (
                "تقرير (مرحبا) 2026 نهاية",
                "2026 نهاية",
                "\u{61c}2026 نهاية",
            ),
        ] {
            assert_eq!(part(name, line), expected, "{name}");
        }
        let name = "مرحبا Pell 50% نهاية";
        assert_eq!(part(name, "50% نهاية"), "\u{200f}\u{200e}50% نهاية");
        assert_eq!(part("مرحبا ١٢ نهاية", "١٢ نهاية"), "١٢ نهاية");
    }

    #[test]
    fn a_long_number_does_not_leave_its_separators_at_an_edge() {
        let dates = ["2026-12-22"; 5].join("-");
        for name in [
            format!("שלום {dates}"),
            format!("{dates} שלום"),
            format!("Notes שלום {dates} end"),
        ] {
            for width in (48..=150).step_by(6) {
                let lines = lines(&name, width as f32 + 1.);
                let plain: Vec<_> = lines.iter().map(|line| line.replace(MARKS, "")).collect();
                assert_eq!(plain.concat().replace(' ', ""), name.replace(' ', ""));
                for line in &plain {
                    assert!(!line.starts_with('-') && !line.ends_with('-'), "{plain:?}");
                }
            }
        }
        // Without right-to-left text the hyphen stays where it fits.
        assert_eq!(lines("12-34-56", 19.), ["12-", "34-", "56"]);
        // One that has no better place nearby still leaves something on a line.
        let single = "שלום 1-2-3-4-5-6-7-8-9";
        let plain = lines(single, 31.).concat().replace(MARKS, "");
        assert_eq!(plain.replace(' ', ""), single.replace(' ', ""));
    }

    #[test]
    fn punctuation_and_brackets_keep_their_side_across_lines() {
        let name = "one שלום, 12 end";
        assert_eq!(part(name, "one שלום, "), "one שלום,\u{200f}");
        let name = "Notes مرحبا - 7 end";
        assert_eq!(part(name, "- 7 end"), "\u{200e}\u{200f}- \u{61c}7 end");
        // The other bracket and some of the text between them are elsewhere.
        assert_eq!(
            part("Pell (one שלום) 12 עולם", "שלום) 12 עולם"),
            "\u{200e}שלום\u{200e})\u{200e} \u{200f}12 עולם"
        );
        assert_eq!(
            part("שלום (one two) עולם", "two) עולם"),
            "\u{200f}two\u{200f})\u{200f} עולם"
        );
        assert_eq!(part("one (שלום) -5", "-5"), "\u{200e}-\u{200f}5");
    }
}
