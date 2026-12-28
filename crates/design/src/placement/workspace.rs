//! Portable workspace geometry in logical pixels.

use super::{
    panels::Bounds,
    shell::{self, DocumentHeader, GAP, HeaderInput},
};
use crate::ISLAND_INSET;

/// A space name shortens before it takes more of the header than this.
const MAX_SPACE: f32 = 168.;
const MIN_SPACE: f32 = 60.;

/// The desktop's document header with the space beside Files and a search
/// button between File and More.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub toggle: Bounds,
    /// The space button, unless the window has no room for its name.
    pub space: Option<Bounds>,
    pub find: Bounds,
    pub document: DocumentHeader,
}

/// `space` is the measured width of the space button. Beside a docked sidebar
/// the button instead ends the island at the sidebar's edge.
pub fn header(input: HeaderInput<'_>, space: Option<f32>, sidebar: Option<f32>) -> Header {
    let button = super::header(input.client).button;
    let leading = input.leading;
    let toggle = Bounds {
        start: leading + ISLAND_INSET,
        end: leading + ISLAND_INSET + button,
    };
    let space = space.map(|measured| {
        let start = toggle.end + GAP;
        let width = match sidebar {
            Some(edge) => edge - ISLAND_INSET - start,
            None => measured.min(MAX_SPACE),
        };
        Bounds {
            start,
            end: start + width.max(MIN_SPACE),
        }
    });
    let before = space.map_or(0., |space| space.width() + GAP);
    let after = button + GAP;
    let mut document = shell::document_header(HeaderInput {
        leading: leading + before,
        trailing: input.trailing + after,
        ..input
    });
    document.files.start = leading;
    // Search takes the place More has on the desktop, and More moves outside it.
    let find = document.more;
    document.more = Bounds {
        start: find.start + after,
        end: find.end + after,
    };
    document.trailing.end += after;
    Header {
        toggle,
        space,
        find,
        document,
    }
}

#[test]
fn the_header_keeps_its_ends_and_meets_the_docked_sidebar() {
    for (client, leading, edge) in [
        (1250., 93., Some(274.)),
        (735., 76., Some(210.)),
        (735., 10., Some(274.)),
        (640., 93., None),
        (430., 77., None),
    ] {
        let space = (client > super::COMPACT_WIDTH).then_some(132.);
        let input = |tabs| HeaderInput {
            client,
            pane: Bounds {
                start: edge.unwrap_or(0.),
                end: client,
            },
            leading,
            trailing: 10.,
            file: true,
            view: false,
            tabs,
            active: 0,
            overflow: 40.,
        };
        for tabs in [&[][..], &[120.][..], &[212.; 9][..]] {
            let header = header(input(tabs), space, edge);
            let document = &header.document;
            assert_eq!(document.files.start, leading);
            assert_eq!(document.trailing.end, client - 10.);
            assert_eq!(header.space.is_some(), space.is_some());
            if let (Some(space), Some(edge)) = (header.space, edge) {
                assert_eq!(space.end + ISLAND_INSET, edge);
                assert_eq!(document.files.end, edge);
            }
            assert_eq!(document.more.end + ISLAND_INSET, document.trailing.end);
            assert_eq!(header.find.end + GAP, document.more.start);
            if let Some(file) = document.file {
                assert_eq!(file.end + GAP, header.find.start);
            }
            // The window can still be dragged beside the tabs.
            assert!(document.strip.start - document.files.end >= 16.);
            assert!(document.trailing.start - document.strip.end >= 16.);
        }
    }
}

pub struct Reading {
    pub left: f32,
    pub width: f32,
    pub top: f32,
    pub end: f32,
    pub text: f32,
    pub title: f32,
}

pub fn reading(client: f32, pane: f32) -> Reading {
    const MEASURE: f32 = 596.;
    const RAIL_GUTTER: f32 = 54.;
    const TAIL_GUTTER: f32 = 34.;
    const SCROLLBAR_GUTTER: f32 = 10.;
    let available = (pane - SCROLLBAR_GUTTER).max(0.);
    let compact = pane <= 520.;
    let text = if compact {
        16.
    } else {
        (client * 0.0152).clamp(17., 20.)
    };
    Reading {
        left: ((available - MEASURE) / 2.)
            .min(available - MEASURE - TAIL_GUTTER)
            .max(RAIL_GUTTER),
        width: (available - RAIL_GUTTER - TAIL_GUTTER).clamp(0., MEASURE),
        top: (client * 0.085).clamp(89., 116.),
        end: 132.,
        text,
        title: text * if compact { 1.9 } else { 2.16 },
    }
}

#[test]
fn reading_keeps_the_study_gutters_in_compact_normal_and_docked_panes() {
    for (client, pane, left, width, top, text, title) in [
        (430., 430., 54., 332., 89., 16., 30.4),
        (740., 740., 67., 596., 89., 17., 36.72),
        (740., 488., 54., 390., 89., 16., 30.4),
        (1600., 1300., 347., 596., 116., 20., 43.2),
    ] {
        let reading = reading(client, pane);
        assert_eq!(reading.left, left);
        assert_eq!(reading.width, width);
        assert_eq!(reading.top, top);
        assert_eq!(reading.end, 132.);
        assert_eq!(reading.text, text);
        assert!((reading.title - title).abs() < 0.001);
    }
}
