//! The inset Files sidebar in logical pixels. It docks beside the document
//! while the editor keeps its minimum width. A narrower window shows a sheet.
use super::{
    GROUP, TOP, header,
    panels::{self, Bounds, MAX_WIDTH, MIN_EDITOR_WIDTH, MIN_WIDTH, Side},
};

/// Room beside a sheet for file warnings. The preferred width leaves this much
/// in the smallest window, so a wider saved dock may not take it.
const NOTICE_LANE: f32 = 174.;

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
    let sheet = fit.sheet.map_or(0., |sheet| {
        let room = (client - header.edge - NOTICE_LANE).max(MIN_WIDTH);
        sheet.bounds.width().min(room)
    });
    let width = fit
        .leading
        .map_or(sheet, Bounds::width)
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

/// How wide the dock is and how wide it can become. [`MIN_WIDTH`] always fits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub width: f32,
    pub max: f32,
}

/// The dock's resize limits, or none where only a sheet fits.
pub fn limits(client: f32, saved: f32) -> Option<Limits> {
    let dock = place(client, saved);
    dock.docked.then(|| Limits {
        width: dock.panel.width(),
        max: place(client, MAX_WIDTH).panel.width(),
    })
}

impl Limits {
    /// The width to save, or none if the dock would not move. Keep the saved
    /// width then, because it can be wider than this window shows.
    pub fn request(self, width: f32) -> Option<f32> {
        let width = panels::resize_width(width).min(self.max);
        (width != self.width).then_some(width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panels::PREFERRED_WIDTH;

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

    #[test]
    fn a_wide_saved_dock_leaves_room_for_warnings_beside_the_sheet() {
        for (client, width) in [(430., 252.), (560., 382.), (630., 420.), (734., 420.)] {
            let sheet = place(client, MAX_WIDTH);
            assert!(!sheet.docked);
            assert_eq!(sheet.panel.width(), width, "{client}");
            assert!(client - sheet.panel.end >= NOTICE_LANE, "{client}");
        }
        assert_eq!(place(430., MIN_WIDTH).panel.width(), MIN_WIDTH);
    }

    #[test]
    fn resize_limits_keep_the_editor_minimum_beside_the_inset() {
        assert_eq!(limits(734., PREFERRED_WIDTH), None);
        for (client, max) in [(735., 295.), (859., 419.), (860., 420.), (1080., 420.)] {
            let limits = limits(client, PREFERRED_WIDTH).expect("dock");
            assert_eq!((limits.width, limits.max), (PREFERRED_WIDTH, max));
            assert_eq!(limits.request(f32::MAX), Some(max));
            assert_eq!(limits.request(0.), Some(MIN_WIDTH));
            assert_eq!(limits.request(PREFERRED_WIDTH), None);
            assert!(place(client, max).pane.width() >= MIN_EDITOR_WIDTH);
        }
        // A narrowed dock is already at its limit.
        let narrowed = limits(735., MAX_WIDTH).expect("dock");
        assert_eq!(narrowed.request(narrowed.width), None);
        assert_eq!(narrowed.request(MAX_WIDTH), None);
    }
}
