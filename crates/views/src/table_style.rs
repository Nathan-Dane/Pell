//! Portable table appearance. Store values separately from their library name,
//! table data, display order, pin count, spacing and choice of header or total.
//!
//! ```
//! use pell_views::table_style::*;
//! let mut style = Preset::Ledger.style();
//! style.number.ink = Some(Ink::Green);
//! style.apply(Change::Fill(Fill::Columns));
//! let bytes = style.encode().expect("valid style");
//! let restored = Style::decode(&bytes).expect("saved style");
//! let grid = restored.resolve(Layout {
//!     columns: 3, rows: 4, header: true, pins: 1, total: false,
//! }, Theme::default());
//! let number = grid.cell(Row::Body(0), 2, true, None, 0xffffff).expect("visible cell");
//! assert_eq!(number.align, Align::Right);
//! ```

mod codec;
mod numbers;
mod paint;
mod palette;
mod presets;
mod preview;
#[cfg(test)]
mod tests;

pub use codec::{DecodeError, MAX_BYTES};
pub use numbers::*;
pub use paint::*;
pub use palette::*;
pub use presets::*;
pub use preview::*;

// Order is part of the v1 byte format. Append new choices, never reorder.
macro_rules! choices {
    ($($name:ident { $($item:ident $(= $tag:literal)?),+ })+) => {$(
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(u8)]
        pub enum $name { $($item $(= $tag)?),+ }
        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$item),+];
            fn read(input: &mut &[u8]) -> Result<Self, DecodeError> {
                let tag = codec::byte(input)?;
                Self::ALL.iter().copied().find(|value| *value as u8 == tag).ok_or(DecodeError::Invalid)
            }
        }
    )+}
}

choices! {
    Weight { Light, Regular, Bold, Heavy }
    Case { Typed, Upper, Lower }
    Ink { Normal, Quiet, Blue, Purple, Red, Orange, Gold, Green }
    Align { Left, Center, Right, Column }
    Places { Auto, Zero, One, Two, Three, Four }
    Numbers { Plain, Bars, Heat }
    Header { None, Tint, Deep, Solid }
    Accent { None, Soft, Match }
    Fill { None, Alternate, All, Columns }
    Shade { Quiet, Clear }
    RowLines { None = 0, All = 1, Fifth = 2 }
    ColumnLines { None, Pinned, All }
    Pattern { Solid, Dashed, Dotted }
    HeaderLine { None, Thin, Thick, Double, Split }
    TotalLine { None, Thin, Double }
    Edge { None, Top, Both, Frame }
    Stroke { Thin, Thick, Double }
    Corners { Square, Soft, Round, Large }
    Surface { None, Pale, Raised }
    Pieces { Whole, Header, Rows, Cells }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Font {
    Sans,
    Serif,
    Mono,
    Rounded,
    Family(String),
}

impl Case {
    /// Transform a bounded display run only. Editor offsets remain in the original text.
    pub fn display(self, run: &str) -> std::borrow::Cow<'_, str> {
        match self {
            Self::Typed => run.into(),
            Self::Upper => run.to_uppercase().into(),
            Self::Lower => run.to_lowercase().into(),
        }
    }
}

impl Weight {
    pub fn value(self) -> u16 {
        match self {
            Self::Light => 300,
            Self::Regular => 400,
            Self::Bold => 600,
            Self::Heavy => 800,
        }
    }
    pub fn available(self, light: bool, heavy: bool) -> Self {
        match self {
            Self::Light if !light => Self::Regular,
            Self::Heavy if !heavy => Self::Bold,
            _ => self,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Text {
    pub font: Font,
    pub weight: Weight,
    pub italic: bool,
    pub underline: bool,
    pub case: Case,
    /// Logical size at 100%, 10 through 18.
    pub size: u8,
    pub ink: Ink,
    pub align: Align,
}

/// None follows the parent, including through later edits.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Overrides {
    pub font: Option<Font>,
    pub weight: Option<Weight>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub case: Option<Case>,
    pub size: Option<u8>,
    pub ink: Option<Ink>,
    pub align: Option<Align>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Toggle {
    Bold,
    Italic,
    Underline,
}

impl Text {
    pub fn toggle(&mut self, switch: Toggle) {
        match switch {
            Toggle::Bold => {
                self.weight = if self.weight.value() >= 600 {
                    Weight::Regular
                } else {
                    Weight::Bold
                }
            }
            Toggle::Italic => self.italic = !self.italic,
            Toggle::Underline => self.underline = !self.underline,
        }
    }
    pub fn tracking_em(&self) -> f32 {
        if self.case == Case::Upper { 0.055 } else { 0. }
    }
}

impl Overrides {
    pub fn resolve(&self, parent: &Text) -> Text {
        Text {
            font: self.font.as_ref().unwrap_or(&parent.font).clone(),
            weight: self.weight.unwrap_or(parent.weight),
            italic: self.italic.unwrap_or(parent.italic),
            underline: self.underline.unwrap_or(parent.underline),
            case: self.case.unwrap_or(parent.case),
            size: self.size.unwrap_or(parent.size),
            ink: self.ink.unwrap_or(parent.ink),
            align: self.align.unwrap_or(parent.align),
        }
    }
    pub fn link_style(&mut self) {
        self.weight = None;
        self.italic = None;
        self.underline = None;
    }
    pub fn toggle(&mut self, parent: &Text, switch: Toggle) {
        let mut text = self.resolve(parent);
        text.toggle(switch);
        match switch {
            Toggle::Bold => self.weight = Some(text.weight),
            Toggle::Italic => self.italic = Some(text.italic),
            Toggle::Underline => self.underline = Some(text.underline),
        }
        if (text.weight, text.italic, text.underline)
            == (parent.weight, parent.italic, parent.underline)
        {
            self.link_style();
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Style {
    pub head: Text,
    pub row: Text,
    pub number: Overrides,
    pub pinned: Overrides,
    pub total: Overrides,
    pub places: Places,
    pub numbers: Numbers,
    pub header: Header,
    pub pinned_fill: Accent,
    pub total_fill: Accent,
    pub total_line: TotalLine,
    pub fill: Fill,
    pub fill_shade: Shade,
    pub rows: RowLines,
    pub columns: ColumnLines,
    pub header_line: HeaderLine,
    pub pattern: Pattern,
    pub line_shade: Shade,
    pub edge: Edge,
    pub stroke: Stroke,
    pub surface: Surface,
    pub pieces: Pieces,
    pub corners: Corners,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Font(Font),
    Edge(Edge),
    Stroke(Stroke),
    Fill(Fill),
    FillShade(Shade),
    Pattern(Pattern),
    LineShade(Shade),
    Rows(RowLines),
    Columns(ColumnLines),
    HeaderLine(HeaderLine),
    TotalLine(TotalLine),
    Corners(Corners),
    Pieces(Pieces),
}

/// Current control choices. Hidden values remain in Style for later reuse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Visible {
    pub edge: Edge,
    pub stroke: Option<Stroke>,
    pub rows: RowLines,
    pub columns: ColumnLines,
    pub header_line: HeaderLine,
    pub total_line: TotalLine,
    pub fill_shade: Option<Shade>,
    pub pattern: Option<Pattern>,
    pub line_shade: Option<Shade>,
    pub corners: Option<Corners>,
}

impl Pieces {
    fn separate_rows(self) -> bool {
        matches!(self, Self::Rows | Self::Cells)
    }
}

impl Style {
    pub fn common_font(&self) -> Option<&Font> {
        let f = &self.head.font;
        (&self.row.font == f
            && [&self.number, &self.pinned, &self.total]
                .iter()
                .all(|t| t.font.as_ref().is_none_or(|v| v == f)))
        .then_some(f)
    }
    fn bare(&self) -> bool {
        self.surface == Surface::None
            && self.edge != Edge::Frame
            && self.fill == Fill::None
            && self.numbers != Numbers::Heat
    }
    pub fn visible(&self) -> Visible {
        let split = self.pieces.separate_rows();
        let edge = if split && self.edge != Edge::Frame {
            Edge::None
        } else {
            self.edge
        };
        let rows = if split { RowLines::None } else { self.rows };
        let columns = if self.pieces == Pieces::Cells {
            ColumnLines::None
        } else {
            self.columns
        };
        let total_line = if split {
            TotalLine::None
        } else {
            self.total_line
        };
        let header_line = if self.pieces != Pieces::Whole && self.header != Header::None {
            HeaderLine::None
        } else {
            self.header_line
        };
        let inner = rows != RowLines::None || columns != ColumnLines::None;
        let thin = header_line == HeaderLine::Thin
            || total_line == TotalLine::Thin
            || (matches!(edge, Edge::Top | Edge::Both) && self.stroke == Stroke::Thin);
        let bare = self.bare()
            && self.header == Header::None
            && self.pinned_fill == Accent::None
            && self.total_fill == Accent::None;
        Visible {
            edge,
            stroke: (edge != Edge::None).then_some(self.stroke),
            rows,
            columns,
            header_line,
            total_line,
            fill_shade: (self.fill != Fill::None).then_some(self.fill_shade),
            pattern: inner.then_some(self.pattern),
            line_shade: (inner || thin).then_some(self.line_shade),
            corners: (!bare).then_some(self.corners),
        }
    }

    /// Apply a control choice and its prerequisites as one edit. Independent
    /// choices (e.g. surface and text fields) can be assigned directly.
    pub fn apply(&mut self, change: Change) {
        let v = self.visible();
        let split = self.pieces.separate_rows();
        let whole = match change {
            Change::Font(f) => {
                self.head.font = f.clone();
                self.row.font = f;
                self.number.font = None;
                self.pinned.font = None;
                self.total.font = None;
                false
            }
            Change::Edge(e) => {
                self.edge = e;
                self.stroke = if e == Edge::None {
                    Stroke::Thin
                } else {
                    v.stroke.unwrap_or(Stroke::Thin)
                };
                split && matches!(e, Edge::Top | Edge::Both)
            }
            Change::Stroke(w) => {
                self.stroke = w;
                self.edge = if v.edge == Edge::None {
                    Edge::Frame
                } else {
                    v.edge
                };
                false
            }
            Change::Fill(f) => {
                self.fill = f;
                false
            }
            Change::FillShade(q) => {
                self.fill_shade = q;
                if self.fill == Fill::None {
                    self.fill = Fill::Alternate
                }
                false
            }
            Change::Pattern(p) => {
                self.pattern = p;
                if v.pattern.is_none() {
                    self.rows = RowLines::All
                }
                split && v.pattern.is_none()
            }
            Change::LineShade(q) => {
                self.line_shade = q;
                if v.line_shade.is_none() {
                    self.rows = RowLines::All
                }
                split && v.line_shade.is_none()
            }
            Change::Rows(r) => {
                self.rows = r;
                split && r != RowLines::None
            }
            Change::Columns(c) => {
                self.columns = c;
                self.pieces == Pieces::Cells && c != ColumnLines::None
            }
            Change::HeaderLine(l) => {
                self.header_line = l;
                l != HeaderLine::None && self.header != Header::None
            }
            Change::TotalLine(l) => {
                self.total_line = l;
                split && l != TotalLine::None
            }
            Change::Corners(c) => {
                self.corners = c;
                if v.corners.is_none() && c != Corners::Square {
                    self.surface = Surface::Pale
                }
                false
            }
            Change::Pieces(p) => {
                self.pieces = p;
                if p != Pieces::Whole && self.bare() {
                    self.surface = Surface::Pale
                }
                false
            }
        };
        if whole {
            self.pieces = Pieces::Whole
        }
    }
}
