//! The inset Files sidebar in logical pixels. It docks beside the document
//! while the editor keeps its minimum width. A narrower window shows a sheet.
use super::{
    GROUP, TOP, header,
    panels::{self, Bounds, MIN_EDITOR_WIDTH, Side},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The visible panel, inset from the window edge.
    pub panel: Bounds,
    /// Below the header, whose controls stay in place.
    pub top: f32,
    /// The document's bounds while the panel is showing.
    pub pane: Bounds,
    pub docked: bool,
}

/// Fit the open sidebar. A narrower dock leaves the saved width unchanged.
pub fn place(client: f32, saved: f32) -> Placement {
    let header = header(client);
    // The dock's inset comes out of the space beside the editor.
    let fit = panels::fit(
        client,
        MIN_EDITOR_WIDTH + header.edge,
        Some(saved),
        None,
        Side::Leading,
    );
    let docked = fit.leading.is_some();
    let width = fit
        .leading
        .or(fit.sheet.map(|sheet| sheet.bounds))
        .map_or(0., Bounds::width)
        .min((fit.editor.end - 2. * header.edge).max(0.));
    let panel = Bounds {
        start: header.edge,
        end: header.edge + width,
    };
    Placement {
        panel,
        top: TOP + GROUP + header.gap,
        pane: Bounds {
            start: if docked { panel.end } else { 0. },
            end: fit.editor.end,
        },
        docked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panels::{MAX_WIDTH, PREFERRED_WIDTH};

    #[test]
    fn every_breakpoint_keeps_the_approved_inset_and_pane() {
        for (client, docked, left, top, pane) in [
            (430., false, 4., 54., 430.),
            (630., false, 4., 54., 630.),
            (631., false, 10., 58., 631.),
            (734., false, 10., 58., 734.),
            (735., true, 10., 58., 473.),
            (740., true, 10., 58., 478.),
            (930., true, 10., 58., 668.),
            (931., true, 14., 61., 665.),
            (1080., true, 14., 61., 814.),
            (5120., true, 14., 61., 4854.),
        ] {
            let place = place(client, PREFERRED_WIDTH);
            assert_eq!(place.docked, docked, "{client}");
            assert_eq!((place.panel.start, place.top), (left, top), "{client}");
            assert_eq!(place.panel.width(), PREFERRED_WIDTH, "{client}");
            assert_eq!(place.pane.width(), pane, "{client}");
            assert_eq!(place.pane.end, client);
        }
    }

    #[test]
    fn a_wide_saved_panel_narrows_before_the_editor_does() {
        for (client, width) in [(735., 295.), (859., 419.), (860., 420.), (1080., 420.)] {
            let place = place(client, MAX_WIDTH);
            assert!(place.docked);
            assert_eq!(place.panel.width(), width, "{client}");
            assert!(place.pane.width() >= MIN_EDITOR_WIDTH);
        }
        // A sheet always leaves part of the document to press.
        let sheet = place(430., MAX_WIDTH);
        assert!(!sheet.docked && sheet.panel.end < 430.);
    }
}
