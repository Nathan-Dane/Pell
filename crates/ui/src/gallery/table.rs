//! The gallery supplies the sample, caption insets and disabled file commands.
use super::{Chrome, Host, Palette, application, controls_scroll_insets, is_controls_caption_gap};
use crate::content::table::{grid, tools::FileAvailability};
use gpui::{Context, Div, ScrollEvent, Stateful, Window, prelude::*};
use pell_views::{presentation::gallery_table, window::WindowSessions};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct TablePreset {
    pub large: bool,
    pub header: bool,
    pub pin: bool,
    pub compact: bool,
}

pub(crate) const SAMPLE_FILES: FileAvailability = FileAvailability {
    save: false,
    save_as: false,
};

pub(crate) fn sample(preset: TablePreset) -> WindowSessions {
    let mut sessions = if preset.large {
        gallery_table::large_session()
    } else {
        gallery_table::small_session()
    };
    let mut grid = grid(&mut sessions).expect("built-in sample");
    grid.set_header(preset.header);
    grid.set_requested_pins(usize::from(preset.pin));
    grid.set_compact(preset.compact);
    grid.set_selected(grid.file_record(0).map(|record| (record, 0)));
    sessions
}

impl Host {
    pub(crate) fn gallery_table(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let size = window.viewport_size();
        let caption = self.caption;
        let chrome = Chrome::layout(caption, size.width);
        let (top, _) = controls_scroll_insets(caption, chrome);
        let root = application("table-gallery", p).pt(top);
        let Some((pane, key)) = self.table_pane(p, top, None, SAMPLE_FILES, window, cx) else {
            return root.track_focus(&self.grid_focus);
        };
        root.child(pane)
            .on_scroll(cx.listener(move |host, event: &ScrollEvent, _, cx| {
                if event.position.y < top
                    && !is_controls_caption_gap(caption, chrome, size.width, top, event.position)
                {
                    return;
                }
                host.scroll_table(key, gpui::point(gpui::px(0.), top), event, cx);
            }))
    }
}

#[test]
fn selection_starts_at_the_first_cell() {
    let mut sessions = sample(TablePreset::default());
    assert_eq!(sessions.count(), 1);
    let grid = grid(&mut sessions).expect("grid");
    assert_eq!(grid.selected, Some((0, 0)));
}
