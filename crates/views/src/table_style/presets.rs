use super::*;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Preset {
    #[default]
    Plain,
    Quiet,
    Card,
    Academic,
    Index,
    Striped,
    Columns,
    Strips,
    Grid,
    Squares,
    Editorial,
    Ledger,
    Bold,
    Bars,
    Heat,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum TileGroup {
    Yours,
    Simple,
    Lines,
    Filled,
}

pub(crate) struct Metadata {
    pub key: &'static str,
    pub group: TileGroup,
    name: &'static str,
    position: u8,
}

impl Preset {
    pub const ALL: [Self; 15] = [
        Self::Plain,
        Self::Quiet,
        Self::Card,
        Self::Academic,
        Self::Index,
        Self::Striped,
        Self::Columns,
        Self::Strips,
        Self::Grid,
        Self::Squares,
        Self::Editorial,
        Self::Ledger,
        Self::Bold,
        Self::Bars,
        Self::Heat,
    ];

    pub(crate) fn metadata(self) -> Metadata {
        use TileGroup::*;
        let (key, name, group, position) = match self {
            Self::Plain => ("plain", "Plain", Simple, 0),
            Self::Quiet => ("quiet", "Quiet", Simple, 1),
            Self::Card => ("card", "Card", Simple, 2),
            Self::Academic => ("academic", "Academic", Lines, 3),
            Self::Index => ("index", "Index", Lines, 4),
            Self::Grid => ("grid", "Grid", Lines, 5),
            Self::Squares => ("squares", "Squares", Lines, 6),
            Self::Editorial => ("editorial", "Editorial", Lines, 7),
            Self::Ledger => ("ledger", "Ledger", Lines, 8),
            Self::Striped => ("striped", "Striped", Filled, 9),
            Self::Strips => ("strips", "Strips", Filled, 10),
            Self::Columns => ("columns", "Columns", Filled, 11),
            Self::Bold => ("bold", "Bold", Filled, 12),
            Self::Bars => ("bars", "Bars", Filled, 13),
            Self::Heat => ("heat", "Heat map", Filled, 14),
        };
        Metadata {
            key,
            name,
            group,
            position,
        }
    }

    pub fn name(self) -> &'static str {
        self.metadata().name
    }

    pub(crate) fn panel_order() -> [Self; Self::ALL.len()] {
        let mut presets = Self::ALL;
        presets.sort_unstable_by_key(|p| {
            let m = p.metadata();
            (m.group, m.position)
        });
        presets
    }

    pub fn style(self) -> Style {
        let row = Text {
            font: Font::Sans,
            weight: Weight::Regular,
            italic: false,
            underline: false,
            case: Case::Typed,
            size: 13,
            ink: Ink::Normal,
            align: Align::Left,
        };
        let mut s = Style {
            head: Text {
                weight: Weight::Bold,
                align: Align::Column,
                ..row.clone()
            },
            row,
            number: Overrides::default(),
            pinned: Overrides::default(),
            total: Overrides::default(),
            places: Places::Auto,
            numbers: Numbers::Plain,
            header: Header::None,
            pinned_fill: Accent::None,
            total_fill: Accent::None,
            total_line: TotalLine::Thin,
            fill: Fill::None,
            fill_shade: Shade::Quiet,
            rows: RowLines::None,
            columns: ColumnLines::None,
            header_line: HeaderLine::None,
            pattern: Pattern::Solid,
            line_shade: Shade::Quiet,
            edge: Edge::None,
            stroke: Stroke::Thin,
            surface: Surface::None,
            pieces: Pieces::Whole,
            corners: Corners::Square,
        };
        use Preset::*;
        if matches!(self, Quiet | Card | Strips | Bars | Heat) {
            s.head.weight = Weight::Regular;
            s.head.ink = Ink::Quiet;
            s.pinned.ink = Some(Ink::Normal);
            s.total.ink = Some(Ink::Normal);
            s.total.weight = Some(Weight::Bold);
        }
        if matches!(self, Index | Editorial) {
            s.head.case = Case::Upper;
            s.head.size = 11;
            s.head.ink = Ink::Quiet;
            for text in [&mut s.pinned, &mut s.total] {
                text.ink = Some(Ink::Normal);
                text.case = Some(Case::Typed);
                text.size = Some(13);
            }
        }
        if matches!(self, Index | Editorial | Ledger | Bars | Heat) {
            s.number.align = Some(Align::Right)
        }
        match self {
            Plain => {
                s.rows = RowLines::All;
                s.header_line = HeaderLine::Thin
            }
            Quiet => s.rows = RowLines::Fifth,
            Card => {
                s.rows = RowLines::All;
                s.columns = ColumnLines::Pinned;
                s.surface = Surface::Raised;
                s.corners = Corners::Large
            }
            Academic => {
                s.edge = Edge::Both;
                s.stroke = Stroke::Thick;
                s.header_line = HeaderLine::Thin;
                s.rows = RowLines::Fifth
            }
            Index => {
                s.rows = RowLines::All;
                s.pattern = Pattern::Dotted;
                s.line_shade = Shade::Clear
            }
            Striped => {
                s.header = Header::Tint;
                s.fill = Fill::Alternate;
                s.columns = ColumnLines::Pinned;
                s.corners = Corners::Round
            }
            Columns => {
                s.fill = Fill::Columns;
                s.header_line = HeaderLine::Split;
                s.corners = Corners::Round
            }
            Strips => {
                s.pieces = Pieces::Rows;
                s.surface = Surface::Pale;
                s.pinned_fill = Accent::Soft;
                s.pinned.weight = Some(Weight::Bold);
                s.corners = Corners::Round
            }
            Grid | Squares => {
                s.rows = RowLines::All;
                s.columns = ColumnLines::All;
                s.edge = Edge::Frame;
                if self == Grid {
                    s.header = Header::Tint;
                    s.pinned_fill = Accent::Match;
                    s.surface = Surface::Pale;
                    s.corners = Corners::Soft
                } else {
                    s.head.weight = Weight::Regular;
                    s.total.weight = Some(Weight::Bold)
                }
            }
            Editorial => {
                s.apply(Change::Font(Font::Serif));
                s.edge = Edge::Top;
                s.stroke = Stroke::Thick;
                s.header_line = HeaderLine::Thin;
                s.rows = RowLines::All
            }
            Ledger => {
                s.apply(Change::Font(Font::Mono));
                s.header = Header::Tint;
                s.fill = Fill::Alternate;
                s.columns = ColumnLines::All;
                s.edge = Edge::Frame;
                s.total_line = TotalLine::Double;
                s.corners = Corners::Soft
            }
            Bold => {
                s.header = Header::Solid;
                s.pinned_fill = Accent::Match;
                s.rows = RowLines::All;
                s.surface = Surface::Pale;
                s.corners = Corners::Round
            }
            Bars => {
                s.header_line = HeaderLine::Thin;
                s.numbers = Numbers::Bars;
                s.corners = Corners::Soft
            }
            Heat => {
                s.numbers = Numbers::Heat;
                s.pieces = Pieces::Cells;
                s.corners = Corners::Soft
            }
        }
        s
    }
}

impl Default for Style {
    fn default() -> Self {
        Preset::Plain.style()
    }
}
