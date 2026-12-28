use super::{Cell, CellKind, Deref, Font, FontWeight, GridState, TablePane};
use pell_views::table_style::{Font as Family, Places, Role, Scale, Style, Text};
use std::sync::Arc;

pub(super) fn native_font(base: &Font, text: &Text) -> Font {
    let mut font = base.clone();
    font.family = match &text.font {
        Family::Sans => base.family.clone(),
        Family::Serif => "Georgia".into(),
        Family::Mono => "monospace".into(),
        Family::Rounded => "Arial Rounded MT Bold".into(),
        Family::Family(name) => name.clone().into(),
    };
    font.weight = FontWeight(f32::from(text.weight.value()));
    font.style = if text.italic {
        gpui::FontStyle::Italic
    } else {
        gpui::FontStyle::Normal
    };
    font
}

pub(super) fn display(cell: &Cell, text: &Text, scale: Option<Scale>, places: Places) -> String {
    let preview = cell.preview();
    if let Some(scale) = scale.filter(|_| cell.kind == CellKind::Value && !cell.clipped()) {
        text.case
            .display(&scale.display(preview, places))
            .into_owned()
    } else {
        text.case.display(preview).into_owned()
    }
}

pub(super) struct Metrics {
    pub text: [Text; 5],
    pub places: Places,
    scales: Option<Arc<[Option<Scale>]>>,
    header: bool,
    pins: usize,
    total: Option<usize>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::from_style(&Style::default())
    }
}

impl Metrics {
    fn from_style(style: &Style) -> Self {
        Self {
            text: [
                style.head.clone(),
                style.row.clone(),
                style.number.resolve(&style.row),
                style.pinned.resolve(&style.head),
                style.total.resolve(&style.head),
            ],
            places: style.places,
            scales: None,
            header: false,
            pins: 0,
            total: None,
        }
    }

    pub fn new(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Self {
        Self {
            scales: grid.numeric_scales(),
            header: grid.header(),
            pins: grid
                .layout_pins()
                .min(grid.index().columns().saturating_sub(1)),
            total: grid.visible_total().then(|| grid.index().records() - 1),
            ..Self::from_style(grid.style())
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.text == other.text
            && self.places == other.places
            && self.header == other.header
            && self.pins == other.pins
            && self.total == other.total
            && match (&self.scales, &other.scales) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }

    pub fn scale(&self, column: usize) -> Option<Scale> {
        self.scales.as_ref()?.get(column).copied().flatten()
    }

    // Always reserve heading space for record zero. Measure both pinned and
    // ordinary text because a narrower viewport can reduce the effective pins.
    pub fn roles(&self, row: usize, column: usize) -> impl Iterator<Item = Role> {
        let header = row == 0;
        let body = !header || !self.header;
        let total = self.total == Some(row);
        let numeric = self.scale(column).is_some();
        let data = if total {
            Role::Total
        } else if numeric {
            Role::Number
        } else {
            Role::Row
        };
        let reserve_body = !header
            || total
            || numeric
            || self.text[Role::Row as usize] != Style::default().row
            || self.text[Role::Header as usize] != Style::default().head;
        [
            header.then_some(Role::Header),
            (body && reserve_body).then_some(data),
            (body && !total && column < self.pins).then_some(Role::Pinned),
        ]
        .into_iter()
        .flatten()
    }
}
