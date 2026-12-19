//! Portable workspace geometry in logical pixels.

use super::{header, panels::Bounds};

const DRAG_GAP: f32 = 16.;

/// A compressed header needs one Files control, the overflow trigger and
/// a drag gap on either side of the tab lane.
pub fn editor_minimum(
    client: f32,
    native_leading: f32,
    native_trailing: f32,
    inset: f32,
    overflow: f32,
) -> f32 {
    let style = header(client);
    let files_left = (native_leading + style.gap).max(style.edge);
    let files_end = files_left + style.button + 2. * inset;
    let tab_start = style.edge.max(files_end + DRAG_GAP);
    let tab_end_inset = style.edge.max(native_trailing + DRAG_GAP);
    let header = tab_start + overflow + 2. * inset + tab_end_inset;
    header.max(super::panels::MIN_EDITOR_WIDTH)
}

#[test]
fn compressed_header_can_raise_the_reading_floor() {
    assert_eq!(editor_minimum(930., 0., 160., 5., 26.), 430.);
    assert!(editor_minimum(930., 0., 390., 5., 26.) > 430.);
}

pub struct HeaderLane {
    pub files_left: f32,
    pub files_width: f32,
    pub tab_left: f32,
    pub tab_room: f32,
    native_edge: f32,
}

pub struct HeaderIslands {
    pub files: Bounds,
    pub tabs: Option<Bounds>,
    pub native_edge: f32,
}

impl HeaderLane {
    pub fn islands(&self, tab_width: f32) -> HeaderIslands {
        let start = self.tab_left + 0.5 * (self.tab_room - tab_width);
        HeaderIslands {
            files: Bounds {
                start: self.files_left,
                end: self.files_left + self.files_width,
            },
            tabs: (tab_width > 0.).then_some(Bounds {
                start,
                end: start + tab_width,
            }),
            native_edge: self.native_edge,
        }
    }
}

pub fn header_lane(
    client: f32,
    editor: Bounds,
    native_leading: f32,
    native_trailing: f32,
    files_inset: f32,
) -> HeaderLane {
    let style = header(client);
    let native_edge = client - native_trailing;
    let files_left = (native_leading + style.gap).max(style.edge);
    let files_width = style.button + 2. * files_inset;
    let tab_left = (editor.start + style.edge).max(files_left + files_width + DRAG_GAP);
    let tab_end = (editor.end - style.edge).min(native_edge - DRAG_GAP);
    HeaderLane {
        files_left,
        files_width,
        tab_left,
        tab_room: (tab_end - tab_left).max(0.),
        native_edge,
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
