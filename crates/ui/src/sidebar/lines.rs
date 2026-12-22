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
                next <= end || next < over && measure(&painted(name, start..start + next)) <= width;
            if fits {
                end = end.max(next);
                low = room;
            } else {
                over = over.min(next);
                high = room;
            }
            room = f32::midpoint(low, high);
        }
        lines.push(painted(name, start..start + end));
        start += end;
        if start >= name.len() {
            return lines;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Left,
    Right,
}

impl Direction {
    /// The direction a character sets, if it sets one.
    fn of(character: char) -> Option<Self> {
        let right = matches!(character,
            '\u{590}'..='\u{8ff}'
            | '\u{fb1d}'..='\u{fdff}'
            | '\u{fe70}'..='\u{feff}'
            | '\u{10800}'..='\u{10fff}'
            | '\u{1e800}'..='\u{1efff}');
        character
            .is_alphabetic()
            .then_some(if right { Self::Right } else { Self::Left })
    }

    fn first(text: &str) -> Option<Self> {
        text.chars().find_map(Self::of)
    }

    /// An invisible character that sets this direction.
    fn mark(self) -> char {
        match self {
            Self::Left => '\u{200e}',
            Self::Right => '\u{200f}',
        }
    }
}

/// The text to paint for one line, without the spaces it breaks after. Shaping
/// sees only this line, so one that would read differently on its own gets marks
/// for the direction of the name and of the letters beside it.
fn painted(name: &str, line: Range<usize>) -> SharedString {
    let mut text = &name[line.clone()];
    if line.end < name.len() {
        text = text.trim_end_matches(' ');
    }
    let right = |c| Direction::of(c) == Some(Direction::Right);
    if !name.chars().any(right) {
        return text.to_owned().into();
    }
    let base = Direction::first(name).unwrap_or(Direction::Left);
    let before = name[..line.start].chars().rev().find_map(Direction::of);
    let after = Direction::first(&name[line.end..]);
    let other = |side: Option<Direction>| side.filter(|side| *side != base);
    let open = |edge: Option<char>| edge.is_some_and(|edge| Direction::of(edge).is_none());

    let mut marked = String::with_capacity(text.len() + 9);
    let before = other(before).filter(|_| open(text.chars().next()));
    if before.is_some() || Direction::first(text) != Some(base) {
        marked.push(base.mark());
    }
    marked.extend(before.map(Direction::mark));
    marked.push_str(text);
    let after = other(after).filter(|_| open(text.chars().next_back()));
    marked.extend(after.map(Direction::mark));
    marked.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{NoopTextSystem, TextSystem};
    use std::sync::Arc;

    const MARKS: [char; 2] = ['\u{200e}', '\u{200f}'];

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

    #[test]
    fn a_mixed_name_keeps_its_direction_on_every_line() {
        let part = |name: &str, line: &str| {
            let start = name.find(line).expect("line");
            painted(name, start..start + line.len()).to_string()
        };
        // The name reads left to right, so a Hebrew line does too.
        let name = "Notes שלום 12 עולם - end";
        assert_eq!(part(name, "Notes "), "Notes");
        assert_eq!(part(name, "שלום "), "\u{200e}שלום");
        // The number and the dash still belong to the letters around them.
        assert_eq!(part(name, "12 עולם "), "\u{200e}\u{200f}12 עולם");
        assert_eq!(part(name, "שלום 12 "), "\u{200e}שלום 12\u{200f}");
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

        let name = "Plan שלום עולם 2026 ראשון Pell שני 界 end".repeat(3);
        for width in [30., 60., 120.] {
            let plain = lines(&name, width).concat().replace(MARKS, "");
            assert_eq!(plain.replace(' ', ""), name.replace(' ', ""));
        }
    }
}
