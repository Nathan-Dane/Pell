//! Shorten a name or path to one line without losing its distinguishing ending.
use gpui::{FontWeight, SharedString, Window, px};
use pell_views::presentation::shell::graphemes;

pub(crate) fn measure_at(window: &Window, text: &str, size: f32, bold: bool) -> f32 {
    let text: SharedString = text.to_owned().into();
    let mut run = window.text_style().to_run(text.len());
    run.font.weight = if bold {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    };
    window
        .text_system()
        .shape_line(text, px(size), &[run], None)
        .width
        .as_f32()
}

pub(crate) fn fit_middle(
    text: &str,
    suffix: &str,
    width: f32,
    measure: impl Fn(&str) -> f32,
) -> String {
    let full = format!("{text}{suffix}");
    if measure(&full) <= width {
        return full;
    }
    let mut boundaries: Vec<_> = graphemes(text).map(|(index, _)| index).collect();
    boundaries.push(text.len());
    let count = boundaries.len() - 1;
    let mut best = format!("…{suffix}");
    let (mut low, mut high) = (1, count);
    while low <= high {
        let kept = low + (high - low) / 2;
        // Spend the odd character on the tail, where otherwise identical
        // file names commonly carry a version or other distinguishing word.
        let head = boundaries[kept / 2];
        let tail = boundaries[count - kept.div_ceil(2)];
        let candidate = format!("{}…{}{suffix}", &text[..head], &text[tail..]);
        if measure(&candidate) <= width {
            best = candidate;
            low = kept + 1;
        } else {
            high = kept - 1;
        }
    }
    best
}

#[test]
fn a_common_start_keeps_the_different_endings() {
    let start = "North shore shoreline survey and habitat monitoring ".repeat(3);
    let fit = |name: &str| {
        fit_middle(&format!("{start}{name}"), "", 32., |text| {
            text.chars().count() as f32
        })
    };
    for name in ["Alpha.md", "Bravo.md"] {
        let fitted = fit(name);
        assert!(fitted.contains('…') && fitted.ends_with(name));
        assert!(fitted.chars().count() <= 32);
    }
    assert_eq!(
        fit_middle("Notes.md", "", 32., |text| text.len() as f32),
        "Notes.md"
    );
}

#[test]
fn accents_and_joined_emoji_are_kept_or_dropped_whole() {
    for (name, width, expected) in [
        ("Cafe\u{301} menu", 9., "Caf…menu"),
        ("abcde\u{301}fgh", 8., "abc…fgh"),
        ("ab👩\u{200D}🚀cdef", 7., "ab…def"),
    ] {
        assert_eq!(
            fit_middle(name, "", width, |text| text.chars().count() as f32),
            expected
        );
    }
}
