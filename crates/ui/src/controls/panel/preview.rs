//! Miniatures use the same resolved fills, rules, marks and ink as the grid.
use crate::Palette;
use gpui::{Bounds, Pixels, Window, canvas, fill, outline, point, prelude::*, px, rgba, size};
use pell_design::appearance::{BorderPolicy, ColorScheme};
use pell_views::table_style::{
    Decoration, Edge, HeaderLine, Paint, Pattern, Pieces, Preview, Rule, Style, Surface, Theme,
};

pub(crate) fn table(style: &Style, p: Palette) -> impl IntoElement + use<> {
    let theme = Theme {
        dark: p.theme.scheme == ColorScheme::Dark,
        contrast: p.theme.borders == BorderPolicy::HighContrast,
    };
    let preview = style.preview(theme);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let [left, top, w, h] = Preview::VIEW_BOX;
            let scale = (f32::from(bounds.size.width) / w).min(f32::from(bounds.size.height) / h);
            if scale <= 0. {
                return;
            }
            let origin =
                bounds.center() - point(px((left + w / 2.) * scale), px((top + h / 2.) * scale));
            let mut pen = Pen {
                window,
                origin,
                scale,
            };
            let m = preview.metrics;
            let pieces = preview.grid.pieces();
            let (edge, rule) = preview.grid.outline();
            for r in 0..5 {
                for c in 0..3 {
                    let Some((cell, glyph)) = preview.cell(r, c, p.card) else {
                        continue;
                    };
                    let [l, t, right, b] = m.insets(pieces, r == 0, true, c == 0, c == 2);
                    let x = Preview::X[c] + l;
                    let y = Preview::Y[r] + t;
                    let w = Preview::X[c + 1] - x - right;
                    let h = Preview::Y[r + 1] - y - b;
                    let piece = match pieces {
                        Pieces::Whole => [0., 0., 58., 39.],
                        Pieces::Header if r == 0 => [0., 0., 58., h],
                        Pieces::Header => [0., 9. + m.gap, 58., 30. - m.gap],
                        Pieces::Rows => [0., y, 58., h],
                        Pieces::Cells => [x, y, w, h],
                    };
                    let [a, d, width, height] = piece;
                    let radius = m.radius.min(height / 2.).min(width / 2.);
                    if x == a && y == d {
                        if preview.grid.surface() == Surface::Raised {
                            pen.rect(
                                [a, d + 1., width, height],
                                radius,
                                Paint {
                                    rgb: 0,
                                    alpha: 0.14,
                                },
                            );
                        }
                        if let Some(face) = cell.face {
                            pen.rect(piece, radius, face);
                        }
                    }
                    let corners = gpui::Corners {
                        top_left: x == a && y == d,
                        top_right: x + w == a + width && y == d,
                        bottom_left: x == a && y + h == d + height,
                        bottom_right: x + w == a + width && y + h == d + height,
                    }
                    .map(|on| px(if *on { radius * scale } else { 0. }));
                    let heat = match cell.decoration {
                        Some(Decoration::Heat(q)) => Some(q),
                        _ => None,
                    };
                    for paint in [cell.band, cell.accent, heat].into_iter().flatten() {
                        pen.window.paint_quad(
                            fill(pen.bounds([x, y, w, h]), color(paint)).corner_radii(corners),
                        );
                    }
                    if let Some(Decoration::Bar { from, to, paint }) = cell.decoration
                        && let Some([dx, dy, bw, bh, rad]) =
                            m.bar(from, to, w, h, scale * pen.window.scale_factor())
                    {
                        pen.rect([x + dx, y + dy, bw, bh], rad, paint);
                    }
                    if let Some(g) = glyph {
                        pen.rect([g.x, g.y, g.width, Preview::GLYPH_HEIGHT], 0.95, g.paint);
                    }
                    if let Some(q) = cell.below {
                        if q.pattern == Pattern::Dotted && pieces != Pieces::Cells {
                            if c == 2 {
                                pen.line(0., y + h, 58., false, q);
                            }
                        } else {
                            pen.line(x, y + h, w, false, q);
                        }
                    }
                    if let Some(q) = cell.right {
                        pen.line(x + w, y, h, true, q);
                    }
                    if let Some(q) = rule
                        && edge == Edge::Frame
                        && x + w == a + width
                        && (y + h - d - height).abs() < 0.01
                    {
                        let stroke = if q.kind == HeaderLine::Thick {
                            1.5
                        } else {
                            0.75
                        };
                        for inset in [0., 2.].into_iter().take(if q.kind == HeaderLine::Double {
                            2
                        } else {
                            1
                        }) {
                            pen.window.paint_quad(
                                outline(
                                    pen.bounds([
                                        a + inset,
                                        d + inset,
                                        width - 2. * inset,
                                        height - 2. * inset,
                                    ]),
                                    color(q.paint),
                                    Default::default(),
                                )
                                .corner_radii(px((radius - inset).max(0.) * scale))
                                .border_widths(px(stroke * scale)),
                            );
                        }
                    }
                }
            }
            if let Some(q) = rule
                && matches!(edge, Edge::Top | Edge::Both)
            {
                pen.line(0., 0., 58., false, q);
                if edge == Edge::Both {
                    pen.line(0., 39., 58., false, q);
                }
            }
        },
    )
    .w_full()
    .h(px(60.))
}

fn color(p: Paint) -> gpui::Rgba {
    rgba((p.rgb << 8) | (255. * p.alpha).round() as u32)
}
struct Pen<'a> {
    window: &'a mut Window,
    origin: gpui::Point<Pixels>,
    scale: f32,
}
impl Pen<'_> {
    fn bounds(&self, [x, y, w, h]: [f32; 4]) -> Bounds<Pixels> {
        Bounds::new(
            self.origin + point(px(x * self.scale), px(y * self.scale)),
            size(px(w * self.scale), px(h * self.scale)),
        )
    }
    fn rect(&mut self, box_: [f32; 4], radius: f32, p: Paint) {
        self.window
            .paint_quad(fill(self.bounds(box_), color(p)).corner_radii(px(radius * self.scale)));
    }
    fn line(&mut self, x: f32, y: f32, len: f32, vertical: bool, q: Rule) {
        let double = q.kind == HeaderLine::Double;
        let width = if double {
            0.75
        } else {
            q.thickness(0.75, self.window.scale_factor() * self.scale)
        };
        let [dash, gap] = if !vertical && q.pattern == Pattern::Dotted {
            [width, (4. / self.scale - width).max(0.)]
        } else {
            q.dash().unwrap_or([len, 0.])
        };
        let mut at = if q.kind == HeaderLine::Split { 1.5 } else { 0. };
        let end = len - at;
        while at < end {
            let run = dash.max(width).min(end - at);
            for offset in [-1., 1.].into_iter().take(if double { 2 } else { 1 }) {
                let cross = if double { offset } else { 0. } - width / 2.;
                let bounds = if vertical {
                    [x + cross, y + at, width, run]
                } else {
                    [x + at, y + cross, run, width]
                };
                self.rect(
                    bounds,
                    if q.pattern == Pattern::Dotted {
                        width / 2.
                    } else {
                        0.
                    },
                    q.paint,
                );
            }
            at += dash.max(width) + gap;
        }
    }
}
