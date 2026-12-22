//! One calculation for the desktop header. Painting, drag regions and menu
//! anchors share its edges. All measurements are logical pixels.
use super::{
    header,
    panels::Bounds,
    tabs::{self, Fit},
};
use crate::ISLAND_INSET;

/// Separation between tabs, the overflow control and plus.
pub const GAP: f32 = 2.;
/// The active tab stops shrinking here, including its mark and close control.
pub const MIN_ACTIVE_TAB: f32 = 104.;
const DRAG_GAP: f32 = 16.;
const MENU_MARGIN: f32 = 10.;

pub struct HeaderInput<'a> {
    pub client: f32,
    /// First position clear of native controls at the leading edge.
    pub leading: f32,
    /// Distance from the client's trailing edge, clear of native controls.
    pub trailing: f32,
    /// Whether File has its own control at the trailing edge.
    pub file: bool,
    /// Full measured widths in tab order. The active one includes its close control.
    pub tabs: &'a [f32],
    pub active: usize,
    /// Width of the overflow control including its count.
    pub overflow: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overflow {
    pub width: f32,
    pub hidden: usize,
    /// Whether the count fits beside the shortest allowed active title.
    pub counted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocumentHeader {
    pub files: Bounds,
    /// The island holding the tabs, any overflow control and plus.
    pub strip: Bounds,
    pub tabs: Fit,
    pub overflow: Option<Overflow>,
    /// The plus button inside the strip.
    pub plus: Bounds,
    pub file: Option<Bounds>,
}

impl DocumentHeader {
    /// Leading edge of the overflow control while tabs are hidden.
    pub fn overflow_start(&self) -> Option<f32> {
        self.overflow
            .map(|overflow| self.plus.start - GAP - overflow.width)
    }
}

/// Center the strip in the client. Shift it only to keep a draggable gap
/// beside Files and File, then shorten tabs. The overflow count goes
/// before the active title does. Plus never folds away.
pub fn document_header(input: HeaderInput<'_>) -> DocumentHeader {
    let button = header(input.client).button;
    let island = button + 2. * ISLAND_INSET;
    let files = Bounds {
        start: input.leading,
        end: input.leading + island,
    };
    let trailing = input.client - input.trailing;
    let file = input.file.then_some(Bounds {
        start: trailing - island,
        end: trailing,
    });
    let left = files.end + DRAG_GAP;
    let right = file.map_or(trailing, |file| file.start - DRAG_GAP);
    let minimum = input
        .tabs
        .get(input.active)
        .map_or(MIN_ACTIVE_TAB, |width| width.min(MIN_ACTIVE_TAB));
    let fit = |overflow: f32| {
        tabs::fit_open(
            input.tabs,
            input.active,
            minimum,
            right - left - island - GAP,
            GAP,
            overflow + GAP,
        )
    };
    let counted_width = input.overflow.max(button);
    let counted_fit = fit(counted_width);
    let counted = counted_fit != Fit::OverflowOnly;
    let (tabs, overflow_width) = if counted {
        (counted_fit, counted_width)
    } else {
        (fit(button), button)
    };
    let hidden = match &tabs {
        Fit::Hidden => 0,
        Fit::OverflowOnly => input.tabs.len(),
        Fit::Visible { tabs, .. } => input.tabs.len() - tabs.len(),
    };
    let overflow = (hidden > 0).then_some(Overflow {
        width: overflow_width,
        hidden,
        counted,
    });
    // Every item before plus carries one trailing gap.
    let run = match &tabs {
        Fit::Hidden | Fit::OverflowOnly => 0.,
        Fit::Visible {
            tabs, active_width, ..
        } => {
            let shown = tabs.clone().map(|index| {
                GAP + if index == input.active {
                    *active_width
                } else {
                    input.tabs[index]
                }
            });
            shown.sum::<f32>()
        }
    } + overflow.map_or(0., |overflow| overflow.width + GAP);
    let width = island + run;
    let start = (0.5 * (input.client - width)).min(right - width).max(left);
    let end = start + width;
    DocumentHeader {
        files,
        strip: Bounds { start, end },
        tabs,
        overflow,
        plus: Bounds {
            start: end - ISLAND_INSET - button,
            end: end - ISLAND_INSET,
        },
        file,
    }
}

/// Align a menu with its trigger, then keep it inside both client margins.
pub fn menu_left(trigger: f32, width: f32, client: f32) -> f32 {
    trigger.min(client - MENU_MARGIN - width).max(MENU_MARGIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(client: f32, leading: f32, trailing: f32, tabs: &[f32]) -> DocumentHeader {
        fit_counted(client, leading, trailing, tabs, 0.)
    }

    fn fit_counted(
        client: f32,
        leading: f32,
        trailing: f32,
        tabs: &[f32],
        overflow: f32,
    ) -> DocumentHeader {
        document_header(HeaderInput {
            client,
            leading,
            trailing,
            file: true,
            tabs,
            active: 0,
            overflow,
        })
    }

    #[test]
    fn one_document_is_centered_with_plus_after_its_tab() {
        let header = fit(1080., 100., 14., &[120.]);
        let bounds = |start, end| Bounds { start, end };
        assert_eq!(header.files, bounds(100., 140.));
        assert_eq!(header.strip, bounds(459., 621.));
        assert_eq!(header.plus, bounds(585., 617.));
        assert_eq!(header.file, Some(bounds(1026., 1066.)));
        assert_eq!(
            header.tabs,
            Fit::Visible {
                tabs: 0..1,
                active_width: 120.,
                overflow: false,
            }
        );
    }

    #[test]
    fn compact_native_buttons_shift_the_strip_before_the_title_shortens() {
        // Caption buttons and their gap occupy 141.25 px.
        let short = fit(430., 4., 141.25, &[110.]);
        assert_eq!(short.strip.end, 238.75);
        assert_eq!(short.strip.width(), 146.);
        let long = fit(430., 4., 141.25, &[300.]);
        assert_eq!((long.strip.start, long.strip.end), (54., 238.75));
        assert_eq!(
            long.tabs,
            Fit::Visible {
                tabs: 0..1,
                active_width: 148.75,
                overflow: false,
            }
        );
        let crowded = fit(430., 4., 141.25, &[180., 180.]);
        assert_eq!(
            crowded.tabs,
            Fit::Visible {
                tabs: 0..1,
                active_width: 120.75,
                overflow: true,
            }
        );
    }

    #[test]
    fn overflow_drops_its_count_before_the_active_title_gets_too_short() {
        let at = |width| fit_counted(430., 4., 141.25, &[180.; 12], width);
        for (width, active, expected, counted) in
            [(42., 104.75, 42., true), (43., 120.75, 26., false)]
        {
            let header = at(width);
            assert_eq!(
                header.tabs,
                Fit::Visible {
                    tabs: 0..1,
                    active_width: active,
                    overflow: true,
                }
            );
            assert_eq!(
                header.overflow,
                Some(Overflow {
                    width: expected,
                    hidden: 11,
                    counted,
                })
            );
            assert_eq!((header.strip.start, header.strip.end), (54., 238.75));
            // Its menu starts under the control, after the active tab.
            let after_tab = 54. + ISLAND_INSET + active + GAP;
            assert_eq!(header.overflow_start(), Some(after_tab));
        }
        let wide = fit_counted(1080., 100., 14., &[180., 180.], 42.);
        assert_eq!(wide.overflow, None);
        assert_eq!(wide.overflow_start(), None);
    }

    #[test]
    fn controls_stay_ordered_with_drag_gaps_at_every_width() {
        for client in [430., 630., 630.25, 735., 930., 930.25, 1080., 5120.] {
            for (leading, trailing) in [(4., 4.), (104., 14.), (4., 141.25)] {
                for tabs in [&[90.][..], &[212.], &[212., 185.], &[212.; 40]] {
                    let header = fit(client, leading, trailing, tabs);
                    let file = header.file.expect("File");
                    assert!(header.strip.start - header.files.end >= DRAG_GAP);
                    assert!(file.start - header.strip.end >= DRAG_GAP - 0.01);
                    assert_eq!(file.end, client - trailing);
                    assert!(header.plus.start >= header.strip.start + ISLAND_INSET);
                    let Fit::Visible { active_width, .. } = header.tabs else {
                        panic!("active title folded away at {client}");
                    };
                    assert!(active_width >= tabs[0].min(MIN_ACTIVE_TAB));
                }
            }
        }
    }

    #[test]
    fn menus_follow_their_trigger_and_keep_both_margins() {
        assert_eq!(menu_left(585., 252., 1080.), 585.);
        assert_eq!(menu_left(208.75, 252., 430.), 168.);
        assert_eq!(menu_left(4., 304., 430.), 10.);
    }
}
