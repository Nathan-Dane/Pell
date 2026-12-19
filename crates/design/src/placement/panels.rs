//! Horizontal workspace placement in logical pixels, measured from the leading edge.

pub const MIN_WIDTH: f32 = 210.;
pub const PREFERRED_WIDTH: f32 = 252.;
pub const MAX_WIDTH: f32 = 420.;
pub const MIN_EDITOR_WIDTH: f32 = 430.;
const TWO_DOCK_MIN_CLIENT: f32 = 866.;
const ONE_DOCK_MIN_CLIENT: f32 = 735.;
const SHEET_REVEAL: f32 = 65.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Leading,
    Trailing,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub start: f32,
    pub end: f32,
}

impl Bounds {
    pub fn width(self) -> f32 {
        self.end - self.start
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheet {
    pub side: Side,
    pub bounds: Bounds,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub leading: Option<Bounds>,
    pub trailing: Option<Bounds>,
    pub editor: Bounds,
    pub sheet: Option<Sheet>,
    /// At most one live side collapses when reflow presents only the active panel.
    pub collapsed: Option<Side>,
}

/// Clamp a resize request before saving it. Reset by saving [`PREFERRED_WIDTH`].
pub fn resize_width(width: f32) -> f32 {
    if width.is_finite() {
        width.clamp(MIN_WIDTH, MAX_WIDTH)
    } else {
        PREFERRED_WIDTH
    }
}

/// Fit Automatic panels using the measured editor minimum after compacting
/// its controls and reserving the drag gap. Supply a saved width for each live
/// side and refit when measurements, visibility or the most recent side change.
/// Two docks yield room from the inactive side first. A sole live side takes
/// priority regardless of the active hint.
///
/// Use the returned dock bounds to place panels and constrain stationary
/// overlays. Use `editor` for the renderer and its coordinate transforms.
/// Mount `sheet` over the editor and use its side to restore focus on dismissal.
/// Reuse the same collection identity and scroll state across presentations.
/// Convert logical offsets to physical coordinates at the UI boundary.
/// Save widths only on explicit resize or reset intents.
pub fn fit(
    client_width: f32,
    measured_editor_min: f32,
    leading: Option<f32>,
    trailing: Option<f32>,
    active: Side,
) -> Layout {
    let width = if client_width.is_finite() {
        client_width.max(0.)
    } else {
        0.
    };
    let editor_min = if measured_editor_min.is_finite() {
        measured_editor_min.max(MIN_EDITOR_WIDTH)
    } else {
        MIN_EDITOR_WIDTH
    };
    // Keep fractional measurements through the breakpoint and budget math.
    let room = f64::from(width) - f64::from(editor_min);
    let min_panel = f64::from(MIN_WIDTH);
    let mut layout = Layout {
        leading: None,
        trailing: None,
        editor: Bounds {
            start: 0.,
            end: width,
        },
        sheet: None,
        collapsed: None,
    };

    let (active, preferred) = match (leading, trailing, active) {
        (None, None, _) => return layout,
        (Some(saved), None, _) | (Some(saved), Some(_), Side::Leading) => {
            (Side::Leading, resize_width(saved))
        }
        (None, Some(saved), _) | (Some(_), Some(saved), Side::Trailing) => {
            (Side::Trailing, resize_width(saved))
        }
    };
    let (other, other_width) = match active {
        Side::Leading => (Side::Trailing, trailing),
        Side::Trailing => (Side::Leading, leading),
    };

    if let Some(saved) = other_width {
        if width >= TWO_DOCK_MIN_CLIENT && room >= 2. * min_panel {
            let active_width = f64::from(preferred).min(room - min_panel);
            layout.dock(active, width, active_width);
            let other_width = f64::from(resize_width(saved)).min(room - active_width);
            layout.dock(other, width, other_width);
            return layout;
        }
        layout.collapsed = Some(other);
    }

    if width >= ONE_DOCK_MIN_CLIENT && room >= min_panel {
        layout.dock(active, width, f64::from(preferred).min(room));
    } else {
        let sheet_width = preferred
            .min((width - SHEET_REVEAL).max(MIN_WIDTH))
            .min(width);
        layout.sheet = Some(Sheet {
            side: active,
            bounds: panel_bounds(active, width, f64::from(sheet_width)),
        });
    }
    layout
}

fn panel_bounds(side: Side, client_width: f32, width: f64) -> Bounds {
    match side {
        Side::Leading => {
            let mut end = width as f32;
            // Round panel edges toward the outside so they cannot steal editor room.
            if f64::from(end) > width {
                end = end.next_down();
            }
            Bounds { start: 0., end }
        }
        Side::Trailing => {
            let edge = f64::from(client_width) - width;
            let mut start = edge as f32;
            if f64::from(start) < edge {
                start = start.next_up();
            }
            Bounds {
                start,
                end: client_width,
            }
        }
    }
}

impl Layout {
    fn dock(&mut self, side: Side, client_width: f32, width: f64) {
        let bounds = panel_bounds(side, client_width, width);
        match side {
            Side::Leading => {
                self.leading = Some(bounds);
                self.editor.start = bounds.end;
            }
            Side::Trailing => {
                self.trailing = Some(bounds);
                self.editor.end = bounds.start;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_reflow_collapses_to_active_then_overlays_the_editor() {
        let fit = |width| fit(width, 0., Some(281.5), Some(305.25), Side::Trailing);

        let both = fit(866.25);
        assert_eq!(
            both.leading
                .expect("minimum widths should fit the leading dock")
                .width(),
            210.
        );
        assert_eq!(
            both.trailing
                .expect("minimum widths should fit the trailing dock")
                .width(),
            226.25
        );
        assert_eq!(
            both.editor,
            Bounds {
                start: 210.,
                end: 640.
            }
        );
        assert_eq!(both.collapsed, None);
        assert_eq!(both.sheet, None);
        assert!(fit(866.).leading.is_some());

        let one = fit(865.75);
        assert_eq!(one.leading, None);
        assert_eq!(
            one.trailing
                .expect("the active trailing panel should stay docked")
                .width(),
            305.25
        );
        assert_eq!(one.editor.width(), 560.5);
        assert_eq!(one.collapsed, Some(Side::Leading));

        let narrow = fit(735.);
        assert_eq!(
            narrow
                .trailing
                .expect("one dock should fit at the Automatic threshold")
                .width(),
            305.
        );
        assert_eq!(narrow.editor.width(), MIN_EDITOR_WIDTH);

        let overlay = fit(734.75);
        assert_eq!(overlay.trailing, None);
        assert_eq!(overlay.collapsed, Some(Side::Leading));
        assert_eq!(
            overlay.editor,
            Bounds {
                start: 0.,
                end: 734.75
            }
        );
        assert_eq!(
            overlay.sheet,
            Some(Sheet {
                side: Side::Trailing,
                bounds: Bounds {
                    start: 429.5,
                    end: 734.75
                },
            })
        );

        let maximized = fit(5120.5);
        assert_eq!(
            maximized
                .leading
                .expect("maximizing should restore the leading dock")
                .width(),
            281.5
        );
        assert_eq!(
            maximized
                .trailing
                .expect("maximizing should restore the trailing dock")
                .width(),
            305.25
        );
        assert_eq!(maximized.collapsed, None);
        assert_eq!(maximized.sheet, None);
    }

    #[test]
    fn automatic_thresholds_restore_preferred_widths() {
        let fit = |width| {
            fit(
                width,
                0.,
                Some(PREFERRED_WIDTH),
                Some(PREFERRED_WIDTH),
                Side::Leading,
            )
        };

        assert!(fit(734.).sheet.is_some());
        assert!(fit(735.).leading.is_some());
        assert_eq!(fit(865.).collapsed, Some(Side::Trailing));
        for (width, leading, trailing) in
            [(866., 226., 210.), (933., 252., 251.), (934., 252., 252.)]
        {
            let layout = fit(width);
            assert_eq!(layout.leading.map(Bounds::width), Some(leading));
            assert_eq!(layout.trailing.map(Bounds::width), Some(trailing));
            assert_eq!(layout.editor.width(), MIN_EDITOR_WIDTH);
        }
    }

    #[test]
    fn measured_editor_minimum_raises_both_thresholds() {
        let fit = |width, editor_min| {
            fit(
                width,
                editor_min,
                Some(MAX_WIDTH),
                Some(MAX_WIDTH),
                Side::Trailing,
            )
        };
        let sheet = fit(700., 500.);
        assert!(sheet.sheet.is_some());
        assert_eq!(sheet.editor.width(), 700.);
        assert!(fit(759.75, 550.).sheet.is_some());
        assert_eq!(fit(760., 550.).trailing.map(Bounds::width), Some(MIN_WIDTH));
        assert_eq!(fit(969.75, 550.).collapsed, Some(Side::Leading));
        let both = fit(970., 550.);
        assert_eq!(both.leading.map(Bounds::width), Some(MIN_WIDTH));
        assert_eq!(both.trailing.map(Bounds::width), Some(MIN_WIDTH));
        assert_eq!(both.editor.width(), 550.);

        let width = 920.1_f32;
        let editor_min = 500.1;
        assert!(fit(width, editor_min).leading.is_none());
        let both = fit(width.next_up(), editor_min);
        assert!(both.leading.is_some());
        assert!(f64::from(both.editor.end) - f64::from(both.editor.start) >= f64::from(editor_min));
    }

    #[test]
    fn explicit_resize_and_reset_are_independent_of_fitted_width() {
        let trailing = Some(resize_width(1000.));
        let fit = |width, leading| fit(width, 0., Some(leading), trailing, Side::Leading);

        let squeezed = fit(950.5, resize_width(300.25));
        assert_eq!(
            squeezed
                .leading
                .expect("the resized leading panel should stay docked")
                .width(),
            300.25
        );
        assert_eq!(
            squeezed
                .trailing
                .expect("the trailing panel should fit at reduced width")
                .width(),
            220.25
        );
        assert_eq!(squeezed.editor.width(), MIN_EDITOR_WIDTH);

        let reset = fit(950.5, PREFERRED_WIDTH);
        assert_eq!(
            reset
                .leading
                .expect("the leading panel should stay docked after reset")
                .width(),
            252.
        );
        assert_eq!(
            reset
                .trailing
                .expect("the trailing panel should stay docked after reset")
                .width(),
            268.5
        );
        assert_eq!(
            fit(1920., PREFERRED_WIDTH)
                .trailing
                .expect("the wider client should fit the saved trailing width")
                .width(),
            MAX_WIDTH
        );
        assert_eq!(resize_width(-10.), MIN_WIDTH);
        assert_eq!(resize_width(f32::NAN), PREFERRED_WIDTH);
    }

    #[test]
    fn absent_and_single_live_sides_keep_valid_bounds() {
        let empty = fit(430.25, 0., None, None, Side::Leading);
        assert_eq!(empty.editor.width(), 430.25);
        assert_eq!(empty.leading, None);
        assert_eq!(empty.trailing, None);
        assert_eq!(empty.sheet, None);
        assert_eq!(empty.collapsed, None);

        let only = fit(735.5, 0., None, Some(PREFERRED_WIDTH), Side::Leading);
        assert_eq!(
            only.trailing
                .expect("the sole trailing panel should dock")
                .width(),
            252.
        );
        assert_eq!(only.editor.width(), 483.5);
        assert_eq!(only.collapsed, None);

        for width in [f32::NAN, f32::INFINITY, -1., 0., 180.25, 230.5, 270.25] {
            let layout = fit(width, 0., Some(f32::INFINITY), None, Side::Trailing);
            let sheet = layout.sheet.expect("the narrow client should use a sheet");
            assert_eq!(sheet.side, Side::Leading);
            assert_eq!(sheet.bounds.start, 0.);
            assert!(sheet.bounds.end.is_finite());
            assert!(sheet.bounds.end >= 0.);
            assert!(sheet.bounds.end <= layout.editor.end);
            assert_eq!(layout.collapsed, None);
        }
    }
}
