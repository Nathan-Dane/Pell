//! For controls and overlays, x starts at the client's left edge and y
//! starts just below the header. The grid extends behind the toolbar.
use super::Bounds;
use crate::placement::{COMPACT_WIDTH, EDGE, GROUP};
use crate::{CONTROL_HEIGHT, ISLAND_INSET};

const INSET: f32 = 8.;
const COUNT: usize = 9;
const SPLIT: usize = 5;

pub struct Layout {
    pub bar: Bounds,
    /// Header, pin, compact, sort, filter, undo, redo, save and save as.
    pub targets: [Bounds; COUNT],
    pub divider: Bounds,
    pub status: Option<Status>,
    /// Pane-local bounds for Automatic::layout, measured from the pane's
    /// left edge below the header. Keep the full Viewport unchanged.
    pub usable: Bounds,
    width: f32,
}

pub struct Status {
    pub bounds: Bounds,
    pub show_details: bool,
}

/// Supply the full client width, height below the header, sidebar width and
/// unpadded text widths for position, dimensions and format. The sidebar
/// collapses on small clients. Return None if the fixed controls cannot fit.
pub fn layout(width: f32, height: f32, sidebar: f32, labels: [f32; 3]) -> Option<Layout> {
    let small = width <= COMPACT_WIDTH;
    let sidebar = if small { 0. } else { sidebar };
    let pane = width - sidebar;
    let centered = !small && pane >= 760.;
    let (button, gap, margin, edge) = if small {
        (28., 1., 2., INSET)
    } else {
        (CONTROL_HEIGHT, 2., 5., EDGE)
    };
    let step = button + gap;
    let rule = margin * 2. + 1.;
    let span = ISLAND_INSET * 2. + COUNT as f32 * step + rule;
    if !(width.is_finite()
        && height.is_finite()
        && sidebar >= 0.
        && pane >= span
        && height >= GROUP)
    {
        return None;
    }
    let left = sidebar
        + if centered {
            (pane - span) / 2.
        } else {
            edge.min(pane - span)
        };
    let top = (height - EDGE - GROUP).max(0.);
    let bar = Bounds {
        left,
        top,
        right: left + span,
        bottom: top + GROUP,
    };
    let start = left + ISLAND_INSET;
    let targets = std::array::from_fn(|i| {
        let left = start + i as f32 * step + if i >= SPLIT { rule + gap } else { 0. };
        Bounds {
            left,
            top: top + ISLAND_INSET,
            right: left + button,
            bottom: bar.bottom - ISLAND_INSET,
        }
    });
    let x = start + SPLIT as f32 * step + margin;
    let y = top + (GROUP - 17.) / 2.;
    let divider = Bounds {
        left: x,
        top: y,
        right: x + 1.,
        bottom: y + 17.,
    };

    let right = width - edge;
    let room = right - bar.right;
    let status = (width >= 396. && room > 0.).then(|| {
        // Each label has six points on either side, with two between labels.
        let position = 2. * ISLAND_INSET + labels[0].max(0.) + 12.;
        let full = position + labels[1].max(0.) + labels[2].max(0.) + 2. * (12. + 2.);
        let show_details = centered && full <= room;
        let size = if show_details {
            full
        } else {
            position.min(room)
        };
        let bottom = bar.bottom - if small { ISLAND_INSET } else { 0. };
        Status {
            bounds: Bounds {
                left: right - size,
                top: bottom - CONTROL_HEIGHT,
                right,
                bottom,
            },
            show_details,
        }
    });
    let usable = Bounds {
        left: 0.,
        top: 0.,
        right: pane,
        bottom: top,
    };
    Some(Layout {
        bar,
        targets,
        divider,
        status,
        usable,
        width,
    })
}

impl Layout {
    pub fn popover(&self, index: usize, height: f32) -> Option<Bounds> {
        self.tip(index, 268., height)
    }

    /// Use measured outer dimensions. Constrain content to the returned
    /// bounds and omit it when there is no space above the toolbar.
    pub fn tip(&self, index: usize, width: f32, height: f32) -> Option<Bounds> {
        let target = self.targets.get(index)?;
        let bottom = self.bar.top - INSET;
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
