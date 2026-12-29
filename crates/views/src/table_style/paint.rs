use super::*;

/// Body rows include any visible total. Suppress total when sorting or filtering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub columns: usize,
    pub rows: usize,
    pub header: bool,
    pub pins: usize,
    pub total: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Row {
    Header,
    Body(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Header,
    Row,
    Number,
    Pinned,
    Total,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Decoration {
    Bar { from: f32, to: f32, paint: Paint },
    Heat(Paint),
}

/// Paint the face once per piece. Clip bands, accents, marks and rules
/// to the piece, then stroke the frame. Text belongs above those layers.
#[derive(Debug)]
pub struct CellPaint<'a> {
    pub role: Role,
    pub text: &'a Text,
    pub align: Align,
    pub ink: Paint,
    pub face: Option<Paint>,
    pub band: Option<Paint>,
    pub accent: Option<Paint>,
    pub decoration: Option<Decoration>,
    pub below: Option<Rule>,
    pub right: Option<Rule>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule {
    pub paint: Paint,
    pub pattern: Pattern,
    pub kind: HeaderLine,
}

impl Rule {
    pub fn dash(self) -> Option<[f32; 2]> {
        match self.pattern {
            Pattern::Solid => None,
            Pattern::Dashed => Some([4., 3.]),
            Pattern::Dotted => Some([0., 4.]),
        }
    }
    /// Logical thickness, snapped at the target scale. Double rules have
    /// one hairline at each end of this extent. Dots use round caps.
    pub fn thickness(self, unit: f32, dpr: f32) -> f32 {
        let px = |n: f32| (n * unit * dpr).round().max(1.) / dpr;
        match self.kind {
            HeaderLine::None => 0.,
            HeaderLine::Thin if self.pattern == Pattern::Dotted => px(1.) * 1.35,
            HeaderLine::Thin => px(1.),
            HeaderLine::Thick => px(2.),
            HeaderLine::Double => 2. * px(1.) + px(2.),
            HeaderLine::Split => px(1.5),
        }
    }
}

impl Corners {
    pub fn radius(self, compact: bool) -> f32 {
        if compact {
            [0., 3., 5., 8.][self as usize]
        } else {
            [0., 5., 10., 16.][self as usize]
        }
    }
}

pub struct Resolved {
    style: Style,
    layout: Layout,
    palette: TablePalette,
    face: Option<Paint>,
    number: Text,
    pinned: Text,
    total: Text,
}

impl Style {
    /// Resolve linked fields once, using the same parent for editing, shaping and paint.
    pub fn resolved_text(&self, role: Role) -> Text {
        let (base, own) = self.text_source(role);
        own.map_or_else(|| base.clone(), |fields| fields.resolve(base))
    }

    pub(crate) fn text_source(&self, role: Role) -> (&Text, Option<&Overrides>) {
        match role {
            Role::Header => (&self.head, None),
            Role::Row => (&self.row, None),
            Role::Number => (&self.row, Some(&self.number)),
            Role::Pinned => (&self.head, Some(&self.pinned)),
            Role::Total => (&self.head, Some(&self.total)),
        }
    }

    pub fn resolve(&self, layout: Layout, theme: Theme) -> Resolved {
        self.resolve_with_palette(layout, theme.into())
    }

    pub fn resolve_with_palette(&self, mut layout: Layout, palette: TablePalette) -> Resolved {
        let mut s = self.clone();
        layout.pins = layout.pins.min(layout.columns.saturating_sub(1));
        layout.total &= layout.rows > 0;
        if layout.pins == 0 {
            s.pinned_fill = Accent::None;
            s.pinned = Overrides::default();
            if s.columns == ColumnLines::Pinned {
                s.columns = ColumnLines::None
            }
        }
        if !layout.total {
            s.total_fill = Accent::None;
            s.total_line = TotalLine::None;
            s.total = Overrides::default();
        }
        if layout.rows == 0 {
            s.pieces = Pieces::Whole
        }
        let v = s.visible();
        s.rows = v.rows;
        s.columns = v.columns;
        s.header_line = v.header_line;
        s.total_line = v.total_line;
        s.edge = v.edge;
        Resolved {
            layout,
            palette,
            face: palette.face(s.surface),
            number: s.resolved_text(Role::Number),
            pinned: s.resolved_text(Role::Pinned),
            total: s.resolved_text(Role::Total),
            style: s,
        }
    }
}

impl RowLines {
    fn draws(self, index: usize, remaining: usize) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Fifth => index % 5 == 4 && remaining > 1,
        }
    }
}

impl Resolved {
    pub(super) fn has_pinned_overrides(&self) -> bool {
        self.style.pinned != Overrides::default()
    }
    pub fn layout(&self) -> Layout {
        self.layout
    }
    pub fn pieces(&self) -> Pieces {
        self.style.pieces
    }
    pub fn surface(&self) -> Surface {
        self.style.surface
    }
    pub fn corners(&self) -> Corners {
        self.style.corners
    }
    pub fn text(&self, role: Role) -> &Text {
        match role {
            Role::Header => &self.style.head,
            Role::Row => &self.style.row,
            Role::Number => &self.number,
            Role::Pinned => &self.pinned,
            Role::Total => &self.total,
        }
    }
    pub fn ground(&self, role: Role) -> Ground {
        let s = &self.style;
        let row = if s.fill == Fill::None {
            Ground::Plain
        } else {
            Ground::Tint
        };
        let mark = match s.numbers {
            Numbers::Plain => None,
            Numbers::Bars => Some(Ground::Deep),
            Numbers::Heat => Some(Ground::Heat),
        };
        let head = match s.header {
            Header::None => Ground::Plain,
            Header::Tint => Ground::Tint,
            Header::Deep => Ground::Deep,
            Header::Solid => Ground::Solid,
        };
        let matched = if head == Ground::Plain {
            Ground::Tint
        } else {
            head
        };
        match role {
            Role::Header => head,
            Role::Row => row,
            Role::Number => mark.unwrap_or(row),
            Role::Pinned if s.pinned_fill == Accent::Match && head == Ground::Solid => {
                Ground::Solid
            }
            Role::Pinned => mark.unwrap_or(match s.pinned_fill {
                Accent::None => row,
                Accent::Soft => Ground::Tint,
                Accent::Match => matched,
            }),
            Role::Total => match s.total_fill {
                Accent::Match => matched,
                Accent::Soft => Ground::Tint,
                Accent::None if s.pinned_fill == Accent::Match && head == Ground::Deep => {
                    Ground::Deep
                }
                Accent::None if s.pinned_fill != Accent::None => Ground::Tint,
                Accent::None => row,
            },
        }
    }

    fn rule(&self, kind: HeaderLine) -> Option<Rule> {
        if kind == HeaderLine::None {
            return None;
        }
        let paint = if kind == HeaderLine::Thin && self.style.line_shade == Shade::Quiet {
            self.palette.line()
        } else {
            self.palette.end()
        };
        Some(Rule {
            paint,
            pattern: Pattern::Solid,
            kind,
        })
    }
    fn inner(&self, solid: bool) -> Rule {
        let s = &self.style;
        Rule {
            kind: HeaderLine::Thin,
            pattern: if solid { Pattern::Solid } else { s.pattern },
            paint: self.palette.inner(
                s.line_shade,
                s.pattern,
                s.columns == ColumnLines::All,
                solid,
            ),
        }
    }
    /// Top and bottom apply to the entire table. Frame applies per piece,
    /// except a separate unfilled header. Double frame inset is three units.
    pub fn outline(&self) -> (Edge, Option<Rule>) {
        let s = &self.style;
        let kind = match s.stroke {
            Stroke::Thin => HeaderLine::Thin,
            Stroke::Thick => HeaderLine::Thick,
            Stroke::Double => HeaderLine::Double,
        };
        let rule = match s.edge {
            Edge::None => None,
            Edge::Frame => Some(Rule {
                kind,
                paint: self.palette.line(),
                pattern: Pattern::Solid,
            }),
            _ => self.rule(kind),
        };
        (s.edge, rule)
    }
    pub fn bare_header(&self) -> bool {
        self.style.pieces != Pieces::Whole && self.style.header == Header::None
    }
    pub fn free_accents(&self) -> bool {
        self.style.surface == Surface::None
            && self.style.edge != Edge::Frame
            && self.style.fill == Fill::None
    }
    /// Above the total, including when it is the only body row.
    pub fn total_rule(&self) -> Option<(usize, Rule)> {
        let s = &self.style;
        let first = if s.pinned_fill != Accent::None && s.total_fill == Accent::None {
            self.layout.pins
        } else {
            0
        };
        let kind = match s.total_line {
            TotalLine::None => return None,
            TotalLine::Thin => HeaderLine::Thin,
            TotalLine::Double => HeaderLine::Double,
        };
        self.rule(kind).map(|rule| (first, rule))
    }
    fn below(&self, row: Row, pinned: bool) -> Option<Rule> {
        let s = &self.style;
        let Row::Body(i) = row else {
            if pinned && s.header != Header::None && s.pinned_fill == Accent::Match {
                return None;
            }
            return self.rule(s.header_line);
        };
        let left = self.layout.rows - i;
        if pinned && s.pinned_fill != Accent::None
            || !s.rows.draws(i, left)
            || left == 1
                && (s.surface != Surface::None
                    || matches!(s.edge, Edge::Frame | Edge::Both)
                    || s.total_fill != Accent::None)
            || left == 2 && (s.total_fill != Accent::None || s.total_line != TotalLine::None)
        {
            return None;
        }
        Some(self.inner(false))
    }
    fn right(&self, row: Row, c: usize, total: bool) -> Option<Rule> {
        let s = &self.style;
        let boundary = c + 1 == self.layout.pins;
        if c + 1 == self.layout.columns
            || s.columns == ColumnLines::None
            || s.columns == ColumnLines::Pinned && !boundary
        {
            return None;
        }
        if row == Row::Header {
            return Some(self.inner(s.header == Header::Solid));
        }
        if boundary && s.pinned_fill != Accent::None || total && s.total_fill != Accent::None {
            return None;
        }
        Some(self.inner(c < self.layout.pins && self.ground(Role::Pinned) == Ground::Solid))
    }

    /// Query only visible cells. Numeric is a column property, mark is
    /// optional per value. Pass the actual opaque canvas for contrast.
    pub fn cell(
        &self,
        row: Row,
        c: usize,
        numeric: bool,
        mark: Option<Mark>,
        canvas: u32,
    ) -> Option<CellPaint<'_>> {
        let s = &self.style;
        let l = self.layout;
        if c >= l.columns {
            return None;
        }
        let header = row == Row::Header;
        let index = match row {
            Row::Header if l.header => 0,
            Row::Body(i) if i < l.rows => i,
            _ => return None,
        };
        let total = !header && l.total && index + 1 == l.rows;
        let pinned = c < l.pins;
        let column = if numeric { Role::Number } else { Role::Row };
        let role = if header {
            Role::Header
        } else if total {
            Role::Total
        } else if pinned {
            Role::Pinned
        } else {
            column
        };
        let text = self.text(role);
        let align = if text.align == Align::Column {
            self.text(column).align
        } else {
            text.align
        };
        let face = if header && self.bare_header() {
            None
        } else if !self.palette.theme.dark && s.pieces == Pieces::Rows && s.surface == Surface::Pale
        {
            Some(self.palette.stripe(Shade::Quiet))
        } else {
            self.face
        };
        let accent = if header {
            self.palette.header(s.header)
        } else if total && s.total_fill != Accent::None {
            self.palette.accent(s.total_fill, s.header)
        } else if pinned {
            self.palette.accent(s.pinned_fill, s.header)
        } else {
            None
        };
        let start = if s.pinned_fill == Accent::None {
            0
        } else {
            l.pins
        };
        let striped = c >= start
            && !(total && s.total_fill != Accent::None)
            && match s.fill {
                Fill::None => false,
                Fill::All => !header,
                Fill::Alternate => !header && index % 2 == 1,
                Fill::Columns => {
                    (c - start) % 2 == 1
                        && (!header || s.header == Header::None && s.pieces == Pieces::Whole)
                }
            };
        let band = striped.then(|| self.palette.stripe(s.fill_shade));
        let solid = accent.is_some_and(|p| p.alpha == 1.);
        let mut decoration = if numeric
            && !header
            && !total
            && !solid
            && let Some(m) = mark
        {
            match s.numbers {
                Numbers::Plain => None,
                Numbers::Bars if m.from == m.to => None,
                Numbers::Bars => Some(Decoration::Bar {
                    from: m.from,
                    to: m.to,
                    paint: self.palette.bar(),
                }),
                Numbers::Heat => Some(Decoration::Heat(
                    self.palette
                        .slate(((0.05 + m.heat * 0.29) * 1000.).round() / 1000.),
                )),
            }
        } else {
            None
        };
        let mut bg = canvas;
        for layer in [face, band, accent].into_iter().flatten() {
            bg = layer.over(bg)
        }
        let ground = if solid {
            Ground::Solid
        } else {
            self.ground(role)
        };
        let ink = self.palette.ink(text.ink, ground);
        let ink = match &mut decoration {
            Some(Decoration::Bar { paint, .. }) => ink.over_bar(bg, paint),
            Some(Decoration::Heat(paint)) => ink.readable(paint.over(bg)),
            None => ink.readable(bg),
        };
        Some(CellPaint {
            role,
            text,
            align,
            face,
            band,
            accent,
            decoration,
            ink,
            below: self.below(row, pinned),
            right: self.right(row, c, total),
        })
    }
}

#[test]
fn fifth_rule_respects_pins_pieces_and_total() {
    let layout = Layout {
        rows: 11,
        columns: 3,
        pins: 1,
        total: true,
        header: true,
    };
    let mut style = Style {
        rows: RowLines::Fifth,
        pinned_fill: Accent::Soft,
        total_line: TotalLine::Thin,
        ..Style::default()
    };
    let visible = |s: &Style| {
        let r = s.resolve(layout, Theme::default());
        (0..11)
            .filter(|&i| {
                r.cell(Row::Body(i), 1, false, None, 0xffffff)
                    .expect("cell")
                    .below
                    .is_some()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(visible(&style), [4]);
    assert!(
        style
            .resolve(layout, Theme::default())
            .cell(Row::Body(4), 0, false, None, 0xffffff)
            .expect("pinned")
            .below
            .is_none()
    );
    style.pieces = Pieces::Rows;
    assert!(visible(&style).is_empty());
    style.apply(Change::Rows(RowLines::Fifth));
    assert_eq!(visible(&style), [4]);
    assert!(!RowLines::Fifth.draws(9, 1));
}
