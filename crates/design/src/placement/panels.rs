//! Horizontal workspace placement in logical pixels, measured from the leading edge.

pub const MIN_WIDTH: f32 = 210.;
pub const PREFERRED_WIDTH: f32 = 252.;
pub const MAX_WIDTH: f32 = 420.;
pub const MIN_EDITOR_WIDTH: f32 = 430.;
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

/// Supply a saved width for each live side. Refit on window size, visibility,
/// or active side changes. Two docks yield room from the inactive side first.
/// With one live side, that side takes priority regardless of the active hint.
///
/// Use the returned dock bounds to place panels and constrain stationary
/// overlays. Use `editor` for the renderer and its coordinate transforms.
/// Mount `sheet` over the editor and use its side to restore focus on dismissal.
/// Reuse the same collection identity and scroll state across presentations.
/// Convert logical offsets to physical coordinates at the UI boundary.
/// Save widths only on explicit resize or reset intents.
pub fn fit(client_width: f32, leading: Option<f32>, trailing: Option<f32>, active: Side) -> Layout {
    let width = if client_width.is_finite() {
        client_width.max(0.)
    } else {
        0.
    };
    let room = width - MIN_EDITOR_WIDTH;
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
        if room >= 2. * MIN_WIDTH {
            let active_width = preferred.min(room - MIN_WIDTH);
            layout.dock(active, width, active_width);
            layout.dock(other, width, resize_width(saved).min(room - active_width));
            return layout;
        }
        layout.collapsed = Some(other);
    }

    if room >= MIN_WIDTH {
        layout.dock(active, width, preferred.min(room));
    } else {
        let sheet_width = preferred
            .min((width - SHEET_REVEAL).max(MIN_WIDTH))
            .min(width);
        layout.sheet = Some(Sheet {
            side: active,
            bounds: panel_bounds(active, width, sheet_width),
        });
    }
    layout
}

fn panel_bounds(side: Side, client_width: f32, width: f32) -> Bounds {
    match side {
        Side::Leading => Bounds {
            start: 0.,
            end: width,
        },
        Side::Trailing => Bounds {
            start: client_width - width,
            end: client_width,
        },
    }
}

impl Layout {
    fn dock(&mut self, side: Side, client_width: f32, width: f32) {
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
        let fit = |width| fit(width, Some(281.5), Some(305.25), Side::Trailing);

        let both = fit(850.25);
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
            210.25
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
        assert!(fit(850.).leading.is_some());

        let one = fit(849.75);
        assert_eq!(one.leading, None);
        assert_eq!(
            one.trailing
                .expect("the active trailing panel should stay docked")
                .width(),
            305.25
        );
        assert_eq!(one.editor.width(), 544.5);
        assert_eq!(one.collapsed, Some(Side::Leading));

        let narrow = fit(640.);
        assert_eq!(
            narrow
                .trailing
                .expect("one minimum-width dock should fit")
                .width(),
            210.
        );
        assert_eq!(narrow.editor.width(), MIN_EDITOR_WIDTH);

        let overlay = fit(639.75);
        assert_eq!(overlay.trailing, None);
        assert_eq!(overlay.collapsed, Some(Side::Leading));
        assert_eq!(
            overlay.editor,
            Bounds {
                start: 0.,
                end: 639.75
            }
        );
        assert_eq!(
            overlay.sheet,
            Some(Sheet {
                side: Side::Trailing,
                bounds: Bounds {
                    start: 334.5,
                    end: 639.75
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
    fn explicit_resize_and_reset_are_independent_of_fitted_width() {
        let trailing = Some(resize_width(1000.));
        let fit = |width, leading| fit(width, Some(leading), trailing, Side::Leading);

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
        let empty = fit(430.25, None, None, Side::Leading);
        assert_eq!(empty.editor.width(), 430.25);
        assert_eq!(empty.leading, None);
        assert_eq!(empty.trailing, None);
        assert_eq!(empty.sheet, None);
        assert_eq!(empty.collapsed, None);

        let only = fit(700.5, None, Some(PREFERRED_WIDTH), Side::Leading);
        assert_eq!(
            only.trailing
                .expect("the sole trailing panel should dock")
                .width(),
            252.
        );
        assert_eq!(only.editor.width(), 448.5);
        assert_eq!(only.collapsed, None);

        for width in [f32::NAN, f32::INFINITY, -1., 0., 180.25, 230.5, 270.25] {
            let layout = fit(width, Some(f32::INFINITY), None, Side::Trailing);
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
