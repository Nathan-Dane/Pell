use gpui::{
    IntoElement, LineCap, LineJoin, PathBuilder, PathStyle, StrokeOptions, canvas, point,
    prelude::*, px, rgb,
};

type Vertex = (f32, f32);

/// Marks in a 24 unit box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Glyph {
    Note,
    New,
    Folder,
    Duplicate,
    Back,
    Find,
    Clear,
    Sort,
    Open,
    Closed,
    Table,
    Log,
    Data,
    Settings,
    Code,
    Link,
    Warning,
    Check,
    Options,
    Widen,
    Shrink,
}

/// Data's left brace. The right one mirrors it.
const BRACE: [[Vertex; 3]; 4] = [
    [(9., 3.), (6., 3.), (6., 6.)],
    [(6., 9.), (6., 12.), (3., 12.)],
    [(3., 12.), (6., 12.), (6., 15.)],
    [(6., 18.), (6., 21.), (9., 21.)],
];

impl Glyph {
    /// The icon for a file name, by its extension.
    pub(crate) fn for_file(name: &str) -> Self {
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let is = |known: &str| extension.eq_ignore_ascii_case(known);
        if is("csv") || is("tsv") {
            Self::Table
        } else if is("json") {
            Self::Data
        } else if is("log") {
            Self::Log
        } else if is("toml") {
            Self::Settings
        } else if is("js") {
            Self::Code
        } else {
            Self::Note
        }
    }

    /// Curves as a start, control and end point.
    fn curves(self) -> Vec<[Vertex; 3]> {
        let mirror = |curve: [Vertex; 3]| curve.map(|(x, y)| (24. - x, y));
        match self {
            Self::Data => BRACE.into_iter().chain(BRACE.map(mirror)).collect(),
            _ => Vec::new(),
        }
    }

    /// Circles as a center and radius.
    fn circles(self) -> &'static [(Vertex, f32)] {
        match self {
            Self::Find => &[((10., 10.), 7.)],
            Self::Settings => &[((9., 7.), 2.), ((15., 17.), 2.)],
            _ => &[],
        }
    }

    fn weight(self) -> f32 {
        match self {
            Self::Options => 4.,
            _ => 1.75,
        }
    }

    pub(crate) fn element(self, side: f32, ink: u32) -> impl IntoElement {
        let lines: &'static [&'static [Vertex]] = match self {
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
            Self::Find => &[&[(15., 15.), (21., 21.)]],
            Self::Clear => &[&[(6., 6.), (18., 18.)], &[(6., 18.), (18., 6.)]],
            Self::Sort => &[
                &[(3., 5.), (14., 5.)],
                &[(3., 10.), (11., 10.)],
                &[(3., 15.), (8., 15.)],
                &[(17., 7.), (17., 20.)],
                &[(13., 16.), (17., 20.), (21., 16.)],
            ],
            Self::Open => &[&[(7., 10.), (12., 15.), (17., 10.)]],
            Self::Closed => &[&[(9., 5.), (16., 12.), (9., 19.)]],
            Self::Table => &[
                &[(3., 4.), (21., 4.), (21., 20.), (3., 20.), (3., 4.)],
                &[(3., 9.), (21., 9.)],
                &[(3., 14.), (21., 14.)],
                &[(10., 9.), (10., 20.)],
            ],
            Self::Log => &[
                &[(3., 5.), (21., 5.)],
                &[(3., 10.), (16., 10.)],
                &[(3., 15.), (21., 15.)],
                &[(3., 20.), (13., 20.)],
            ],
            Self::Data => &[
                &[(6., 6.), (6., 9.)],
                &[(6., 15.), (6., 18.)],
                &[(18., 6.), (18., 9.)],
                &[(18., 15.), (18., 18.)],
            ],
            Self::Settings => &[
                &[(3., 7.), (7., 7.)],
                &[(11., 7.), (21., 7.)],
                &[(3., 17.), (13., 17.)],
                &[(17., 17.), (21., 17.)],
            ],
            Self::Code => &[
                &[(8., 7.), (3., 12.), (8., 17.)],
                &[(16., 7.), (21., 12.), (16., 17.)],
            ],
            Self::Link => &[&[(5., 19.), (19., 5.)], &[(7., 5.), (19., 5.), (19., 17.)]],
            Self::Warning => &[
                &[(12., 3.), (2., 20.), (22., 20.), (12., 3.)],
                &[(12., 9.), (12., 13.)],
                &[(12., 16.), (12., 16.5)],
            ],
            Self::Check => &[&[(4., 12.), (9., 17.), (20., 6.)]],
            Self::Options => &[
                &[(5., 12.), (5.1, 12.)],
                &[(12., 12.), (12.1, 12.)],
                &[(19., 12.), (19.1, 12.)],
            ],
            Self::Widen => &[
                &[(4., 10.), (4., 4.), (10., 4.)],
                &[(14., 4.), (20., 4.), (20., 10.)],
                &[(20., 14.), (20., 20.), (14., 20.)],
                &[(10., 20.), (4., 20.), (4., 14.)],
            ],
            Self::Shrink => &[
                &[(10., 4.), (10., 10.), (4., 10.)],
                &[(14., 4.), (14., 10.), (20., 10.)],
                &[(14., 20.), (14., 14.), (20., 14.)],
                &[(10., 20.), (10., 14.), (4., 14.)],
            ],
        };
        let (curves, circles) = (self.curves(), self.circles());
        let scale = side / 24.;
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |(x, y)| bounds.origin + point(px(x * scale), px(y * scale));
                let width = self.weight() * scale;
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
                for [from, control, to] in curves {
                    path.move_to(at(from));
                    path.curve_to(at(to), at(control));
                }
                for &((x, y), radius) in circles {
                    let (left, right) = (at((x - radius, y)), at((x + radius, y)));
                    let radii = point(px(radius * scale), px(radius * scale));
                    path.move_to(left);
                    path.arc_to(radii, px(0.), false, true, right);
                    path.arc_to(radii, px(0.), false, true, left);
                }
                window.paint_path(path.build().expect("fixed file glyph"), rgb(ink));
            },
        )
        .size(px(side))
        .flex_none()
    }
}

#[test]
fn a_file_name_picks_its_icon_by_the_last_extension() {
    for (name, expected) in [
        ("Stops.CSV", Glyph::Table),
        ("Stops.tsv", Glyph::Table),
        ("Travel.toml", Glyph::Settings),
        ("Transit.log", Glyph::Log),
        ("Route.json", Glyph::Data),
        ("Trail.js", Glyph::Code),
        ("Lake Sils.md", Glyph::Note),
        ("notes.json.bak", Glyph::Note),
        ("json", Glyph::Note),
        ("", Glyph::Note),
    ] {
        assert_eq!(Glyph::for_file(name), expected, "{name}");
    }
}
