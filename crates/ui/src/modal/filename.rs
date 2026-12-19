//! Fit a pinned file identity without losing its distinguishing suffix.
use gpui::{FontWeight, SharedString, Window, px};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Preview {
    pub name: String,
    pub origin: String,
    pub details: bool,
}

impl Preview {
    pub(crate) fn new(
        name: &str,
        extension: Option<&str>,
        parent: Option<&str>,
        state: &str,
        width: f32,
        measure: impl Fn(&str, bool) -> f32,
    ) -> Self {
        // Native Unix paths can contain line breaks; keep the pinned rows
        // single-line. The full identity remains available in the details.
        let flat_name = name.replace(['\n', '\r', '\t'], " ");
        let fitted_name = if measure(&flat_name, true) <= width {
            flat_name
        } else if let Some((stem, extension)) = extension
            .and_then(|extension| flat_name.rsplit_once('.').filter(|(_, s)| *s == extension))
        {
            let extension_width = width * 0.45;
            let extension = format!(
                ".{}",
                fit_middle(extension, "", extension_width - measure(".", true), |s| {
                    measure(s, true)
                }),
            );
            fit_middle(stem, &extension, width, |s| measure(s, true))
        } else {
            fit_middle(&flat_name, "", width, |s| measure(s, true))
        };
        let suffix = format!(" · {state}");
        let origin = parent.map_or_else(
            || state.to_owned(),
            |parent| {
                fit_middle(
                    &parent.replace(['\n', '\r', '\t'], " "),
                    &suffix,
                    width,
                    |s| measure(s, false),
                )
            },
        );
        let details = fitted_name != name
            || parent.is_some_and(|parent| origin.strip_suffix(suffix.as_str()) != Some(parent));
        Self {
            name: fitted_name,
            origin,
            details,
        }
    }
}

pub(crate) fn measure(window: &Window, text: &str, bold: bool) -> f32 {
    measure_at(window, text, if bold { 14. } else { 12. }, bold)
}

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
    let mut boundaries: Vec<_> = text.char_indices().map(|(index, _)| index).collect();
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

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(name: &str, extension: &str) -> Preview {
        Preview::new(
            name,
            Some(extension),
            Some("Drafts"),
            "Unsaved edits",
            32.,
            |text, _| text.chars().count() as f32,
        )
    }

    #[test]
    fn common_prefix_keeps_distinct_stem_tails_and_the_extension() {
        let stem = "North shore shoreline survey and habitat monitoring ".repeat(3);
        let alpha = preview(&format!("{stem}Alpha.md"), "md");
        let bravo = preview(&format!("{stem}Bravo.md"), "md");
        assert!(alpha.name.ends_with("Alpha.md"));
        assert!(bravo.name.ends_with("Bravo.md"));
        assert!(alpha.name.contains('…') && bravo.name.contains('…'));
        assert!(alpha.details && bravo.details);
    }

    #[test]
    fn long_extension_keeps_the_stem_and_final_suffix() {
        let extension = format!("{}final", "ø".repeat(90));
        let fitted = preview(&format!("Field notes Alpha.{extension}"), &extension);
        assert!(fitted.name.contains("Alpha."));
        assert!(fitted.name.ends_with("final"));
        assert!(fitted.name.chars().count() <= 32);
    }

    #[test]
    fn short_name_and_origin_fit_without_details() {
        let fitted = preview("Notes.md", "md");
        assert_eq!(fitted.name, "Notes.md");
        assert_eq!(fitted.origin, "Drafts · Unsaved edits");
        assert!(!fitted.details);
    }
}
