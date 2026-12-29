//! For controls and overlays, x starts at the client's left edge and y
//! starts just below the header. The grid extends behind the toolbar.
use super::Bounds;
use crate::ISLAND_INSET;
use crate::placement::{self, GROUP, LowerBounds, LowerInput, StatusInput, StatusSide};

pub const LABEL_PADDING: f32 = 6.;
const INSET: f32 = 8.;
/// Keep horizontal targets generous even when the visible face is smaller.
pub const TARGET_WIDTH: f32 = 32.;
const COUNT: usize = 10;
const SPLIT: usize = 6;

pub struct Layout {
    pub bar: Bounds,
    /// Header, pin, total, compact, filter, structure, undo, redo, save and save as.
    pub targets: [Bounds; COUNT],
    pub divider: Bounds,
    pub status: Option<Status>,
    /// Pane-local bounds for Automatic::layout, measured from the pane's
    /// left edge below the header. Keep the full Viewport unchanged.
    pub usable: Bounds,
    width: f32,
    overlay_anchor: f32,
}

pub struct Status {
    pub bounds: Bounds,
    pub show_details: bool,
}

/// Supply the actual sidebar inset, shared button gap and unpadded widths
/// for position and dimensions. Omit the bar if its controls cannot fit.
pub fn layout(width: f32, height: f32, sidebar: f32, gap: f32, labels: [f32; 2]) -> Option<Layout> {
    let pane = width - sidebar;
    // Close gaps first, then trim the divider and finally one point per
    // target. Even the smallest supported pane keeps all ten commands.
    let available = pane - 2. * (placement::EDGE + ISLAND_INSET);
    let spare = available - COUNT as f32 * TARGET_WIDTH;
    let margin = if spare < 11. { 3. } else { 5. };
    let control = if spare < 7. {
        TARGET_WIDTH - 1.
    } else {
        TARGET_WIDTH
    };
    let spacing = gap.min(((spare - 11.) / COUNT as f32).floor().max(0.));
    let step = control + spacing;
    let rule = margin * 2. + 1.;
    let span = ISLAND_INSET * 2. + COUNT as f32 * step + rule;
    if !(width.is_finite() && height.is_finite() && sidebar >= 0. && gap >= 0. && height >= GROUP) {
        return None;
    }
    let lower = |document_width: Option<f32>| {
        placement::lower(LowerInput {
            client_width: width,
            left_inset: sidebar,
            right_inset: 0.,
            tools_width: span,
            tools_height: GROUP,
            status: document_width.map(|document_width| StatusInput {
                side: StatusSide::Right,
                document_width,
                selection_width: None,
                selection_kind: None,
            }),
            sheet_open: false,
        })
    };
    // Fit whole labels within the budget that keeps the tools centered.
    let [position, size] = labels.map(|w| w.max(0.) + 2. * LABEL_PADDING);
    let full = position + size + gap;
    let row = lower(Some(full)).status.and_then(|lane| {
        [full, position]
            .into_iter()
            .find(|&w| w <= lane.centered_width_limit)
    });
    let placed = lower(row);
    let bounds = |b: LowerBounds| {
        let top = (height - b.bottom - b.height).max(0.);
        Bounds {
            left: b.left,
            top,
            right: b.left + b.width,
            bottom: top + b.height,
        }
    };
    let bar = bounds(placed.tools.filter(|b| b.width == span)?);
    let status = placed.status.map(|s| Status {
        bounds: bounds(s.shell),
        show_details: row == Some(full),
    });
    let start = bar.left + ISLAND_INSET;
    let targets = std::array::from_fn(|i| {
        let left = start + i as f32 * step + if i >= SPLIT { rule + spacing } else { 0. };
        Bounds {
            left,
            top: bar.top + ISLAND_INSET,
            right: left + control,
            bottom: bar.bottom - ISLAND_INSET,
        }
    });
    let x = start + SPLIT as f32 * step + margin;
    let y = bar.top + (GROUP - 17.) / 2.;
    let divider = Bounds {
        left: x,
        top: y,
        right: x + 1.,
        bottom: y + 17.,
    };

    let usable = Bounds {
        left: 0.,
        top: 0.,
        right: pane,
        bottom: bar.top,
    };
    Some(Layout {
        overlay_anchor: bar.top,
        bar,
        targets,
        divider,
        status,
        usable,
        width,
    })
}

impl Layout {
    /// Use the frame's measured status and toolbar slot. A stacked status
    /// occupies the space immediately above the bar, including wrapped rows.
    pub fn place_in_frame(&mut self, lower: placement::LowerLayout, height: f32) {
        self.status = None;
        self.usable.bottom = (height - lower.clearance).max(0.);
        self.overlay_anchor = match lower.status {
            Some(status) if status.stacked => height - status.shell.bottom - status.shell.height,
            _ => self.bar.top,
        };
        if let Some(slot) = lower.tools {
            let dx = slot.left - self.bar.left;
            for b in self
                .targets
                .iter_mut()
                .chain([&mut self.bar, &mut self.divider])
            {
                b.left += dx;
                b.right += dx;
            }
        }
    }

    pub fn popover(&self, index: usize, height: f32) -> Option<Bounds> {
        self.tip(index, 268., height)
    }

    /// Use measured outer dimensions. Constrain content to the returned
    /// bounds and omit it when there is no space above the toolbar.
    pub fn tip(&self, index: usize, width: f32, height: f32) -> Option<Bounds> {
        let target = self.targets.get(index)?;
        let bottom = self.overlay_anchor - INSET;
        if !(width > 0. && height > 0. && bottom > INSET) {
            return None;
        }
        let width = width.min(self.width - 2. * INSET);
        let left =
            ((target.left + target.right - width) / 2.).clamp(INSET, self.width - INSET - width);
        Some(Bounds {
            left,
            top: (bottom - height).max(INSET),
            right: left + width,
            bottom,
        })
    }
}
