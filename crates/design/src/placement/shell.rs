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
}

#[derive(Clone, Debug, PartialEq)]
pub struct DocumentHeader {
    pub files: Bounds,
    /// The island holding the tabs, any overflow control and plus.
    pub strip: Bounds,
    pub tabs: Fit,
    /// The plus button inside the strip.
    pub plus: Bounds,
    pub file: Option<Bounds>,
}

/// Center the strip in the client. Shift it only to keep a draggable gap
/// beside Files and File, then shorten tabs. Plus never folds away.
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
    let tabs = tabs::fit_open(
        input.tabs,
        input.active,
        minimum,
        right - left - island - GAP,
        GAP,
        button + GAP,
    );
    // Every item before plus carries one trailing gap.
    let run = match &tabs {
        Fit::Hidden => 0.,
        Fit::OverflowOnly => button + GAP,
        Fit::Visible {
            tabs,
            active_width,
            overflow,
        } => {
            let shown = tabs.clone().map(|index| {
                GAP + if index == input.active {
                    *active_width
                } else {
                    input.tabs[index]
                }
            });
            shown.sum::<f32>() + if *overflow { button + GAP } else { 0. }
        }
    };
    let width = island + run;
    let start = (0.5 * (input.client - width)).min(right - width).max(left);
    let end = start + width;
    DocumentHeader {
        files,
        strip: Bounds { start, end },
        tabs,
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
        document_header(HeaderInput {
            client,
            leading,
            trailing,
            file: true,
            tabs,
            active: 0,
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
    fn controls_stay_ordered_with_drag_gaps_at_every_width() {
        for client in [430., 630., 630.25, 735., 930., 930.25, 1080., 5120.] {
            for (leading, trailing) in [(4., 4.), (104., 14.), (4., 141.25)] {
                for tabs in [&[90.][..], &[187.], &[187., 160.], &[187.; 40]] {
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
