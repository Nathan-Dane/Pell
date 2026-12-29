use super::*;
use crate::settings::layout::sample::{self, Sample};
use gpui::SharedString;
use pell_views::preferences::{ContrastChoice, StatusCounts};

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

impl Scene<'_> {
    fn sample_files(&self, sample: Sample) -> Div {
        let p = self.palette();
        let step = if sample.slim { 21. } else { 24. };
        let mut files = div()
            .relative()
            .flex_none()
            .w(px(sample.files))
            .h(px(5. * step + 8.))
            .rounded(px(9.))
            .bg(rgb(p.paper))
            .text_size(px(11.))
            .line_height(px(15.));
        for (i, name) in labels::PREVIEW_ENTRIES.into_iter().enumerate() {
            let slot = i as f32 + self.grouped * (FOLDERS_FIRST[i] as f32 - i as f32);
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
        let s = self.values;
        let p = self.palette();
        let solid = s.transparency.solid(
            self.style.reduced_transparency || !cfg!(target_os = "macos"),
            self.style.increased_contrast || s.contrast == ContrastChoice::AlwaysOn,
        );
        let border = if self.high_contrast() { 1. } else { 0. };
        let sample = Sample::new(self.fit, height, border, s.line_spacing);
        let paragraph = SharedString::from(labels::preview_paragraph());
        let chip = counts(&paragraph, s.status_counts).map(|label| {
            (
                layout::shape(w, label.clone(), 10.) + 2. * sample::CHIP_PADDING,
                label,
            )
        });
        let wrapped = sample::wrap(w, paragraph.clone(), sample.text_size, sample.text_width());
        let clamp = sample.clamp(
            &wrapped,
            chip.as_ref().map(|(width, _)| *width),
            |font, character| sample::depth(w, font, sample.text_size, character),
        );
        let paper = div()
            .absolute()
            .left(px(sample.inset))
            .right(px(sample.inset))
            .top(px(sample.top))
            .bottom(px(-14.))
            .rounded(px(12.))
            .shadow_sm()
            .bg(gpui::rgba((p.card << 8) | if solid { 255 } else { 213 }))
            .flex()
            .p(px(8.))
            .gap(px(sample.gap))
            .child(self.sample_files(sample))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(266.))
                    .pt(px(sample.text_pad))
                    .pr(px(6.))
                    .whitespace_normal()
                    .text_size(px(sample.text_size))
                    .line_height(px(sample.leading))
                    .when_some(clamp, |d, lines| d.line_clamp(lines).text_ellipsis())
                    .child(gpui::Text::new_inaccessible(paragraph)),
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
            .when_some(chip, |d, (width, label)| {
                d.child(
                    div()
                        .absolute()
                        .right(px(sample.chip_right))
                        .bottom(px(sample::CHIP_BOTTOM))
                        .when(width > sample.chip_limit(), |chip| {
                            chip.w(px(sample.chip_limit())).truncate()
                        })
                        .rounded_full()
                        .bg(rgb(p.card))
                        .shadow_sm()
                        .px(px(sample::CHIP_PADDING))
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
    fn grouping_preserves_files_and_their_order() {
        let mut indices = [0, 1, 2, 3, 4];
        indices.sort_by_key(|i| FOLDERS_FIRST[*i]);
        assert_eq!(indices, [1, 3, 0, CURRENT, 4]);
    }
}
