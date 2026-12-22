//! The full name and path of a list row. The pointer and the keyboard each
//! have a hint, and the last input decides which one can show. Both keep only
//! the row's identity and read the live documents each time they draw.
use super::{Choice, Surface};
use crate::{
    Host, Palette,
    desktop::current_hint,
    icon::{HINT_WIDTH, hint_capacity, hint_face, hint_lines, pointer_hint},
};
use gpui::{
    Anchor, AnchoredPositionMode, App, Bounds, Context, Div, FocusHandle, KeyDownEvent, Pixels,
    Render, Subscription, Task, UniformListScrollHandle, WeakEntity, Window, anchored, deferred,
    div, point, prelude::*, px, size,
};
use pell_views::{
    presentation::{CloseRequest, files::labels},
    window::WindowSessions,
};
use std::{cell::Cell, path::PathBuf, time::Duration};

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
    page: Cell<usize>,
    /// The pages of the hint in the last frame, or zero without one.
    pages: Cell<usize>,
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
        self.page.set(0);
        self.pages.set(0);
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
        self.pages.set(0);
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
        self.pages.set(0);
    }

    /// Show the chosen page, or the last one if there are fewer now.
    fn show(&self, pages: usize) -> usize {
        self.pages.set(pages);
        let page = self.page.get().min(pages - 1);
        self.page.set(page);
        page
    }

    /// Whether the key belongs to a hint with more pages. It stops at each end.
    fn turn(&self, key: &str) -> bool {
        let pages = self.pages.get();
        if pages < 2 {
            return false;
        }
        let page = self.page.get();
        self.page.set(match key {
            "pagedown" => (page + 1).min(pages - 1),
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
            && self
                .tabs
                .lists
                .get(surface)
                .is_some_and(|list| list.focused(window).is_some() && list.hint.turn(&key.key));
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

/// A row's vertical place in the window.
#[derive(Clone, Copy)]
pub(super) struct RowPlace {
    top: f32,
    height: f32,
}

impl RowPlace {
    /// The list settles its scroll position before it asks for rows.
    pub(super) fn new(
        scroll: &UniformListScrollHandle,
        index: usize,
        pitch: f32,
        height: f32,
    ) -> Self {
        let scroll = scroll.0.borrow().base_handle.clone();
        let list = scroll.bounds().top() + scroll.offset().y;
        Self {
            top: f32::from(list) + index as f32 * pitch,
            height,
        }
    }

    /// The most height a hint can take on one side without covering the row.
    fn room(self, start: f32, end: f32) -> f32 {
        let above = self.top - GAP - start;
        let below = end - (self.top + self.height + GAP);
        above.max(below)
    }
}

/// How many text lines each page holds and how many pages there are. A hint
/// with several pages keeps its last line for the cue.
fn paginate(lines: usize, room: f32) -> Option<(usize, usize)> {
    let capacity = hint_capacity(room);
    if lines <= capacity {
        return Some((lines, 1));
    }
    let page = capacity.checked_sub(1).filter(|page| *page > 0)?;
    Some((page, lines.div_ceil(page)))
}

/// Place a hint under its row, or above it when it only fits there. It takes
/// no input. The row's description already gives screen readers the path.
pub(super) fn key_hint(
    p: Palette,
    hint: &KeyHint,
    row: RowPlace,
    depth: Pixels,
    text: &str,
    window: &Window,
    cx: &App,
) -> Option<Div> {
    let start = MARGIN.max(depth.into());
    let end = f32::from(window.viewport_size().height) - MARGIN;
    let lines = hint_lines(text, window, cx);
    let (size_of_page, pages) = paginate(lines.len(), row.room(start, end))?;
    let page = hint.show(pages);
    let shown = lines.chunks(size_of_page).nth(page)?;
    let cue = (pages > 1).then(|| labels::hint_page(page + 1, pages));
    let blank = if pages > 1 {
        size_of_page - shown.len()
    } else {
        0
    };
    let face = hint_face(
        p,
        shown
            .iter()
            .map(|line| text[line.clone()].to_owned())
            // A short last page keeps the cue and the hint in place.
            .chain(std::iter::repeat_n(String::new(), blank))
            .chain(cue),
    );
    let target = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(row.height)));
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            // Leave the hint its own width, not the row's.
            .w(px(HINT_WIDTH))
            .child(
                deferred(
                    anchored()
                        .position_mode(AnchoredPositionMode::Local)
                        .attach(target, Anchor::BottomLeft)
                        .offset(point(px(0.), px(GAP)))
                        .snap_to_window_with_margin(px(MARGIN))
                        .child(face),
                )
                .with_priority(1),
            ),
    )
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
    use crate::icon::hint_height;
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
        let tab = Choice::Tab(sessions.active_id());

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
        let first = sessions.active_id();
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

    #[test]
    fn a_long_hint_fits_beside_its_row_in_the_smallest_window() {
        // About 42 lines, as for four folders of 200 wide letters.
        let (start, end) = (MARGIN, 390. - MARGIN);
        for top in [40., 150., 181., 240., 354.] {
            let row = RowPlace { top, height: 28. };
            let room = row.room(start, end);
            let (page, pages) = paginate(42, room).expect("room for a page");
            assert!(pages > 1 && page * pages >= 42 && page * (pages - 1) < 42);
            // The cue takes one more line, still clear of the row and window.
            let height = hint_height(page + 1);
            let below = top + row.height + GAP + height <= end;
            let above = top - GAP - height >= start;
            assert!(below || above, "row at {top}");
        }
        // A short hint has one page and no cue. No room means no hint.
        assert_eq!(paginate(3, hint_height(3)), Some((3, 1)));
        assert_eq!(paginate(4, hint_height(3)), Some((2, 2)));
        assert_eq!(paginate(4, hint_height(1)), None);
        assert_eq!(paginate(4, -10.), None);
    }

    #[test]
    fn page_keys_belong_only_to_a_hint_with_more_pages() {
        let row = file(&notes("first"));
        let mut hint = KeyHint::default();
        assert!(!hint.turn("pagedown"));
        let serial = hint.arm(1, row.clone());
        assert!(!hint.turn("pagedown"));
        assert!(hint.settle(serial));
        hint.show(1);
        assert!(!hint.turn("pagedown"));

        hint.show(3);
        for (key, page) in [
            ("pageup", 0),
            ("pagedown", 1),
            ("pagedown", 2),
            ("pagedown", 2),
            ("pageup", 1),
        ] {
            assert!(hint.turn(key));
            assert_eq!(hint.show(3), page);
        }
        for key in ["down", "home", "escape", "enter"] {
            assert!(!hint.turn(key));
        }
        // A taller window can leave fewer pages.
        hint.turn("pagedown");
        assert_eq!(hint.show(2), 1);
        // A frame without the hint gives the keys back.
        hint.clear_pages();
        assert!(!hint.turn("pagedown"));
        // So does the end of the hint, before any new frame.
        hint.show(3);
        assert!(hint.cancel());
        assert!(!hint.turn("pageup"));
        // The next row starts from its first page.
        hint.arm(1, row);
        assert_eq!(hint.show(3), 0);
    }

    #[test]
    fn hints_leave_the_document_and_its_history_alone() {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let choice = Choice::Tab(sessions.active_id());
        let editor = |sessions: &mut WindowSessions, step: &dyn Fn(&mut Presenter)| {
            let Screen::Example(presenter) = sessions.active_mut() else {
                panic!("editor")
            };
            step(presenter);
        };
        editor(&mut sessions, &|presenter| {
            let input = presenter.source_input().expect("input");
            presenter.replace_source(&input, "a\r\nb").expect("edit");
        });
        let Screen::Example(presenter) = sessions.active() else {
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
