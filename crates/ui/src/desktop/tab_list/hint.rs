//! The full name and path of a list row. The pointer and the keyboard each
//! have a hint, and the last input decides which one can show. Both keep only
//! the row's identity and read the live documents each time they draw.
use super::{Choice, Surface};
use crate::{
    Host, Palette,
    desktop::current_hint,
    icon::{HintMetrics, device_length, hint_face, hint_lines, pointer_hint},
};
use gpui::{
    AvailableSpace, Bounds, Context, FocusHandle, KeyDownEvent, Pixels, Render, Subscription, Task,
    WeakEntity, Window, canvas, point, prelude::*, px, size,
};
use pell_views::{
    presentation::{CloseRequest, files::labels},
    window::WindowSessions,
};
use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

/// As long as GPUI waits before it shows a tooltip.
const DELAY: Duration = Duration::from_millis(500);
/// Space between a row and its hint.
const GAP: f32 = 4.;
/// Space between a hint and the window's edge.
const MARGIN: f32 = 8.;

/// The hint for the row the keyboard last reached. A scroll, lost focus or any
/// key that does not turn its page ends it. Only another move starts a new one.
#[derive(Default)]
pub(super) struct KeyHint {
    serial: u64,
    request: Option<Request>,
    /// Shared with the row, which learns its page count when it is placed.
    pages: Rc<Pages>,
}

#[derive(Default)]
struct Pages {
    current: Cell<usize>,
    /// The pages of the hint in the last frame, or zero without one.
    count: Cell<usize>,
}

struct Request {
    epoch: u64,
    choice: Choice,
    ready: bool,
    /// Dropping these stops the delay and the wait for lost focus.
    _pending: Option<(Task<()>, Subscription)>,
}

impl KeyHint {
    /// Replace any earlier request. The delay must return this serial.
    fn arm(&mut self, epoch: u64, choice: Choice) -> u64 {
        self.serial += 1;
        self.pages.current.set(0);
        self.pages.count.set(0);
        self.request = Some(Request {
            epoch,
            choice,
            ready: false,
            _pending: None,
        });
        self.serial
    }

    /// Finish the delay. Return false if its request has ended.
    fn settle(&mut self, serial: u64) -> bool {
        match &mut self.request {
            Some(request) if self.serial == serial => {
                request.ready = true;
                true
            }
            _ => false,
        }
    }

    /// Return whether a hint may have been showing.
    fn cancel(&mut self) -> bool {
        self.pages.count.set(0);
        self.request.take().is_some_and(|request| request.ready)
    }

    /// Whether the hint belongs to this row on the surface where it began.
    pub(super) fn names(&self, epoch: u64, choice: &Choice) -> bool {
        self.request
            .as_ref()
            .is_some_and(|r| r.ready && r.epoch == epoch && r.choice == *choice)
    }

    /// Forget the last frame's pages. Only a hint that paints sets them again.
    pub(super) fn clear_pages(&self) {
        self.pages.count.set(0);
    }
}

impl Pages {
    /// Show the chosen page, or the last one if there are fewer now.
    fn show(&self, count: usize) -> usize {
        self.count.set(count);
        let page = self.current.get().min(count - 1);
        self.current.set(page);
        page
    }

    /// Whether the key belongs to a hint with more pages. It stops at each end.
    fn turn(&self, key: &str) -> bool {
        let count = self.count.get();
        if count < 2 {
            return false;
        }
        let page = self.current.get();
        self.current.set(match key {
            "pagedown" => (page + 1).min(count - 1),
            "pageup" => page.saturating_sub(1),
            _ => return false,
        });
        true
    }
}

impl Host {
    /// Start the delay for a row that just took focus from the keyboard.
    pub(super) fn arm_key_hint(
        &mut self,
        surface: Surface,
        choice: Choice,
        focus: &FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = self.list_epoch(surface);
        let Some(list) = self.tabs.lists.slot(surface) else {
            return;
        };
        let serial = list.hint.arm(epoch, choice);
        let blur = cx.on_blur(focus, window, |host, _, cx| host.cancel_key_hints(cx));
        let timer = cx.background_executor().timer(DELAY);
        let delay = cx.spawn(async move |host, cx| {
            timer.await;
            let _ = host.update(cx, |host, cx| {
                let list = host.tabs.lists.slot(surface).as_mut();
                if list.is_some_and(|list| list.hint.settle(serial)) {
                    cx.notify();
                }
            });
        });
        if let Some(request) = &mut list.hint.request {
            request._pending = Some((delay, blur));
        }
    }

    /// Turn the page of a hint that is showing. Rows have no other use for
    /// these keys, and focus stays where it is.
    pub(crate) fn key_hint_key(
        &mut self,
        surface: Surface,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let turned = !key.modifiers.modified()
            && self.tabs.lists.get(surface).is_some_and(|list| {
                list.focused(window).is_some() && list.hint.pages.turn(&key.key)
            });
        if turned {
            cx.notify();
            window.prevent_default();
            cx.stop_propagation();
        }
        turned
    }

    /// End every hint and its delay, whether or not the window draws again.
    pub(crate) fn cancel_key_hints(&mut self, cx: &mut Context<Self>) {
        for list in self.tabs.lists.iter_mut() {
            if list.hint.cancel() {
                cx.notify();
            }
        }
    }
}

/// The space around a painted row, in whole device pixels of the window. At
/// fractional scales GPUI rounds each row's height, so a place worked out from
/// the row's index drifts further from the real one down a long list.
#[derive(Clone, Copy, Debug)]
struct Space {
    top: i32,
    bottom: i32,
    /// The first and last pixels a hint can use.
    start: i32,
    end: i32,
    gap: i32,
}

impl Space {
    /// `top` and `bottom` are the row's painted edges, already on whole pixels.
    fn new([top, bottom]: [f32; 2], depth: f32, height: f32, scale: f32) -> Self {
        Self {
            top: (top * scale).round() as i32,
            bottom: (bottom * scale).round() as i32,
            start: (MARGIN.max(depth) * scale).ceil() as i32,
            end: ((height - MARGIN) * scale).floor() as i32,
            gap: device_length(GAP, scale),
        }
    }

    /// Where a hint under the row starts. The row can reach into a margin or
    /// under the caption, which the hint must still avoid.
    fn under(self) -> i32 {
        (self.bottom + self.gap).max(self.start)
    }

    /// Where a hint over the row ends, within the same limits.
    fn over(self) -> i32 {
        (self.top - self.gap).min(self.end)
    }

    fn above(self) -> i32 {
        self.over() - self.start
    }

    fn below(self) -> i32 {
        self.end - self.under()
    }

    /// How many text lines each page holds and how many pages there are. A
    /// hint with several pages keeps its last line for the cue.
    fn paginate(self, lines: usize, metrics: HintMetrics) -> Option<(usize, usize)> {
        let capacity = metrics.capacity(self.above().max(self.below()));
        if lines <= capacity {
            return Some((lines, 1));
        }
        let page = capacity.checked_sub(1).filter(|page| *page > 0)?;
        Some((page, lines.div_ceil(page)))
    }

    /// Where a hint of this height starts: under the row, or above it when it
    /// only fits there. Never over the row.
    fn place(self, height: i32) -> Option<i32> {
        if height <= self.below() {
            Some(self.under())
        } else if height <= self.above() {
            Some(self.over() - height)
        } else {
            None
        }
    }
}

/// Paint a hint beside its row once GPUI has placed the row. It takes no
/// input. The row's description already gives screen readers the path.
pub(super) fn key_hint(
    p: Palette,
    hint: &KeyHint,
    row_height: f32,
    depth: Pixels,
    text: String,
) -> impl IntoElement + use<> {
    let pages = hint.pages.clone();
    canvas(
        move |row: Bounds<Pixels>, window, cx| {
            let scale = window.scale_factor();
            let client = window.viewport_size();
            let edges = [row.top(), row.bottom()].map(f32::from);
            let space = Space::new(edges, depth.into(), client.height.into(), scale);
            let lines = hint_lines(&text, window, cx);
            let Some((page_lines, count)) = space.paginate(lines.len(), HintMetrics::at(scale))
            else {
                return;
            };
            let page = pages.show(count);
            let shown = lines.chunks(page_lines).nth(page).unwrap_or_default();
            let cue = (count > 1).then(|| labels::hint_page(page + 1, count));
            // A short last page keeps the cue and the hint in place.
            let blank = if count > 1 {
                page_lines - shown.len()
            } else {
                0
            };
            let mut face = hint_face(
                p,
                shown
                    .iter()
                    .map(|line| text[line.clone()].to_owned())
                    .chain(std::iter::repeat_n(String::new(), blank))
                    .chain(cue),
            )
            .into_any_element();
            let natural = size(AvailableSpace::MaxContent, AvailableSpace::MaxContent);
            let measured = face.layout_as_root(natural, window, cx);
            let height = (f32::from(measured.height) * scale).round() as i32;
            let Some(top) = space.place(height) else {
                pages.count.set(0);
                return;
            };
            let right = client.width - px(MARGIN) - measured.width;
            let left = row.left().min(right).max(px(MARGIN));
            // Draw above the surface, outside the list's clipped rows.
            window.defer_draw(face, point(left, px(top as f32 / scale)), 1, None);
        },
        |_, (), _, _| (),
    )
    .absolute()
    .top_0()
    .left_0()
    .w_full()
    .h(px(row_height))
}

/// The pointer's hint. GPUI keeps this view while the pointer rests on the row.
pub(super) struct RowHint {
    pub host: WeakEntity<Host>,
    pub choice: Choice,
}

impl Render for RowHint {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self.host.upgrade().and_then(|host| {
            let host = host.read(cx);
            row_hint(&host.sessions, &host.tabs.recent, &self.choice)
        });
        pointer_hint(crate::window_palette(window), text, window, cx)
    }
}

/// Nothing once the tab has closed or the file has left the recent list.
pub(super) fn row_hint(
    sessions: &WindowSessions,
    recent: &[PathBuf],
    choice: &Choice,
) -> Option<String> {
    match choice {
        Choice::Tab(id) => current_hint(sessions, *id),
        Choice::File(path) => {
            let path = recent.iter().find(|known| known.as_path() == &**path)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            Some(format!(
                "{}\n{}",
                CloseRequest::native_label(name),
                CloseRequest::native_label(path.as_os_str())
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::{
        operations::OpenId,
        presentation::{Inspection, Presenter, SourceCommand, files::labels as text},
        window::Screen,
    };
    use std::path::Path;

    fn notes(folder: &str) -> PathBuf {
        ["home", folder, "notes.md"].iter().collect()
    }

    fn file(path: &Path) -> Choice {
        Choice::File(path.into())
    }

    #[test]
    fn a_row_hint_follows_its_own_file_and_ends_with_it() {
        let (first, second) = (notes("first"), notes("second"));
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let tab = Choice::Tab(sessions.active_id().expect("active tab"));

        // Files with one name keep their own paths when the order changes.
        let mut recent = vec![first.clone(), second.clone()];
        for _ in 0..2 {
            for path in [&first, &second] {
                let shown = path.display().to_string();
                let hint = row_hint(&sessions, &recent, &file(path)).expect("recent hint");
                assert_eq!(hint, format!("notes.md\n{shown}"));
            }
            recent.reverse();
        }
        recent.retain(|path| *path != first);
        assert_eq!(row_hint(&sessions, &recent, &file(&first)), None);
        assert!(row_hint(&sessions, &recent, &file(&second)).is_some());

        // A tab's hint reads the open document, whichever tab is active.
        let draft = row_hint(&sessions, &recent, &tab).expect("draft hint");
        assert!(draft.ends_with(text::NO_DESTINATION));
        sessions.add(Screen::Example(Presenter::untitled()));
        assert_eq!(row_hint(&sessions, &recent, &tab), Some(draft));
        let unknown = Choice::Tab(OpenId::new());
        assert_eq!(row_hint(&sessions, &recent, &unknown), None);
    }

    #[test]
    fn open_tabs_with_one_name_keep_their_own_hints() {
        let paths = [notes("first"), notes("second")];
        let [first, second] = paths.clone().map(|path| {
            let reader = Inspection::new(|_| unreachable!("a path needs no contents"));
            Screen::Inspection(reader.with_path(path))
        });
        let mut sessions = WindowSessions::new(first);
        let first = sessions.active_id().expect("active item");
        let second = sessions.add(second);
        for active in [first, second] {
            assert!(sessions.activate(active));
            for (id, path) in [first, second].into_iter().zip(&paths) {
                let shown = row_hint(&sessions, &[], &Choice::Tab(id));
                assert_eq!(shown, Some(format!("notes.md\n{}", path.display())));
            }
        }
    }

    #[test]
    fn a_late_delay_cannot_show_a_hint_that_has_ended() {
        let (first, second) = (file(&notes("first")), file(&notes("second")));
        let mut hint = KeyHint::default();
        let late = hint.arm(1, first.clone());
        assert!(!hint.names(1, &first));

        // The next row replaces the request before its delay ends.
        let serial = hint.arm(1, second.clone());
        assert!(!hint.settle(late));
        assert!(!hint.names(1, &first) && !hint.names(1, &second));
        assert!(hint.settle(serial));
        assert!(hint.names(1, &second) && !hint.names(1, &first));

        // Lost focus, another key or an inactive window ends it for good.
        assert!(hint.cancel());
        assert!(!hint.settle(serial));
        assert!(!hint.names(1, &second));
        // A hint that never showed needs no new frame.
        hint.arm(1, second.clone());
        assert!(!hint.cancel());
    }

    #[test]
    fn a_hint_stays_on_the_surface_where_it_began() {
        let row = file(&notes("first"));
        let mut hint = KeyHint::default();
        let serial = hint.arm(4, row.clone());
        assert!(hint.settle(serial));
        assert!(hint.names(4, &row));
        // The dock became a sheet, or the menu closed and opened again.
        assert!(!hint.names(5, &row));
    }

    /// Check a hint of about 42 lines, as for four folders of 200 wide letters.
    fn assert_clear(space: Space, scale: f32) {
        let metrics = HintMetrics::at(scale);
        let (page, count) = space.paginate(42, metrics).expect("room for a page");
        assert!(count > 1 && page * count >= 42 && page * (count - 1) < 42);
        // The cue takes one more line.
        let height = metrics.height(page + 1);
        let top = space.place(height).expect("a clear side");
        let bottom = top + height;
        assert!(top >= space.start && bottom <= space.end, "{space:?}");
        let clear = top >= space.bottom + space.gap || bottom <= space.top - space.gap;
        assert!(clear, "{space:?} at {scale}");
    }

    const SCALES: [f32; 6] = [1., 1.1, 1.25, 1.5, 1.75, 2.];

    #[test]
    fn a_long_hint_fits_beside_its_row_in_the_smallest_window() {
        for scale in SCALES {
            for depth in [0., 32.] {
                let row = device_length(28., scale);
                let client = (390. * scale) as i32;
                // Every device pixel, including rows cut off by either edge.
                for top in -row..=client {
                    let edges = [top, top + row].map(|edge| edge as f32 / scale);
                    assert_clear(Space::new(edges, depth, 390., scale), scale);
                }
            }
        }
    }

    #[test]
    fn a_hint_clears_rows_deep_in_a_list_at_fractional_scales() {
        use super::super::{ROW, ROW_GAP};
        use pell_design::appearance::{COARSE_MENU_ROW_HEIGHT, MENU_ROW_HEIGHT};
        // The overflow menu's rows touch. The sidebar leaves a gap, and its
        // rows are taller for a coarse pointer.
        let sidebar = [MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT].map(|row| (row + ROW_GAP, row));
        for (pitch, row) in sidebar.into_iter().chain([(ROW, ROW)]) {
            for scale in SCALES {
                // GPUI measures a snapped row, then adds up that height.
                let snapped = f64::from(device_length(pitch, scale)) / f64::from(scale);
                for index in [0_u32, 7, 200, 4999] {
                    // The list starts at 90 and shows this row at each offset.
                    for shown in [0., 13.3, 120., 240.] {
                        let scrolled = snapped * f64::from(index) - shown;
                        let origin = 90. + snapped * f64::from(index) - scrolled;
                        let top = device_length(origin as f32, scale);
                        let bottom = top + device_length(row, scale);
                        let edges = [top, bottom].map(|edge| edge as f32 / scale);
                        let space = Space::new(edges, 0., 390., scale);
                        assert_eq!((space.top, space.bottom), (top, bottom));
                        assert_clear(space, scale);
                    }
                }
            }
        }
        // Counting 30 px rows instead would miss row 200 by 80 px at 125%.
        let drift = 200. * (30. - device_length(30., 1.25) as f32 / 1.25);
        assert!((drift - 80.).abs() < 0.01);
    }

    #[test]
    fn a_row_in_a_margin_keeps_its_hint_inside_the_window() {
        // At 110% a 32 px caption covers 36 device pixels.
        let first = Space {
            top: 0,
            bottom: 31,
            start: 36,
            end: 420,
            gap: 4,
        };
        assert_eq!((first.above(), first.below()), (-40, 384));
        assert_eq!(first.place(384), Some(36));
        assert_eq!(first.place(385), None);
        let last = Space {
            top: 428,
            bottom: 459,
            ..first
        };
        assert_eq!((last.above(), last.below()), (384, -43));
        assert_eq!(last.place(384), Some(36));
        assert_eq!(last.place(385), None);
    }

    #[test]
    fn a_hint_without_room_stays_hidden() {
        let metrics = HintMetrics::at(1.);
        let space = |room: i32| Space {
            top: 0,
            bottom: 28,
            start: 0,
            end: 32 + room,
            gap: 4,
        };
        let height = |lines| metrics.height(lines);
        assert_eq!(space(height(3)).paginate(3, metrics), Some((3, 1)));
        assert_eq!(space(height(3)).paginate(4, metrics), Some((2, 2)));
        assert_eq!(space(height(1)).paginate(4, metrics), None);
        assert_eq!(space(-10).paginate(4, metrics), None);
        // A face taller than expected must not cover the row either.
        assert_eq!(space(height(3)).place(height(3)), Some(32));
        assert_eq!(space(height(3)).place(height(3) + 1), None);
    }

    #[test]
    fn page_keys_belong_only_to_a_hint_with_more_pages() {
        let row = file(&notes("first"));
        let mut hint = KeyHint::default();
        assert!(!hint.pages.turn("pagedown"));
        let serial = hint.arm(1, row.clone());
        assert!(!hint.pages.turn("pagedown"));
        assert!(hint.settle(serial));
        hint.pages.show(1);
        assert!(!hint.pages.turn("pagedown"));

        hint.pages.show(3);
        for (key, page) in [
            ("pageup", 0),
            ("pagedown", 1),
            ("pagedown", 2),
            ("pagedown", 2),
            ("pageup", 1),
        ] {
            assert!(hint.pages.turn(key));
            assert_eq!(hint.pages.show(3), page);
        }
        for key in ["down", "home", "escape", "enter"] {
            assert!(!hint.pages.turn(key));
        }
        // A taller window can leave fewer pages.
        hint.pages.turn("pagedown");
        assert_eq!(hint.pages.show(2), 1);
        // A frame without the hint gives the keys back.
        hint.clear_pages();
        assert!(!hint.pages.turn("pagedown"));
        // So does the end of the hint, before any new frame.
        hint.pages.show(3);
        assert!(hint.cancel());
        assert!(!hint.pages.turn("pageup"));
        // The next row starts from its first page.
        hint.arm(1, row);
        assert_eq!(hint.pages.show(3), 0);
    }

    #[test]
    fn hints_leave_the_document_and_its_history_alone() {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let choice = Choice::Tab(sessions.active_id().expect("active tab"));
        let editor = |sessions: &mut WindowSessions, step: &dyn Fn(&mut Presenter)| {
            let Some(Screen::Example(presenter)) = sessions.active_mut() else {
                panic!("editor")
            };
            step(presenter);
        };
        editor(&mut sessions, &|presenter| {
            let input = presenter.source_input().expect("input");
            presenter.replace_source(&input, "a\r\nb").expect("edit");
        });
        let Some(Screen::Example(presenter)) = sessions.active() else {
            panic!("editor")
        };
        let input = presenter.source_input().expect("input");

        let mut hint = KeyHint::default();
        let serial = hint.arm(1, choice.clone());
        assert!(hint.settle(serial));
        assert!(row_hint(&sessions, &[], &choice).is_some());
        hint.cancel();

        // Input captured before the hint still names the current revision.
        editor(&mut sessions, &|presenter| {
            assert_eq!(presenter.source_input().expect("input").text, "a\r\nb");
            presenter
                .source_command(&input, SourceCommand::Undo)
                .expect("undo");
            assert_eq!(presenter.source_input().expect("input").text, "");
        });
    }
}
