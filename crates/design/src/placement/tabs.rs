use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub enum Fit {
    /// There are fewer than two documents.
    Hidden,
    /// Use the overflow affordance alone when the tab run has no room.
    OverflowOnly,
    Visible {
        /// Contiguous indices into the supplied widths, including the active tab.
        tabs: Range<usize>,
        /// Allocated width of the active tab. Visible neighbors keep their measured widths.
        active_width: f32,
        overflow: bool,
    },
}

/// Fit measured tabs in the inner room left after caption controls, panels,
/// and strip insets. All measurements are finite logical pixels. Tab widths
/// are positive and gaps are nonnegative. The minimum active width includes
/// the close control and identifying content, and is positive and at most
/// the measured full width of the active tab.
///
/// The overflow budget includes the affordance and its separation from the
/// tab run. When shown, overflow provides access to every tab.
/// An out-of-range active index falls back to overflow for multiple documents.
pub fn fit(
    widths: &[f32],
    active: usize,
    min_active_width: f32,
    room: f32,
    gap: f32,
    overflow_budget: f32,
) -> Fit {
    if widths.len() < 2 {
        return Fit::Hidden;
    }

    let Some(&active_width) = widths.get(active) else {
        return Fit::OverflowOnly;
    };
    let total = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
    if total <= room {
        return Fit::Visible {
            tabs: 0..widths.len(),
            active_width,
            overflow: false,
        };
    }

    let tab_room = room - overflow_budget;
    if tab_room < min_active_width {
        return Fit::OverflowOnly;
    }

    let mut remaining = tab_room - active_width;
    let mut start = active;
    let mut end = active + 1;
    loop {
        if start > 0 && widths[start - 1] + gap <= remaining {
            start -= 1;
            remaining -= widths[start] + gap;
        } else if end < widths.len() && widths[end] + gap <= remaining {
            remaining -= widths[end] + gap;
            end += 1;
        } else {
            break;
        }
    }
    Fit::Visible {
        tabs: start..end,
        active_width: active_width.min(tab_room),
        overflow: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_or_one_document_hides_the_strip() {
        assert_eq!(fit(&[], 0, 24., 0., 4., 30.), Fit::Hidden);
        assert_eq!(fit(&[70.], 0, 24., 400., 4., 30.), Fit::Hidden);
    }

    #[test]
    fn exact_fractional_fit_and_wide_room_hide_overflow() {
        let widths = [30.25, 45.5, 60.75];
        for room in [143.5, 5120.] {
            assert_eq!(
                fit(&widths, 1, 24., room, 3.5, 32.25),
                Fit::Visible {
                    tabs: 0..3,
                    active_width: 45.5,
                    overflow: false,
                }
            );
        }
        assert_eq!(
            fit(&widths, 1, 24., 143.25, 3.5, 32.25),
            Fit::Visible {
                tabs: 0..2,
                active_width: 45.5,
                overflow: true,
            }
        );
    }

    #[test]
    fn overflow_prefers_the_previous_tab_before_the_next() {
        let widths = [22., 30., 40., 25., 70.];
        assert_eq!(
            fit(&widths, 2, 24., 101., 4., 27.),
            Fit::Visible {
                tabs: 1..3,
                active_width: 40.,
                overflow: true,
            }
        );
    }

    #[test]
    fn a_wide_neighbor_blocks_only_its_side() {
        let widths = [10., 80., 40., 25., 15.];
        assert_eq!(
            fit(&widths, 2, 24., 115., 4., 27.),
            Fit::Visible {
                tabs: 2..5,
                active_width: 40.,
                overflow: true,
            }
        );
    }

    #[test]
    fn first_and_last_tabs_keep_their_adjacent_neighbor() {
        let widths = [32., 40., 32.];
        for (active, tabs) in [(0, 0..2), (2, 1..3)] {
            assert_eq!(
                fit(&widths, active, 24., 103., 4., 27.),
                Fit::Visible {
                    tabs,
                    active_width: 32.,
                    overflow: true,
                }
            );
        }
    }

    #[test]
    fn narrow_room_bounds_the_active_tab_then_falls_back_to_overflow() {
        let widths = [40., 60.];
        for (room, active_width) in [(63., 35.25), (63.25, 35.5)] {
            assert_eq!(
                fit(&widths, 1, 35.25, room, 4., 27.75),
                Fit::Visible {
                    tabs: 1..2,
                    active_width,
                    overflow: true,
                }
            );
        }
        for room in [62.75, 28., 27.75, 12., 0., -1.] {
            assert_eq!(fit(&widths, 1, 35.25, room, 4., 27.75), Fit::OverflowOnly);
        }
    }
}
