//! Geometry of the shared example. Painting and fitting use the same numbers.
use super::Layout;
use gpui::{FontId, SharedString, Window, px};
use pell_views::preferences::LineSpacing;
use std::cell::RefCell;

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

#[derive(Default)]
pub(in crate::settings) struct Wrapped {
    lines: Vec<Line>,
    ascent: f32,
    descent: f32,
}

#[derive(Default)]
struct Line {
    width: f32,
    glyphs: Vec<Glyph>,
}

/// One painted character and its right edge from the start of its line.
pub(in crate::settings) struct Glyph {
    right: f32,
    font: FontId,
    character: char,
}

/// How far a character's ink reaches below the baseline, as the platform
/// reports it. Some platforms report zero even for descenders.
pub(in crate::settings) fn depth(
    w: &Window,
    font: FontId,
    size: f32,
    character: char,
) -> Option<f32> {
    let bounds = w
        .text_system()
        .typographic_bounds(font, px(size), character);
    bounds.ok().map(|b| (-f32::from(b.origin.y)).max(0.))
}

impl Line {
    /// The last glyph ends where the next one starts, or with the line.
    fn end(&mut self, x: f32) {
        self.width = x;
        if let Some(glyph) = self.glyphs.last_mut() {
            glyph.right = x
        }
    }
}

impl Wrapped {
    fn font(&self) -> f32 {
        self.ascent + self.descent
    }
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
                // Leave room for the paragraph at the first two-column width.
                122.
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
    /// the lower edge. A font box may reach into the counts while the letters
    /// there have nothing below the baseline, so only then measure their ink.
    /// Trust the depths of a font only if it reports one for a descender.
    pub fn clamp(
        self,
        text: &Wrapped,
        chip: Option<f32>,
        depth: impl Fn(FontId, char) -> Option<f32>,
    ) -> Option<usize> {
        let chip = chip.map(|width| {
            (
                self.width - self.chip_right - width.min(self.chip_limit()),
                self.height - CHIP_BOTTOM - CHIP_HEIGHT,
            )
        });
        let top = |index: usize| self.top + 8. + self.text_pad + index as f32 * self.leading;
        let clear = |index: usize, width: f32| {
            let bottom = top(index) + (self.leading + text.font()) / 2.;
            bottom <= self.height
                && chip.is_none_or(|(left, top)| {
                    bottom <= top + TOLERANCE || self.text_left() + width + GAP <= left
                })
        };
        let probed = RefCell::new(Vec::<(FontId, bool)>::new());
        let measured = |font: FontId| {
            let mut probed = probed.borrow_mut();
            if let Some((_, known)) = probed.iter().find(|(id, _)| *id == font) {
                return *known;
            }
            let known = depth(font, 'p').is_some_and(|depth| depth > 0.);
            probed.push((font, known));
            known
        };
        let ink_clear = |index: usize, line: &Line| {
            let baseline = top(index) + (self.leading - text.font()) / 2. + text.ascent;
            baseline + text.descent <= self.height
                && chip.is_none_or(|(left, top)| {
                    line.glyphs
                        .iter()
                        .filter(|glyph| self.text_left() + glyph.right + GAP > left)
                        .all(|glyph| {
                            measured(glyph.font)
                                && depth(glyph.font, glyph.character)
                                    .is_some_and(|depth| baseline + depth <= top)
                        })
                })
        };
        let whole = |(i, line): (usize, &Line)| clear(i, line.width) || ink_clear(i, line);
        if text.lines.iter().enumerate().all(whole) {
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
        let layout = &paragraph.unwrapped_layout;
        wrapped.ascent = wrapped.ascent.max(layout.ascent.into());
        wrapped.descent = wrapped.descent.max(layout.descent.into());
        let mut breaks = paragraph
            .wrap_boundaries
            .iter()
            .map(|b| (b.run_ix, b.glyph_ix))
            .peekable();
        let mut line = Line::default();
        let mut start = px(0.);
        for (run_ix, run) in layout.runs.iter().enumerate() {
            for (glyph_ix, glyph) in run.glyphs.iter().enumerate() {
                let x = glyph.position.x;
                line.end((x - start).into());
                if breaks.next_if_eq(&(run_ix, glyph_ix)).is_some() {
                    wrapped.lines.push(std::mem::take(&mut line));
                    start = x;
                }
                line.glyphs.push(Glyph {
                    right: 0.,
                    font: run.font_id,
                    character: paragraph.text[glyph.index..]
                        .chars()
                        .next()
                        .unwrap_or_default(),
                });
            }
        }
        line.end((layout.width - start).into());
        wrapped.lines.push(line);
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
            lines: widths.into_iter().map(|width| line("p", width)).collect(),
            ascent: sample.text_size * 0.95,
            descent: sample.text_size * 0.24,
        }
    }

    fn line(text: &str, width: f32) -> Line {
        let step = width / text.chars().count() as f32;
        Line {
            width,
            glyphs: text
                .chars()
                .enumerate()
                .map(|(i, character)| Glyph {
                    right: (i + 1) as f32 * step,
                    font: FontId(0),
                    character,
                })
                .collect(),
        }
    }

    /// Ink below the baseline of the macOS system font at 11 pixels.
    fn depth(_: FontId, character: char) -> Option<f32> {
        Some(match character {
            'g' | 'j' | 'p' | 'q' | 'y' | ',' => 2.05,
            _ => 0.11,
        })
    }

    #[test]
    fn text_column_matches_the_approved_widths() {
        for (width, border, expected) in [
            (430., 0., 212.),
            (600., 0., 158.),
            (600., 1., 156.),
            (740., 0., 246.),
            (820., 0., 260.),
        ] {
            assert_eq!(sample(width, border, Standard).text_width(), expected);
        }
    }

    #[test]
    fn approved_samples_stay_whole() {
        // The sixth narrow line ends beside the counts without touching them.
        let narrow = sample(430., 0., Standard);
        assert_eq!(
            narrow.clamp(&text(narrow, 6, 62.), Some(COUNTS), depth),
            None
        );
        let relaxed = sample(430., 0., Relaxed);
        assert_eq!(
            relaxed.clamp(&text(relaxed, 6, 62.), Some(COUNTS), depth),
            None
        );
        for width in [740., 819., 820.] {
            for spacing in [Compact, Standard, Relaxed] {
                let sample = sample(width, 0., spacing);
                assert_eq!(
                    sample.clamp(&text(sample, 5, 180.), Some(COUNTS), depth),
                    None
                );
            }
        }
    }

    #[test]
    fn only_a_real_collision_shortens_the_text() {
        // The same line does collide once it reaches the counts.
        let narrow = sample(430., 0., Standard);
        assert_eq!(
            narrow.clamp(&text(narrow, 6, 80.), Some(COUNTS), depth),
            Some(5)
        );
        assert_eq!(narrow.clamp(&text(narrow, 6, 80.), None, depth), None);
        // At 600 the rail narrows the text to eight lines.
        for border in [0., 1.] {
            for (spacing, kept) in [(Standard, 6), (Relaxed, 5)] {
                let sample = sample(600., border, spacing);
                assert_eq!(
                    sample.clamp(&text(sample, 8, 40.), Some(COUNTS), depth),
                    Some(kept)
                );
            }
        }
        // Without counts the lower edge still never cuts through a line.
        let tall = sample(600., 1., Relaxed);
        assert_eq!(tall.clamp(&text(tall, 8, 40.), None, depth), Some(6));
    }

    /// The shipped paragraph as macOS wraps it at 430 with high contrast and
    /// Relaxed spacing. Line five sits over the counts, but its only letters
    /// with descenders are to their left.
    #[test]
    fn letters_without_descenders_may_rest_on_the_counts() {
        let lines = [
            ("The sun rose over the hills. From the", 191.11),
            ("ridge we could see the last patches of", 199.43),
            ("mist lift from the river. We followed the", 202.87),
            ("old path down to the bridge and", 167.65),
            ("stopped to draw the bend in the road", 194.46),
            ("on our map.", 62.43),
        ];
        assert_eq!(
            lines.map(|(text, _)| text).join(" "),
            pell_views::preferences::labels::preview_paragraph()
        );
        let narrow = sample(430., 1., Relaxed);
        assert!(lines.iter().all(|(_, w)| *w <= narrow.text_width()));
        let wrapped = |fifth: &'static str| Wrapped {
            lines: lines
                .iter()
                .enumerate()
                .map(|(i, (text, w))| line(if i == 4 { fifth } else { text }, *w))
                .collect(),
            ascent: 10.635,
            descent: 2.32,
        };
        let shipped = wrapped(lines[4].0);
        assert_eq!(narrow.clamp(&shipped, Some(COUNTS), depth), None);
        // Descenders over the counts still shorten the text.
        let page = wrapped("stopped to draw the bend in the page");
        assert_eq!(narrow.clamp(&page, Some(COUNTS), depth), Some(4));
        // So does a platform without depths, or one that reports zero for
        // every character. Each font is probed once.
        for reported in [None, Some(0.)] {
            let asked = RefCell::new(Vec::new());
            let kept = narrow.clamp(&shipped, Some(COUNTS), |_, character| {
                asked.borrow_mut().push(character);
                reported
            });
            assert_eq!(kept, Some(4));
            assert_eq!(asked.into_inner(), ['p']);
        }
        let probes = RefCell::new(0);
        let kept = narrow.clamp(&shipped, Some(COUNTS), |font, character| {
            // Nothing over the counts is a "p", so this is only the probe.
            *probes.borrow_mut() += usize::from(character == 'p');
            depth(font, character)
        });
        assert_eq!((kept, probes.into_inner()), (None, 1));
    }

    #[test]
    fn every_kept_line_clears_the_counts_and_the_edge() {
        for width in [320., 430., 599., 600., 740., 819., 820.] {
            for border in [0., 1.] {
                for spacing in [Compact, Standard, Relaxed] {
                    for chip in [None, Some(COUNTS), Some(400.)] {
                        let sample = sample(width, border, spacing);
                        let text = text(sample, 12, 30.);
                        let kept = sample
                            .clamp(&text, chip, depth)
                            .expect("twelve lines never fit");
                        let bottom = sample.top
                            + 8.
                            + sample.text_pad
                            + (kept - 1) as f32 * sample.leading
                            + (sample.leading + text.font()) / 2.;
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
