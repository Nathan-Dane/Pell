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

    pub fn name(self) -> &'static str {
        match self {
            Self::Plain => "Plain",
            Self::Quiet => "Quiet",
            Self::Card => "Card",
            Self::Academic => "Academic",
            Self::Index => "Index",
            Self::Striped => "Striped",
            Self::Columns => "Columns",
            Self::Strips => "Strips",
            Self::Grid => "Grid",
            Self::Squares => "Squares",
            Self::Editorial => "Editorial",
            Self::Ledger => "Ledger",
            Self::Bold => "Bold",
            Self::Bars => "Bars",
            Self::Heat => "Heat map",
        }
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
