use gpui::{
    IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions, canvas, point,
    prelude::*, px, rgb,
};

#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Note,
    New,
    Folder,
    Duplicate,
    Back,
    Filter,
}

impl Glyph {
    pub(super) fn element(self, side: f32, ink: u32) -> impl IntoElement {
        let lines: &[&[(f32, f32)]] = match self {
            Self::Note => &[
                &[
                    (5., 3.),
                    (15., 3.),
                    (19., 7.),
                    (19., 21.),
                    (5., 21.),
                    (5., 3.),
                ],
                &[(14., 3.), (14., 8.), (19., 8.)],
                &[(9., 12.), (15., 12.)],
                &[(9., 16.), (13., 16.)],
            ],
            Self::New => &[
                &[(5., 3.), (15., 3.), (19., 7.), (19., 12.)],
                &[(14., 3.), (14., 8.), (19., 8.)],
                &[(5., 3.), (5., 21.), (11., 21.)],
                &[(17., 14.), (17., 22.)],
                &[(13., 18.), (21., 18.)],
            ],
            Self::Folder => &[
                &[
                    (2., 5.),
                    (10., 5.),
                    (12., 8.),
                    (22., 8.),
                    (20., 20.),
                    (3., 20.),
                    (2., 5.),
                ],
                &[(3., 10.), (21., 10.)],
            ],
            Self::Duplicate => &[
                &[(9., 9.), (21., 9.), (21., 21.), (9., 21.), (9., 9.)],
                &[(15., 6.), (15., 3.), (3., 3.), (3., 15.), (6., 15.)],
            ],
            Self::Back => &[&[(15., 5.), (8., 12.), (15., 19.)]],
            Self::Filter => &[
                &[
                    (10., 3.),
                    (13.5, 3.9),
                    (16.1, 6.5),
                    (17., 10.),
                    (16.1, 13.5),
                    (13.5, 16.1),
                    (10., 17.),
                    (6.5, 16.1),
                    (3.9, 13.5),
                    (3., 10.),
                    (3.9, 6.5),
                    (6.5, 3.9),
                    (10., 3.),
                ],
                &[(15., 15.), (21., 21.)],
            ],
        };
        let scale = side / 24.;
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |(x, y)| bounds.origin + point(px(x * scale), px(y * scale));
                let width = 1.75 * scale;
                let mut path =
                    PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(StrokeOptions {
                        line_width: width,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Default::default()
                    }));
                for vertices in lines {
                    let (first, rest) = vertices.split_first().expect("nonempty stroke");
                    path.move_to(at(*first));
                    for &vertex in rest {
                        path.line_to(at(vertex));
                    }
                }
                window.paint_path(path.build().expect("fixed file glyph"), rgb(ink));
            },
        )
        .size(px(side))
        .flex_none()
    }
}
