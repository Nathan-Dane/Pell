//! Unwrapped lines shared by Source and read-only content.
use crate::viewport::ButtonFade;
use gpui::{
    App, DecorationRun, FontId, GlyphId, LineLayout, Pixels, Point, TextAlign, TextRun, Window,
    font, point, rgb,
};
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;
    use pell_design::SOURCE_LINE_HEIGHT as HEIGHT;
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
