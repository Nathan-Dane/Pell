//! Unwrapped lines shared by Source and read-only content.
use crate::{Palette, caret::settle::Shifts, surfaces::Source, viewport::ButtonFade};
use gpui::{
    App, DecorationRun, FontId, GlyphId, LineLayout, Pixels, Point, TextAlign, TextRun, Window,
    font, point, rgb,
};
use pell_design::appearance::{BorderPolicy, Color};
use std::{ops::Range, sync::Arc};

pub(crate) enum TextRole {
    Mono,
}

impl TextRole {
    pub(crate) fn run(self, ink: u32, len: usize) -> TextRun {
        let family = match self {
            Self::Mono => {
                if cfg!(target_os = "macos") {
                    "Menlo"
                } else if cfg!(windows) {
                    "Consolas"
                } else {
                    "monospace"
                }
            }
        };
        TextRun {
            len,
            font: font(family),
            color: rgb(ink).into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }
    }
}

pub(crate) fn shape(text: &str, size: Pixels, ink: u32, window: &Window) -> Arc<LineLayout> {
    let run = TextRole::Mono.run(ink, text.len());
    window.text_system().layout_line(text, size, &[run], None)
}

pub(crate) fn row_decoration(len: usize, ink: u32) -> DecorationRun {
    DecorationRun {
        len: u32::try_from(len).expect("bounded row fits in u32"),
        color: rgb(ink).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

pub(crate) fn paint_line(
    line: &LineLayout,
    origin: Point<Pixels>,
    height: Pixels,
    ink: u32,
    fade: ButtonFade,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Result<()> {
    if fade.reaches(origin.y, origin.y + height) {
        paint_dimmed(line, origin, height, ink, fade, window)
    } else {
        line.paint(
            origin,
            height,
            TextAlign::Left,
            None,
            &[row_decoration(line.len, ink)],
            window,
            cx,
        )
    }
}

/// A glyph as GPUI places it, with its own opacity.
#[derive(Debug, PartialEq)]
struct DimmedGlyph {
    font: FontId,
    id: GlyphId,
    at: Point<Pixels>,
    emoji: bool,
    opacity: f32,
}

/// The glyphs of a row that can show in `clip`, in paint order and exactly where
/// `ShapedLine::paint` puts them. Opacity follows the place on screen. Styles
/// follow bytes, which run right to left or jump in bidirectional text.
/// `reach` is the widest glyph of a font.
fn dimmed_glyphs(
    line: &LineLayout,
    origin: Point<Pixels>,
    height: Pixels,
    clip: Range<Pixels>,
    fade: ButtonFade,
    reach: impl Fn(FontId) -> Pixels,
) -> impl Iterator<Item = DimmedGlyph> {
    let baseline = origin.y + (height - line.ascent - line.descent) / 2. + line.ascent;
    let (middle, half) = (origin.y + height * 0.5, line.font_size * 0.3);
    line.runs.iter().flat_map(move |run| {
        let (font, clip) = (run.font_id, clip.start - reach(run.font_id)..clip.end);
        run.glyphs.iter().filter_map(move |glyph| {
            let x = origin.x + glyph.position.x;
            (clip.start < x && x < clip.end).then(|| DimmedGlyph {
                font,
                id: glyph.id,
                at: point(x, baseline + glyph.position.y),
                emoji: glyph.is_emoji,
                opacity: fade.opacity(point(x + half, middle)),
            })
        })
    })
}

/// Paint a row beside the window buttons. The filter still receives full ink,
/// which it cannot tell apart after blurring. Color emoji keep full strength.
fn paint_dimmed(
    line: &LineLayout,
    origin: Point<Pixels>,
    height: Pixels,
    ink: u32,
    fade: ButtonFade,
    window: &mut Window,
) -> gpui::Result<()> {
    window.paint_layer(|window| {
        let clip = window.content_mask().bounds;
        let text = window.text_system().clone();
        let reach = |font| text.bounding_box(font, line.font_size).size.width;
        let clip = clip.left()..clip.right();
        for glyph in dimmed_glyphs(line, origin, height, clip, fade, reach) {
            if glyph.emoji {
                window.paint_emoji(glyph.at, glyph.font, glyph.id, line.font_size)?;
            } else {
                let color = gpui::Hsla::from(rgb(ink)).opacity(glyph.opacity);
                window.paint_glyph(glyph.at, glyph.font, glyph.id, line.font_size, color)?;
            }
        }
        Ok(())
    })
}

/// A slice of a final shaped line. X and Y in the glyphs are still relative
/// to the real baseline. Only the paint origin and ink change.
pub(crate) struct MovingLine<'a> {
    pub line: &'a LineLayout,
    pub row: usize,
    pub start: usize,
    pub origin: Point<Pixels>,
    pub height: Pixels,
    pub palette: Palette,
    pub fade: ButtonFade,
}

type Part = (Point<Pixels>, f32, Arc<LineLayout>);

// Glass compares immutable glyph buffers by identity. Reuse an unchanged
// span even as its neighbours travel. Origin and alpha are always fresh.
fn retain_spans(shifts: &Shifts<'_>, row: usize, parts: &mut [Part]) {
    let mut rows = shifts.placement.spans.borrow_mut();
    let Some(previous) = row
        .checked_sub(shifts.placement.first)
        .and_then(|i| rows.get_mut(i))
    else {
        return;
    };
    let count = parts
        .iter()
        .flat_map(|(_, _, line)| &line.runs)
        .map(|run| run.glyphs.len())
        .sum::<usize>();
    if parts.len() > 64 || count > 1024 {
        previous.clear();
        return;
    }
    for (old, (_, _, new)) in previous.iter().zip(parts.iter_mut()) {
        if old.font_size == new.font_size
            && old.ascent == new.ascent
            && old.descent == new.descent
            && old.width == new.width
            && old.len == new.len
            && old.runs.len() == new.runs.len()
            && old.runs.iter().zip(&new.runs).all(|(a, b)| {
                a.font_id == b.font_id
                    && a.glyphs.len() == b.glyphs.len()
                    && a.glyphs.iter().zip(b.glyphs.iter()).all(|(a, b)| {
                        a.index == b.index
                            && a.position == b.position
                            && a.id == b.id
                            && a.is_emoji == b.is_emoji
                    })
            })
        {
            *new = old.clone();
        }
    }
    previous.clear();
    previous.extend(parts.iter().map(|(_, _, line)| line.clone()));
}

impl MovingLine<'_> {
    pub fn paint(
        &self,
        shifts: &Shifts<'_>,
        mut source: Option<&mut Source>,
        window: &mut Window,
    ) -> gpui::Result<()> {
        let line = self.line;
        let clip = window.content_mask().bounds;
        let system = window.text_system().clone();
        let reach = |font| {
            let bounds = system.bounding_box(font, line.font_size);
            bounds.size.width + bounds.origin.x.abs() + gpui::px(2. / window.scale_factor())
        };
        let mut parts = self.parts(shifts, clip.left()..clip.right(), reach);
        if source.is_some() {
            retain_spans(shifts, self.row, &mut parts);
        }
        window.paint_layer(|window| {
            for (origin, alpha, part) in parts {
                let ink = Color {
                    rgb: self.palette.ink,
                    alpha,
                };
                if let Some(source) = source.as_deref_mut() {
                    source.line_color(origin, self.height, &part, ink);
                }
                let baseline =
                    origin.y + ((self.height - line.ascent - line.descent) / 2. + line.ascent);
                for run in &part.runs {
                    for glyph in &run.glyphs {
                        let at = point(origin.x, baseline) + glyph.position;
                        if glyph.is_emoji {
                            window.paint_emoji(at, run.font_id, glyph.id, line.font_size)?;
                        } else {
                            window.paint_glyph(
                                at,
                                run.font_id,
                                glyph.id,
                                line.font_size,
                                crate::surfaces::color(ink),
                            )?;
                        }
                    }
                }
            }
            Ok(())
        })
    }

    fn parts(
        &self,
        shifts: &Shifts<'_>,
        clip: Range<Pixels>,
        reach: impl Fn(FontId) -> Pixels,
    ) -> Vec<Part> {
        let line = self.line;
        let mut parts: Vec<(Point<Pixels>, f32, LineLayout)> = Vec::new();
        let strong = self.palette.theme.borders == BorderPolicy::HighContrast;
        for run in &line.runs {
            let margin = reach(run.font_id);
            // The note adapter already supplied its indexed horizontal slice.
            // Field input is capped by the field model.
            for glyph in &run.glyphs {
                let shift = shifts.at(self.row, self.start + glyph.index);
                let origin = shift.map_or(self.origin, |s| {
                    self.origin + point(gpui::px(s.x), gpui::px(s.y))
                });
                let x = origin.x + glyph.position.x;
                if x + margin < clip.start || x - margin > clip.end {
                    continue;
                }
                let middle = point(x + line.font_size * 0.3, origin.y + self.height * 0.5);
                let alpha = if glyph.is_emoji {
                    1.
                } else {
                    let strength = if strong {
                        1.
                    } else {
                        shift.map_or(1., |s| s.opacity)
                    };
                    strength * self.fade.opacity(middle)
                };
                if alpha <= 0. {
                    continue;
                }
                if parts
                    .last()
                    .is_none_or(|(at, a, _)| *at != origin || *a != alpha)
                {
                    parts.push((
                        origin,
                        alpha,
                        LineLayout {
                            font_size: line.font_size,
                            width: line.width,
                            ascent: line.ascent,
                            descent: line.descent,
                            len: line.len,
                            runs: Vec::new(),
                        },
                    ));
                }
                let runs = &mut parts.last_mut().expect("visible span").2.runs;
                if runs.last().is_none_or(|last| last.font_id != run.font_id) {
                    runs.push(gpui::ShapedRun {
                        font_id: run.font_id,
                        glyphs: Default::default(),
                    });
                }
                runs.last_mut()
                    .expect("font run")
                    .glyphs
                    .push(glyph.clone());
            }
        }
        parts
            .into_iter()
            .map(|(origin, alpha, layout)| (origin, alpha, Arc::new(layout)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;
    use pell_design::SOURCE_LINE_HEIGHT as HEIGHT;
    #[test]
    fn shifted_spans_keep_cluster_order_emoji_and_high_contrast_ink() {
        use crate::caret::settle::Placement;
        use pell_design::caret::motion::{Cause, Edit, Motion, Reflow, Selected, Target};
        use std::time::Duration;
        let mut line = crate::caret::visual::tests::shape(
            4,
            32.,
            &[&[(0, 0.), (1, 8.), (1, 9.)], &[(2, 16.), (3, 24.)]],
        );
        let mut glyphs = std::mem::take(&mut line.runs[1].glyphs).into_vec();
        glyphs[0].is_emoji = true;
        line.runs[1].glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        let target = || Target {
            active: true,
            head: None,
            selection: Selected::default(),
        };
        let mut motion = Motion::default();
        motion.update(target(), Cause::Navigate, Duration::ZERO);
        motion.update(
            target(),
            Cause::Edit(Edit {
                removed: 0,
                inserted: 2,
                line_break: false,
                reflow: Some(Reflow {
                    before: [8., 0.],
                    after: [24., 0.],
                    rows: 1,
                    right_to_left: false,
                }),
            }),
            Duration::ZERO,
        );
        let shifts = Shifts {
            placement: &Placement {
                first: 0,
                bytes: 1..3,
                ..Default::default()
            },
            settling: motion
                .sample(Duration::from_millis(12))
                .settle
                .expect("reflow"),
        };
        let mut row = MovingLine {
            line: &line,
            origin: Point::default(),
            row: 0,
            start: 0,
            height: px(20.),
            palette: Palette::for_scheme(crate::ColorScheme::Light),
            fade: ButtonFade::default(),
        };
        let mut parts = row.parts(&shifts, px(0.)..px(40.), |_| px(20.));
        retain_spans(&shifts, 0, &mut parts);
        let mut again = row.parts(&shifts, px(0.)..px(40.), |_| px(20.));
        retain_spans(&shifts, 0, &mut again);
        assert!(Arc::ptr_eq(&parts[0].2, &again[0].2));
        assert_eq!(parts.len(), 4);
        assert!(parts[1].1 < 1.);
        assert_eq!(parts[1].0, parts[2].0);
        assert_eq!(parts[2].1, 1.);
        let indices: Vec<_> = parts
            .iter()
            .flat_map(|(_, _, line)| &line.runs)
            .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.index))
            .collect();
        assert_eq!(indices, [0, 1, 1, 2, 3]);
        row.palette.theme.borders = BorderPolicy::HighContrast;
        let strong = row.parts(&shifts, px(0.)..px(40.), |_| px(20.));
        assert!(strong.iter().all(|(_, a, _)| *a == 1.));
        assert_eq!(strong[1].0, parts[1].0);
    }

    #[test]
    fn rows_beside_the_window_buttons_dim_by_place_in_every_direction() {
        use gpui::{ShapedGlyph, ShapedRun};
        const COUNT: usize = 90;
        let fade = ButtonFade::at(px(740.));
        let origin = point(px(4.), px(20.));
        let everything = px(-1000.)..px(5000.);
        // The byte index of each glyph from left to right, two bytes apiece.
        let row = |index: &dyn Fn(usize) -> usize| LineLayout {
            font_size: px(14.),
            ascent: px(13.),
            descent: px(3.),
            len: 2 * COUNT,
            runs: (0..COUNT)
                .collect::<Vec<_>>()
                .chunks(30)
                .enumerate()
                .map(|(run, places)| ShapedRun {
                    font_id: FontId(run),
                    glyphs: places
                        .iter()
                        .map(|&i| ShapedGlyph {
                            id: GlyphId(i as u32),
                            position: point(px(8. * i as f32), px((i % 3) as f32)),
                            index: 2 * index(i),
                            is_emoji: i == 40,
                        })
                        .collect(),
                })
                .collect(),
            ..Default::default()
        };
        let dim = |line: &LineLayout, clip: Range<Pixels>| {
            dimmed_glyphs(line, origin, px(HEIGHT), clip, fade, |_| px(20.)).collect::<Vec<_>>()
        };
        let left_to_right = dim(&row(&|i| i), everything.clone());
        assert_eq!(left_to_right.len(), COUNT);
        for (i, glyph) in left_to_right.iter().enumerate() {
            // The same place GPUI derives for an unwrapped, left-aligned line.
            let x = origin.x + px(8. * i as f32);
            let y = origin.y + px((HEIGHT - 16.) / 2. + 13. + (i % 3) as f32);
            assert_eq!(
                (glyph.at, glyph.id, glyph.font, glyph.emoji),
                (point(x, y), GlyphId(i as u32), FontId(i / 30), i == 40)
            );
        }
        let faintest = |glyphs: &[DimmedGlyph]| glyphs.iter().map(|g| g.opacity).fold(1., f32::min);
        assert!(faintest(&left_to_right) < 0.2);
        // Dimming is local: it starts, eases and ends within the row.
        assert!(left_to_right[20..].iter().all(|glyph| glyph.opacity == 1.));
        for pair in left_to_right.windows(2) {
            assert!((pair[1].opacity - pair[0].opacity).abs() < 0.5);
        }
        // Hebrew or Arabic, then a reversed middle run, then reversed runs.
        let orders: [&dyn Fn(usize) -> usize; 3] = [
            &|i| COUNT - 1 - i,
            &|i| if i / 30 == 1 { 89 - i } else { i },
            &|i| (2 - i / 30) * 30 + i % 30,
        ];
        for order in orders {
            assert_eq!(dim(&row(order), everything.clone()), left_to_right);
        }
        // A long row only considers what can show.
        let shown = dim(&row(&|i| COUNT - 1 - i), px(100.)..px(200.));
        assert_eq!(shown, left_to_right[10..25]);
        assert!(!fade.reaches(px(90.), px(90. + HEIGHT)));
        assert!(!ButtonFade::default().reaches(px(20.), px(20. + HEIGHT)));
    }
}
