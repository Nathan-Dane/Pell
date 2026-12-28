use super::{Cell, CellKind, Deref, Font, FontWeight, GridState, TablePane};
use gpui::{LineLayout, Pixels, ShapedLine, TextRun, Window, prelude::*, px};
use pell_views::table_style::{Font as Family, Places, Role, Scale, Style, Text};
use std::sync::Arc;

pub(super) fn native_font(base: &Font, text: &Text) -> Font {
    let mut font = base.clone();
    font.family = match &text.font {
        Family::Sans => base.family.clone(),
        Family::Serif => "Georgia".into(),
        Family::Mono => crate::content::line::TextRole::Mono.run(0, 0).font.family,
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

// GPUI has no tracking property. Move shaped clusters as units, leaving
// the shared font cache, ligatures and combining marks intact.
pub(super) fn shape(
    text: &str,
    size: Pixels,
    run: TextRun,
    tracking: f32,
    window: &Window,
) -> ShapedLine {
    let mut line = window
        .text_system()
        .shape_line(text.to_owned().into(), size, &[run], None);
    if tracking > 0. {
        let mut runs = line.runs.clone();
        let mut previous = None;
        let mut shift = px(0.);
        for run in &mut runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                if previous
                    .replace(glyph.index)
                    .is_some_and(|last| last != glyph.index)
                {
                    shift += size * tracking;
                }
                glyph.position.x += shift;
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        *line = Arc::new(LineLayout {
            runs,
            width: line.width + shift,
            font_size: size,
            ascent: line.ascent,
            descent: line.descent,
            len: line.len(),
        });
    }
    line
}

pub(super) fn tracked(text: String, tracking: f32) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |area, (), window, cx| {
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            let make = |s: &str| shape(s, size, style.to_run(s.len()), tracking, window);
            let mut line = make(&text);
            if line.width > area.size.width {
                let available = area.size.width - make("…").width - size * tracking;
                let end = line.index_for_x(available).unwrap_or(0);
                line = make(&format!("{}…", &text[..end]));
            }
            let _ = line.paint(
                area.origin,
                style.line_height_in_pixels(window.rem_size()),
                style.text_align,
                Some(area.size.width),
                window,
                cx,
            );
        },
    )
    .size_full()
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
