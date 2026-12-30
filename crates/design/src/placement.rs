//! Placement in logical pixels. Client widths include panel space. Panel
//! insets constrain overlays, while editor insets govern scrolling and reveal.
use crate::{CONTROL_HEIGHT, ISLAND_INSET};

pub mod browser;
pub mod find;
pub mod menu;
pub mod panels;
pub mod ruler;
pub mod shell;
pub mod workspace;

/// Shared dialog placement in logical client pixels. Only touch lists become sheets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModalPanel {
    pub clearance: f32,
    pub viewport: (f32, f32),
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub rail: f32,
    pub pad: f32,
}

impl ModalPanel {
    pub const MIN_CLEARANCE: f32 = 44.;
    pub fn sheet(self, touch: bool) -> bool {
        touch && self.viewport.0 < 520.
    }

    pub fn fit(width: f32, height: f32) -> Self {
        Self::below_caption(width, height, 0.)
    }

    pub fn below_caption(width: f32, height: f32, caption: f32) -> Self {
        let clearance = caption.max(Self::MIN_CLEARANCE);
        let (margin, rail, cap, pad) = if width < 600. {
            (8., 0., 404., 18.)
        } else if width < 820. {
            (16., 184., 470., 22.)
        } else {
            (28., 184., 470., 34.)
        };
        let w = (width - 2. * margin).clamp(0., 780.);
        let h = (height - clearance - margin).clamp(0., cap);
        Self {
            clearance,
            viewport: (width, height),
            left: (width - w) * 0.5,
            top: ((height - h) * 0.5).max(clearance),
            width: w,
            height: h,
            rail,
            pad,
        }
    }
    pub fn inset(self) -> f32 {
        if self.narrow() {
            0.
        } else if self.viewport.0 < 820. {
            8.
        } else {
            10.
        }
    }
    pub fn room(self) -> f32 {
        (self.width - self.inset() - self.rail - 2. * self.pad).max(0.)
    }
    pub fn narrow(self) -> bool {
        self.rail == 0.
    }
}

#[test]
fn modal_sizes_preserve_the_rail_and_touch_thresholds() {
    for (width, card, rail, pad, height) in [
        (430., 414., 0., 18., 404.),
        (599., 583., 0., 18., 404.),
        (600., 568., 184., 22., 470.),
        (819., 780., 184., 22., 470.),
        (820., 764., 184., 34., 470.),
        (1200., 780., 184., 34., 470.),
    ] {
        let panel = ModalPanel::fit(width, 900.);
        assert_eq!(
            (panel.width, panel.rail, panel.pad, panel.height),
            (card, rail, pad, height)
        );
        assert_eq!(panel.left, (width - card) / 2.);
        assert_eq!(panel.top, (900. - height) / 2.);
    }
    assert!(ModalPanel::fit(519.5, 390.).sheet(true));
    assert!(!ModalPanel::fit(520., 390.).sheet(true));
    assert!(!ModalPanel::fit(430., 390.).sheet(false));
}

pub const EDGE: f32 = 14.;
pub const TOP: f32 = 8.;
pub const GROUP: f32 = CONTROL_HEIGHT + 2. * ISLAND_INSET;
pub const CLEAR: f32 = 16.;
pub const COMPACT_WIDTH: f32 = 630.;
const MEDIUM_WIDTH: f32 = 930.;
const GAP: f32 = 10.;
const NOTE_MEASURE: f32 = 596.;

pub struct Header {
    pub edge: f32,
    pub gap: f32,
    pub button: f32,
}

pub fn header(width: f32) -> Header {
    let (edge, gap, button) = if width <= COMPACT_WIDTH {
        (4., 3., 26.)
    } else if width <= MEDIUM_WIDTH {
        (8., 7., CONTROL_HEIGHT)
    } else {
        (8., GAP, CONTROL_HEIGHT)
    };
    Header { edge, gap, button }
}

pub fn file_face_width(width: f32) -> f32 {
    if width <= COMPACT_WIDTH {
        header(width).button
    } else {
        120.
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Insets {
    pub side: f32,
    /// Padding before the first item and after the last in the scroll extent.
    pub start: f32,
    pub end: f32,
    /// Space to keep clear when revealing an item in the client.
    pub above: f32,
    pub below: f32,
}

impl Insets {
    /// A fixed obstruction can increase clearance without narrowing content.
    pub fn clear_top(&mut self, obstruction: f32) {
        self.above = self.above.max(obstruction + CLEAR);
        self.start = self.start.max(self.above);
    }

    /// Keep one row of overlap, moving at least one row on short clients.
    pub fn page_step(self, height: f32, row_height: f32) -> f32 {
        (height - (self.below + self.above) - row_height).max(row_height)
    }
}

pub const INSPECTION: Insets = {
    let start = 68.;
    let end = 160.;
    Insets {
        side: 16.,
        start,
        end,
        above: start,
        below: end,
    }
};

pub struct Document {
    pub insets: Insets,
    pub history_left: f32,
    pub history_bottom: f32,
}

/// Text width available to the shaper after both edges and total horizontal padding.
pub fn notice_wrap_width(width: f32, padding: f32) -> f32 {
    (width - 2. * EDGE - padding).max(1.)
}

/// Wrap the notice before displacing centered history.
pub fn fits_inline(width: f32, history: f32, message: f32) -> bool {
    message + (EDGE + GAP) <= (width - history) / 2.
}

/// Use the final measured notice size, including its padding.
pub fn document(
    width: f32,
    has_view: bool,
    history: f32,
    message_width: f32,
    message_height: f32,
) -> Document {
    let center = (width - history) / 2.;
    let limit = width - EDGE - message_width - GAP - history;
    let (history_left, history_bottom) = if limit < EDGE {
        (center, EDGE + message_height + GAP)
    } else {
        (center.min(limit), EDGE)
    };
    let above = CLEAR + if has_view { TOP + GROUP } else { 0. };
    let below = (history_bottom + GROUP).max(EDGE + message_height) + CLEAR;
    let start = (width * 0.085).clamp(89., 116.);
    // Measure from both edges of the document pane, never from the space
    // left between caption controls.
    let measure = (width * if width <= MEDIUM_WIDTH { 0.84 } else { 0.82 }).min(NOTE_MEASURE);
    Document {
        insets: Insets {
            side: (width - measure) / 2.,
            start: start.max(above),
            end: 132_f32.max(below),
            above,
            below,
        },
        history_left,
        history_bottom,
    }
}

mod lower;
pub use lower::{
    LowerBounds, LowerInput, LowerLayout, SelectionKind, StatusCard, StatusInput, StatusLayout,
    StatusSide, lower,
};
pub mod tabs;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SOURCE_LINE_HEIGHT;

    #[test]
    fn fractional_widths_keep_inclusive_header_breakpoints() {
        for (width, expected) in [
            (630., (4., 3., 26.)),
            (630.25, (8., 7., CONTROL_HEIGHT)),
            (930., (8., 7., CONTROL_HEIGHT)),
            (930.25, (8., 10., 28.)),
        ] {
            let h = header(width);
            assert_eq!((h.edge, h.gap, h.button), expected);
        }
    }

    #[test]
    fn wrap_then_shift_then_stack_at_fractional_boundaries() {
        assert_eq!(notice_wrap_width(430.5, 20.), 382.5);
        assert_eq!(notice_wrap_width(48., 20.), 1.);
        let layout = |message| document(430.5, true, 74., message, 64.5);
        assert!(fits_inline(430.5, 74., 154.25));
        assert!(!fits_inline(430.5, 74., 154.5));
        assert_eq!(layout(148.).history_left, 178.25);
        let shifted = layout(318.5);
        assert_eq!((shifted.history_left, shifted.history_bottom), (14., 14.));
        let stacked = layout(318.75);
        assert_eq!(
            (stacked.history_left, stacked.history_bottom),
            (178.25, 88.5)
        );
        assert_eq!(stacked.insets.below, 138.5);
        assert_eq!(stacked.insets.end, 138.5);
    }

    fn assert_endpoints(insets: Insets, height: f32, row: f32) {
        let content = 100. * row;
        let max_scroll = insets.start + content + insets.end - height;
        assert!(insets.start >= insets.above);
        assert!(insets.start + row <= height - insets.below);
        let last_bottom = insets.start + content - max_scroll;
        assert!(last_bottom - row >= insets.above);
        assert!(last_bottom <= height - insets.below);
    }

    #[test]
    fn zoomed_first_and_last_rows_clear_fixed_controls() {
        for width in [430.5, 740., 5120.] {
            let mut insets = document(width, true, 74., 320., 64.5).insets;
            let side = insets.side;
            insets.clear_top(80.25);
            assert_eq!(insets.side, side);
            assert_eq!(insets.above, 96.25);
            for zoom in [0.7, 1., 1.25, 2.] {
                assert_endpoints(insets, 390.5, SOURCE_LINE_HEIGHT * zoom);
            }
        }
    }

    #[test]
    fn measured_lower_clearance_reveals_the_last_zoomed_row() {
        let layout = lower(LowerInput {
            client_width: 420.25,
            left_inset: 0.,
            right_inset: 0.,
            tools_width: 180.5,
            tools_height: GROUP,
            status: Some(StatusInput {
                side: StatusSide::Right,
                document_width: 200.,
                selection_width: Some(600.),
                selection_kind: Some(SelectionKind::Text),
            }),
            sheet_open: false,
        });
        assert_eq!(layout.clearance, 121.);
        let mut insets = document(420.25, true, 74., 100., 32.).insets;
        let original = insets;
        layout.apply_clearance(&mut insets);
        assert_eq!(
            insets,
            Insets {
                below: 121.,
                end: 132.,
                ..original
            }
        );
        for zoom in [0.7, 1., 1.25, 2.] {
            assert_endpoints(insets, 390.5, SOURCE_LINE_HEIGHT * zoom);
        }
    }

    #[test]
    fn table_pages_use_cell_rows_and_a_separate_fixed_header() {
        let mut table = Insets {
            side: 0.,
            start: 0.,
            end: 36.,
            above: 0.,
            below: 36.,
        };
        table.clear_top(43.5);
        let row = 31.25;
        assert_eq!(table.side, 0.);
        assert_eq!(table.start, 59.5);
        assert_endpoints(table, 390.5, row);
        assert_eq!(table.page_step(390.5, row), 263.75);
        assert_eq!(table.page_step(120., row), row);
        assert_eq!(INSPECTION.page_step(390.5, SOURCE_LINE_HEIGHT), 138.5);
    }
}
