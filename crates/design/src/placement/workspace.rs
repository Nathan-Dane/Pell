//! Portable workspace geometry in logical pixels.

use super::{header, panels::Bounds};

const DRAG_GAP: f32 = 16.;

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
    pub width: f32,
    pub top: f32,
    pub end: f32,
    pub text: f32,
    pub title: f32,
}

pub fn reading(client: f32, pane: f32) -> Reading {
    let fraction = if client <= 930. { 0.84 } else { 0.82 };
    let text = (client * 0.0152).clamp(17., 20.);
    Reading {
        width: (pane * fraction).min(596.),
        top: (client * 0.085).clamp(89., 116.),
        end: 132.,
        text,
        title: text * if pane <= 520. { 1.9 } else { 2.16 },
    }
}

#[test]
fn reading_uses_the_editor_pane_and_centers_the_study_measure() {
    for (client, pane, width, top) in [
        (430., 430., 361.2, 89.),
        (740., 488., 409.92, 89.),
        (1000., 660., 541.2, 89.),
        (1600., 1300., 596., 116.),
    ] {
        let reading = reading(client, pane);
        assert!((reading.width - width).abs() < 0.001);
        assert_eq!(reading.top, top);
        assert_eq!(reading.end, 132.);
    }
}
