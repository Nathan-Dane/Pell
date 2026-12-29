//! Geometry of the shared example. Painting and fitting use the same numbers.
use super::Layout;
use gpui::{SharedString, Window, px};
use pell_views::preferences::LineSpacing;

/// Keep this much space between a line and the counts beside it.
const GAP: f32 = 6.;
/// A font box includes room that ordinary glyphs leave empty.
const TOLERANCE: f32 = 1.;
const CHIP_HEIGHT: f32 = 19.;
pub(in crate::settings) const CHIP_BOTTOM: f32 = 8.;
pub(in crate::settings) const CHIP_PADDING: f32 = 8.;

/// Logical pixels inside the example's border.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::settings) struct Sample {
    pub slim: bool,
    pub inset: f32,
    pub top: f32,
    pub files: f32,
    pub gap: f32,
    pub text_pad: f32,
    pub text_size: f32,
    pub leading: f32,
    pub chip_right: f32,
    width: f32,
    height: f32,
}

/// The right edge of each wrapped line, and the height of its font box.
#[derive(Default)]
pub(in crate::settings) struct Wrapped {
    pub lines: Vec<f32>,
    pub font: f32,
}

impl Sample {
    pub fn new(fit: Layout, height: f32, border: f32, spacing: LineSpacing) -> Self {
        let slim = fit.narrow();
        let room = fit.room();
        let inset = if room < 360. {
            8.
        } else if slim {
            16.
        } else {
            34.
        };
        Self {
            slim,
            inset,
            top: if slim { 10. } else { 16. },
            files: if room < 310. {
                90.
            } else if slim {
                104.
            } else {
                134.
            },
            gap: if slim { 8. } else { 14. },
            text_pad: if slim { 1. } else { 5. },
            text_size: if slim { 11. } else { 12. },
            leading: if slim { 16. } else { 19. }
                + match spacing {
                    LineSpacing::Compact => -3.,
                    LineSpacing::Standard => 0.,
                    LineSpacing::Relaxed => 3.,
                },
            chip_right: if room < 310. { 5. } else { inset + 8. },
            width: room - 2. * border,
            height: height - 2. * border,
        }
    }

    fn text_left(self) -> f32 {
        self.inset + 8. + self.files + self.gap
    }

    pub fn text_width(self) -> f32 {
        let column = self.width - self.inset - 8. - self.text_left();
        (column.min(266.) - 6.).max(1.)
    }

    /// The counts may use the text column, but never cover the file list.
    pub fn chip_limit(self) -> f32 {
        (self.width - self.chip_right - self.text_left()).max(0.)
    }

    /// Lines to keep, or None if the whole text is clear of the counts and of
    /// the lower edge.
    pub fn clamp(self, text: &Wrapped, chip: Option<f32>) -> Option<usize> {
        let chip = chip.map(|width| {
            (
                self.width - self.chip_right - width.min(self.chip_limit()),
                self.height - CHIP_BOTTOM - CHIP_HEIGHT,
            )
        });
        let clear = |index: usize, width: f32| {
            let line = self.top + 8. + self.text_pad + index as f32 * self.leading;
            let bottom = line + (self.leading + text.font) / 2.;
            bottom <= self.height
                && chip.is_none_or(|(left, top)| {
                    bottom <= top + TOLERANCE || self.text_left() + width + GAP <= left
                })
        };
        if text.lines.iter().enumerate().all(|(i, w)| clear(i, *w)) {
            return None;
        }
        // An ellipsis refills the last line, so it can reach the full width.
        let full = self.text_width();
        let kept = (0..text.lines.len()).take_while(|i| clear(*i, full));
        Some(kept.count().max(1))
    }
}

pub(in crate::settings) fn wrap(w: &Window, text: SharedString, size: f32, width: f32) -> Wrapped {
    let run = w.text_style().to_run(text.len());
    let shaped = w
        .text_system()
        .shape_text(text, px(size), &[run], Some(px(width)), None);
    // Unshaped text has nothing to paint either.
    let Ok(paragraphs) = shaped else {
        return Wrapped::default();
    };
    let mut wrapped = Wrapped::default();
    for paragraph in &paragraphs {
        let line = &paragraph.unwrapped_layout;
        wrapped.font = wrapped.font.max((line.ascent + line.descent).into());
        let mut start = px(0.);
        for wrap in &paragraph.wrap_boundaries {
            let next = line.runs[wrap.run_ix].glyphs[wrap.glyph_ix].position.x;
            wrapped.lines.push((next - start).into());
            start = next;
        }
        wrapped.lines.push((line.width - start).into());
    }
    wrapped
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::preferences::LineSpacing::{Compact, Relaxed, Standard};

    const COUNTS: f32 = 142.;

    fn sample(width: f32, border: f32, spacing: LineSpacing) -> Sample {
        let fit = Layout::fit(width, 660.);
        Sample::new(fit, if fit.narrow() { 138. } else { 172. }, border, spacing)
    }

    /// Full lines with a short last one, at the font's usual proportions.
    fn text(sample: Sample, lines: usize, last: f32) -> Wrapped {
        let mut widths = vec![sample.text_width(); lines];
        widths[lines - 1] = last;
        Wrapped {
            lines: widths,
            font: sample.text_size * 1.19,
        }
    }

    #[test]
    fn text_column_matches_the_approved_widths() {
        for (width, border, expected) in [
            (430., 0., 212.),
            (600., 0., 158.),
            (600., 1., 156.),
            (740., 0., 246.),
            (820., 0., 238.),
        ] {
            assert_eq!(sample(width, border, Standard).text_width(), expected);
        }
    }

    #[test]
    fn approved_samples_stay_whole() {
        // The sixth narrow line ends beside the counts without touching them.
        let narrow = sample(430., 0., Standard);
        assert_eq!(narrow.clamp(&text(narrow, 6, 62.), Some(COUNTS)), None);
        let relaxed = sample(430., 0., Relaxed);
        assert_eq!(relaxed.clamp(&text(relaxed, 6, 62.), Some(COUNTS)), None);
        for width in [740., 819., 820.] {
            for spacing in [Compact, Standard, Relaxed] {
                let sample = sample(width, 0., spacing);
                assert_eq!(sample.clamp(&text(sample, 5, 180.), Some(COUNTS)), None);
            }
        }
    }

    #[test]
    fn only_a_real_collision_shortens_the_text() {
        // The same line does collide once it reaches the counts.
        let narrow = sample(430., 0., Standard);
        assert_eq!(narrow.clamp(&text(narrow, 6, 80.), Some(COUNTS)), Some(5));
        assert_eq!(narrow.clamp(&text(narrow, 6, 80.), None), None);
        // At 600 the rail narrows the text to eight lines.
        for border in [0., 1.] {
            for (spacing, kept) in [(Standard, 6), (Relaxed, 5)] {
                let sample = sample(600., border, spacing);
                assert_eq!(
                    sample.clamp(&text(sample, 8, 40.), Some(COUNTS)),
                    Some(kept)
                );
            }
        }
        // Without counts the lower edge still never cuts through a line.
        let tall = sample(600., 1., Relaxed);
        assert_eq!(tall.clamp(&text(tall, 8, 40.), None), Some(6));
    }

    #[test]
    fn every_kept_line_clears_the_counts_and_the_edge() {
        for width in [320., 430., 599., 600., 740., 819., 820.] {
            for border in [0., 1.] {
                for spacing in [Compact, Standard, Relaxed] {
                    for chip in [None, Some(COUNTS), Some(400.)] {
                        let sample = sample(width, border, spacing);
                        let text = text(sample, 12, 30.);
                        let kept = sample.clamp(&text, chip).expect("twelve lines never fit");
                        let bottom = sample.top
                            + 8.
                            + sample.text_pad
                            + (kept - 1) as f32 * sample.leading
                            + (sample.leading + text.font) / 2.;
                        let limit = match chip {
                            Some(_) => sample.height - 27. + TOLERANCE,
                            None => sample.height,
                        };
                        assert!(kept > 1 && bottom <= limit);
                        assert!(bottom + sample.leading > limit);
                    }
                }
            }
        }
    }

    #[test]
    fn a_long_count_stays_off_the_file_list() {
        for width in [320., 430., 600., 820.] {
            let sample = sample(width, 0., Standard);
            let left = sample.width - sample.chip_right - sample.chip_limit();
            assert_eq!(left, sample.text_left());
            assert!(sample.chip_limit() >= COUNTS);
        }
    }
}
