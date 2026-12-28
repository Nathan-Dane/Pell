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
const MIN_DRAG_GAP: f32 = 4.;
const MENU_MARGIN: f32 = 10.;

pub struct HeaderInput<'a> {
    pub client: f32,
    /// The document pane in client coordinates. The tabs center on it.
    pub pane: Bounds,
    /// First position clear of native controls at the leading edge.
    pub leading: f32,
    /// Distance from the client's trailing edge, clear of native controls.
    pub trailing: f32,
    /// Whether File may have its own control beside More.
    pub file: bool,
    /// Offer a view destination in the trailing island.
    pub view: bool,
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
    /// The plus button inside the strip, unless it folded into More.
    pub plus: Option<Bounds>,
    /// The island holding File, the view destination, Styles and More.
    pub trailing: Bounds,
    /// The File button inside the trailing island, unless it folded into More.
    pub file: Option<Bounds>,
    /// The view destination, unless it folded into More.
    pub view: Option<Bounds>,
    /// Table styles stays beside More even when View folds.
    pub brush: Option<Bounds>,
    /// The More button, which is always present.
    pub more: Bounds,
}

impl DocumentHeader {
    /// Leading edge of the overflow control while tabs are hidden.
    pub fn overflow_start(&self) -> Option<f32> {
        let end = self
            .plus
            .map_or(self.strip.end - ISLAND_INSET, |plus| plus.start - GAP);
        self.overflow.map(|overflow| end - overflow.width)
    }

    /// The button a file menu opens from. More stands in for a folded one.
    pub fn menu_face(&self, trailing: bool) -> Bounds {
        let face = if trailing { self.file } else { self.plus };
        face.unwrap_or(self.more)
    }
}

/// Center the strip on the document pane. Shift it only to keep a draggable gap
/// beside Files and the trailing island, then hide inactive tabs and shorten
/// the active one. File folds into More next, followed by plus. The overflow
/// count goes only when both are folded and the title still has no room.
pub fn document_header(input: HeaderInput<'_>) -> DocumentHeader {
    document_header_with_styles(input, false)
}

/// Reserve the Styles brush in both table and source views. Only fold the
/// view switch when even the narrowest drag gaps cannot keep the active tab.
pub fn document_header_with_styles(input: HeaderInput<'_>, brush: bool) -> DocumentHeader {
    let button = header(input.client).button;
    let step = button + GAP;
    let styles = if brush { step } else { 0. };
    let files = Bounds {
        start: input.leading,
        end: input.leading + button + 2. * ISLAND_INSET,
    };
    let left = files.end + DRAG_GAP;
    let trailing = |file: bool, view: bool| {
        let end = input.client - input.trailing;
        let buttons = button + styles + if file { step } else { 0. } + if view { step } else { 0. };
        Bounds {
            start: end - buttons - 2. * ISLAND_INSET,
            end,
        }
    };
    // Room inside the strip for the tabs and any overflow control.
    let room = |file: bool, plus: bool, view: bool| {
        let plus = if plus { GAP + button } else { 0. };
        trailing(file, view).start - DRAG_GAP - left - 2. * ISLAND_INSET - plus
    };
    let counted_width = input.overflow.max(button);
    let several = input.tabs.len() > 1;
    let reserve = if several { counted_width + GAP } else { 0. };
    let total = input.tabs.iter().sum::<f32>() + GAP * input.tabs.len().saturating_sub(1) as f32;
    // Use the same shortest title for every tab. Folding must not depend on
    // which one is active, or controls would move when switching tabs.
    let (file, plus) = [(input.file, true), (false, true)]
        .into_iter()
        .find(|&(file, plus)| {
            let room = room(file, plus, input.view);
            total <= room || room - reserve >= MIN_ACTIVE_TAB
        })
        .unwrap_or((false, false));
    // After folding both buttons and dropping the count, a wide native
    // caption can still crowd out the active tab. Borrow equally from the
    // two drag gaps, keeping a draggable strip on each side.
    let needed = total.min(MIN_ACTIVE_TAB + if several { step } else { 0. });
    let view =
        input.view && (!brush || room(file, plus, true) + 2. * (DRAG_GAP - MIN_DRAG_GAP) >= needed);
    let room = room(file, plus, view);
    let reclaim = ((needed - room) / 2.)
        .ceil()
        .clamp(0., DRAG_GAP - MIN_DRAG_GAP);
    let left = left - reclaim;
    let room = room + 2. * reclaim;
    let trailing = trailing(file, view);
    let more = Bounds {
        start: trailing.end - ISLAND_INSET - button,
        end: trailing.end - ISLAND_INSET,
    };
    let file = file.then_some(Bounds {
        start: trailing.start + ISLAND_INSET,
        end: trailing.start + ISLAND_INSET + button,
    });
    let right = trailing.start - DRAG_GAP + reclaim;
    let minimum = input
        .tabs
        .get(input.active)
        .map_or(MIN_ACTIVE_TAB, |width| width.min(MIN_ACTIVE_TAB));
    let fit = |overflow: f32| {
        tabs::fit_open(input.tabs, input.active, minimum, room, GAP, overflow + GAP)
    };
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
    // Every item here carries one trailing gap, which plus needs.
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
    let content = if plus {
        run + button
    } else {
        (run - GAP).max(0.)
    };
    let width = content + 2. * ISLAND_INSET;
    let start = (0.5 * (input.pane.start + input.pane.end - width))
        .min(right - width)
        .max(left);
    let end = start + width;
    DocumentHeader {
        files,
        strip: Bounds { start, end },
        tabs,
        overflow,
        plus: plus.then_some(Bounds {
            start: end - ISLAND_INSET - button,
            end: end - ISLAND_INSET,
        }),
        trailing,
        file,
        view: view.then_some(Bounds {
            start: more.start - styles - step,
            end: more.start - styles - GAP,
        }),
        brush: brush.then_some(Bounds {
            start: more.start - step,
            end: more.start - GAP,
        }),
        more,
    }
}

/// Align a menu with its trigger, then keep it inside both client margins.
pub fn menu_left(trigger: f32, width: f32, client: f32) -> f32 {
    trigger.min(client - MENU_MARGIN - width).max(MENU_MARGIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(client: f32) -> Bounds {
        Bounds {
            start: 0.,
            end: client,
        }
    }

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
            pane: whole(client),
            leading,
            trailing,
            file: true,
            view: false,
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
        assert_eq!(header.plus, Some(bounds(585., 617.)));
        assert_eq!(header.trailing, bounds(992., 1066.));
        assert_eq!(header.file, Some(bounds(996., 1028.)));
        assert_eq!(header.more, bounds(1030., 1062.));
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
        assert_eq!(short.strip.end, 210.75);
        assert_eq!(short.strip.width(), 146.);
        let long = fit(430., 4., 141.25, &[300.]);
        assert_eq!((long.strip.start, long.strip.end), (54., 210.75));
        assert!(short.file.is_some() && long.file.is_some());
        assert_eq!(
            long.tabs,
            Fit::Visible {
                tabs: 0..1,
                active_width: 120.75,
                overflow: false,
            }
        );
        // A second tab needs the overflow control, so File gives up its place.
        let crowded = fit(430., 4., 141.25, &[180., 180.]);
        assert_eq!(crowded.file, None);
        assert!(crowded.plus.is_some());
        assert_eq!(crowded.strip.end, 238.75);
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
    fn file_then_plus_fold_before_the_overflow_loses_its_count() {
        // Wider native buttons leave less room than any supported caption.
        for (trailing, width, active, expected, counted, plus) in [
            (141.25, 42., 104.75, 42., true, true),
            (141.25, 43., 131.75, 43., true, false),
            (180., 43., 110., 26., false, false),
        ] {
            let header = fit_counted(430., 4., trailing, &[180.; 12], width);
            assert_eq!(header.file, None);
            assert_eq!(header.plus.is_some(), plus);
            assert_eq!(header.menu_face(true), header.more);
            assert_eq!(header.menu_face(false), header.plus.unwrap_or(header.more));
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
            let end = 430. - trailing - 34. - DRAG_GAP;
            assert_eq!((header.strip.start, header.strip.end), (54., end));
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
                    assert!(header.strip.start - header.files.end >= DRAG_GAP);
                    assert!(header.trailing.start - header.strip.end >= DRAG_GAP - 0.01);
                    assert_eq!(header.trailing.end, client - trailing);
                    assert_eq!(header.more.end, header.trailing.end - ISLAND_INSET);
                    if let Some(file) = header.file {
                        assert_eq!(file.start, header.trailing.start + ISLAND_INSET);
                        assert!((header.more.start - file.end - GAP).abs() < 0.01);
                    }
                    if let Some(plus) = header.plus {
                        assert!(plus.start >= header.strip.start + ISLAND_INSET);
                    }
                    let Fit::Visible { active_width, .. } = header.tabs else {
                        panic!("active title folded away at {client}");
                    };
                    assert!(active_width >= tabs[0].min(MIN_ACTIVE_TAB));
                }
            }
        }
    }

    #[test]
    fn tabs_center_on_an_offset_pane_until_a_neighbor_stops_them() {
        use crate::placement::panels::{self, Side};

        for (client, title, strip) in [
            // Centered on the pane from 252 to 1080.
            (1080., 120., (585., 747.)),
            // The pane from 252 to 735 is centered at 493.5. File stops the strip.
            (735., 300., (299., 639.)),
            // The title takes all the room between Files and File.
            (735., 900., (154., 639.)),
        ] {
            let docked = panels::fit(
                client,
                0.,
                Some(panels::PREFERRED_WIDTH),
                None,
                Side::Leading,
            );
            assert_eq!(docked.editor.start, 252.);
            let place = |pane| {
                document_header(HeaderInput {
                    client,
                    pane,
                    leading: 100.,
                    trailing: header(client).edge,
                    file: true,
                    view: false,
                    tabs: &[title],
                    active: 0,
                    overflow: 0.,
                })
            };
            let (whole, offset) = (place(whole(client)), place(docked.editor));
            assert_eq!((offset.strip.start, offset.strip.end), strip);
            // Only the strip follows the pane. Fitting and the edges stay put.
            assert_eq!(offset.tabs, whole.tabs);
            assert_eq!(offset.files, whole.files);
            assert_eq!(offset.trailing, whole.trailing);
            assert_eq!((offset.file, offset.more), (whole.file, whole.more));
        }
    }

    #[test]
    fn view_destination_shares_folding_drag_space_and_menu_anchors() {
        for client in [430., 630.25, 735., 1080., 5120.] {
            for start in [0., 252.] {
                if start > 0. && client < 735. {
                    continue;
                }
                let input = |view| HeaderInput {
                    client,
                    pane: Bounds { start, end: client },
                    leading: 4.,
                    trailing: 141.25,
                    file: true,
                    view,
                    tabs: &[180.; 12],
                    active: 1,
                    overflow: 43.,
                };
                let original = document_header(input(false));
                assert!(original.view.is_none());
                let layout = document_header(input(true));
                assert_eq!(layout.more, original.more);
                let view = layout.view.expect("destination");
                assert_eq!(view.width(), layout.more.width());
                assert_eq!(view.end + GAP, layout.more.start);
                assert!(layout.strip.end + DRAG_GAP <= layout.trailing.start);
                assert!(layout.files.end + DRAG_GAP <= layout.strip.start);
                if let Some(file) = layout.file {
                    assert_eq!(file.end + GAP, view.start);
                    assert_eq!(layout.menu_face(true), file);
                } else {
                    assert_eq!(layout.menu_face(true), layout.more);
                    assert_eq!(layout.trailing.start + ISLAND_INSET, view.start);
                }
                if client == 430. {
                    assert!(layout.file.is_none() && layout.plus.is_none());
                    assert!(layout.overflow.is_some());
                }
                if client >= 735. {
                    assert!(layout.file.is_some() && layout.plus.is_some());
                }
            }
        }
    }

    #[test]
    fn narrow_caption_keeps_the_active_tab_and_two_drag_gaps_after_folding() {
        for trailing in [178., 178.25, 181.] {
            let layout = document_header(HeaderInput {
                client: 430.,
                pane: whole(430.),
                leading: 4.,
                trailing,
                file: true,
                view: true,
                tabs: &[180.; 12],
                active: 5,
                overflow: 43.,
            });
            assert!(layout.file.is_none() && layout.plus.is_none());
            assert!(layout.view.is_some());
            assert!(!layout.overflow.expect("open tabs").counted);
            assert!(
                matches!(layout.tabs, Fit::Visible {tabs, active_width, overflow:true}
                if tabs == (5..6) && active_width >= MIN_ACTIVE_TAB)
            );
            assert!(layout.strip.start - layout.files.end >= MIN_DRAG_GAP);
            assert!(layout.trailing.start - layout.strip.end >= MIN_DRAG_GAP);
        }
    }

    #[test]
    fn styles_folds_view_only_after_exhausting_the_drag_gaps() {
        let fit = |client, tabs: &[f32], view| {
            document_header_with_styles(
                HeaderInput {
                    client,
                    pane: whole(client),
                    leading: 4.,
                    trailing: 178.,
                    file: true,
                    view,
                    tabs,
                    active: 0,
                    overflow: 43.,
                },
                true,
            )
        };
        let tabs = [212.; 12];
        for (client, visible) in [(430., false), (453.75, false), (454., true), (1080., true)] {
            let layout = fit(client, &tabs, true);
            let brush = layout.brush.expect("Styles stays beside More");
            assert_eq!(brush.end + GAP, layout.more.start);
            assert_eq!(layout.view.is_some(), visible);
            assert!(
                matches!(layout.tabs, Fit::Visible { active_width, .. } if active_width >= MIN_ACTIVE_TAB)
            );
            assert!(layout.strip.start - layout.files.end >= MIN_DRAG_GAP);
            assert!(layout.trailing.start - layout.strip.end >= MIN_DRAG_GAP);
            if !visible {
                assert_eq!(layout, fit(client, &tabs, false));
                assert_eq!(
                    layout.overflow_start().expect("overflow")
                        + layout.overflow.expect("tabs").width,
                    layout.strip.end - ISLAND_INSET
                );
            }
        }
        // One tab needs no overflow button, so View still fits.
        assert!(fit(430., &tabs[..1], true).view.is_some());
        let wide = fit(1080., &tabs, true);
        assert!(wide.plus.is_some());
        assert_eq!(
            wide.file.expect("File").end + GAP,
            wide.view.expect("View").start
        );
    }

    #[test]
    fn switching_tabs_keeps_every_control_in_place() {
        // The active tab's close control adds 27 px wherever it is.
        let faces = |active: usize| {
            let mut tabs = [52., 185., 90., 185.];
            tabs[active] += 27.;
            let header = document_header(HeaderInput {
                client: 430.,
                pane: whole(430.),
                leading: 4.,
                trailing: 141.25,
                file: true,
                view: false,
                tabs: &tabs,
                active,
                overflow: 26.,
            });
            assert!(matches!(header.tabs, Fit::Visible { .. }));
            (header.file, header.plus.is_some(), header.more)
        };
        for active in 1..4 {
            assert_eq!(faces(active), faces(0));
        }
    }

    #[test]
    fn menus_follow_their_trigger_and_keep_both_margins() {
        assert_eq!(menu_left(585., 252., 1080.), 585.);
        assert_eq!(menu_left(208.75, 252., 430.), 168.);
        assert_eq!(menu_left(4., 304., 430.), 10.);
    }
}
