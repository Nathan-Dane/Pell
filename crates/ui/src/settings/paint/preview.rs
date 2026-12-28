use super::*;
use pell_views::preferences::{ContrastChoice, LineSpacing, StatusCounts};

// Alphabetical order stays stable within each kind. Animate the same five
// entries between slots so the selected document moves with its highlight.
const FOLDERS_FIRST: [usize; 5] = [2, 0, 3, 1, 4];
const CURRENT: usize = 2;

fn counts(text: &str, mode: StatusCounts) -> Option<String> {
    match mode {
        StatusCounts::Hidden => None,
        StatusCounts::Words => Some(labels::preview_counts(text, false)),
        StatusCounts::WordsAndCharacters => Some(labels::preview_counts(text, true)),
    }
}

fn leading(spacing: LineSpacing, slim: bool) -> f32 {
    let normal = if slim { 16. } else { 19. };
    match spacing {
        LineSpacing::Compact => normal - 3.,
        LineSpacing::Standard => normal,
        LineSpacing::Relaxed => normal + 3.,
    }
}

impl Frame<'_> {
    fn sample_files(&self, w: &Window, slim: bool) -> Div {
        let p = self.p;
        let folders = self.ui.state.values.folders_first;
        let t = self
            .ui
            .previous
            .filter(|(_, old)| old.folders_first != folders && !self.ui.style.reduced_motion)
            .map_or(1., |(start, _)| progress(start, 240., w));
        let grouped = if folders { t } else { 1. - t };
        let step = if slim { 21. } else { 24. };
        let width = if self.fit.room() < 310. {
            90.
        } else if slim {
            104.
        } else {
            134.
        };
        let mut files = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(5. * step + 8.))
            .rounded(px(9.))
            .bg(rgb(p.paper))
            .text_size(px(11.))
            .line_height(px(15.));
        for (i, name) in labels::PREVIEW_ENTRIES.into_iter().enumerate() {
            let slot = i as f32 + grouped * (FOLDERS_FIRST[i] as f32 - i as f32);
            let icon = match i {
                1 | 3 => Icon::Folder,
                4 => Icon::Table,
                _ => Icon::File,
            };
            files = files.child(
                line()
                    .absolute()
                    .left(px(4.))
                    .right(px(4.))
                    .top(px(4. + step * slot))
                    .h(px(step - 1.))
                    .px(px(4.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .when(i == CURRENT, |d| {
                        d.bg(rgb(p.selected)).text_color(rgb(p.accent))
                    })
                    .child(icon::icon(
                        icon,
                        icon::IconSize::Small,
                        if i == CURRENT { p.accent } else { p.quiet },
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(gpui::Text::new_inaccessible(name.into())),
                    ),
            );
        }
        files
    }

    pub(super) fn preview(&self, w: &Window, height: f32) -> Div {
        let s = self.ui.state.values;
        let p = self.p;
        let solid = s.transparency.solid(
            self.ui.style.reduced_transparency || !cfg!(target_os = "macos"),
            self.ui.style.increased_contrast || s.contrast == ContrastChoice::AlwaysOn,
        );
        let slim = self.fit.narrow();
        let inset = if self.fit.room() < 360. {
            8.
        } else if slim {
            16.
        } else {
            34.
        };
        let paragraph = labels::preview_paragraph();
        let chip = counts(&paragraph, s.status_counts);
        let paper = div()
            .absolute()
            .left(px(inset))
            .right(px(inset))
            .top(px(if slim { 10. } else { 16. }))
            .bottom(px(-14.))
            .rounded(px(12.))
            .shadow_sm()
            .bg(gpui::rgba((p.card << 8) | if solid { 255 } else { 213 }))
            .flex()
            .p(px(8.))
            .gap(px(if slim { 8. } else { 14. }))
            .child(self.sample_files(w, slim))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(266.))
                    .pt(px(if slim { 1. } else { 5. }))
                    .pr(px(6.))
                    .whitespace_normal()
                    .text_size(px(if slim { 11. } else { 12. }))
                    .line_height(px(leading(s.line_spacing, slim)))
                    .child(gpui::Text::new_inaccessible(paragraph.into())),
            );
        // All sample text is decorative. The controls own the accessible values.
        div()
            .relative()
            .flex_none()
            .overflow_hidden()
            .h(px(height))
            .mb(px(10.))
            .rounded(px(12.))
            .bg(rgb(p.selected))
            .when(self.high_contrast(), |d| {
                d.border_1().border_color(rgb(p.ink))
            })
            .child(
                div()
                    .absolute()
                    .size(px(300.))
                    .rounded_full()
                    .left(px(-68.))
                    .top(px(27.))
                    .bg(gpui::rgba(0xe98b8880)),
            )
            .child(
                div()
                    .absolute()
                    .size(px(420.))
                    .rounded_full()
                    .right(px(-104.))
                    .top(px(52.))
                    .bg(gpui::rgba(0x398f9e99)),
            )
            .child(paper)
            .when_some(chip, |d, label| {
                d.child(
                    div()
                        .absolute()
                        .right(px(if self.fit.room() < 310. {
                            5.
                        } else {
                            inset + 8.
                        }))
                        .bottom(px(8.))
                        .rounded_full()
                        .bg(rgb(p.card))
                        .shadow_sm()
                        .px(px(8.))
                        .py(px(3.))
                        .text_color(rgb(p.quiet))
                        .text_size(px(10.))
                        .line_height(px(13.))
                        .child(gpui::Text::new_inaccessible(label.into())),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_chip_matches_the_entire_paragraph() {
        let text = labels::preview_paragraph();
        let words = text.split_whitespace().count().to_string();
        let characters = text.chars().count().to_string();
        assert!(text.len() > 180);
        assert_eq!(counts(&text, StatusCounts::Hidden), None);
        let brief = counts(&text, StatusCounts::Words).expect("words chip");
        assert!(brief.contains(&words) && !brief.contains(&characters));
        let full = counts(&text, StatusCounts::WordsAndCharacters).expect("full chip");
        assert!(full.contains(&words) && full.contains(&characters));
    }
    #[test]
    fn grouping_preserves_files_and_spacing_fits_four_lines() {
        let mut indices = [0, 1, 2, 3, 4];
        indices.sort_by_key(|i| FOLDERS_FIRST[*i]);
        assert_eq!(indices, [1, 3, 0, CURRENT, 4]);
        for slim in [false, true] {
            let [compact, standard, relaxed] = [
                LineSpacing::Compact,
                LineSpacing::Standard,
                LineSpacing::Relaxed,
            ]
            .map(|s| leading(s, slim));
            assert!(compact < standard && standard < relaxed);
            assert!(
                4. * relaxed
                    <= if slim {
                        138. - 19. - 27.
                    } else {
                        172. - 29. - 27.
                    }
            );
        }
    }
}
