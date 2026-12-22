//! The full name and path of a list row. The pointer and the keyboard each
//! have a hint, and the last input decides which one can show. Both keep only
//! the row's identity and read the live documents each time they draw.
use super::{Choice, Surface};
use crate::{
    Host, Palette,
    desktop::{current_hint, current_path},
    icon::{HINT_WIDTH, hint_face, pointer_hint},
};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, FocusHandle, Render, Subscription, Task,
    WeakEntity, Window, anchored, deferred, div, point, prelude::*, px, size,
};
use pell_views::{presentation::CloseRequest, window::WindowSessions};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// As long as GPUI waits before it shows a tooltip.
const DELAY: Duration = Duration::from_millis(500);
/// Space between a row and its hint.
const GAP: f32 = 4.;
/// Space between a hint and the window's edge.
const MARGIN: f32 = 8.;

/// The hint for the row the keyboard last reached. Any key, a scroll or lost
/// focus ends it, and only another move to a row starts a new one.
#[derive(Default)]
pub(super) struct KeyHint {
    serial: u64,
    request: Option<Request>,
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
    pub(super) fn cancel(&mut self) -> bool {
        self.request.take().is_some_and(|request| request.ready)
    }

    /// Whether the hint belongs to this row on the surface where it began.
    pub(super) fn names(&self, epoch: u64, choice: &Choice) -> bool {
        self.request
            .as_ref()
            .is_some_and(|r| r.ready && r.epoch == epoch && r.choice == *choice)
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

    pub(super) fn cancel_key_hints(&mut self, cx: &mut Context<Self>) {
        for list in self.tabs.lists.iter_mut() {
            if list.hint.cancel() {
                cx.notify();
            }
        }
    }
}

/// Place a hint under its row, or above it near the window's bottom edge. It
/// takes no input. The row's description already gives screen readers the path.
pub(super) fn key_hint(p: Palette, text: String, row_height: f32) -> Div {
    let row = Bounds::new(point(px(0.), px(0.)), size(px(0.), px(row_height)));
    let face = hint_face(p, gpui::Text::new_inaccessible(text.into()));
    div()
        .absolute()
        .top_0()
        .left_0()
        // The text wraps to this width, not to the row's.
        .w(px(HINT_WIDTH))
        .child(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .attach(row, Anchor::BottomLeft)
                    .offset(point(px(0.), px(GAP)))
                    .snap_to_window_with_margin(px(MARGIN))
                    .child(face),
            )
            .with_priority(1),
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
        pointer_hint(crate::window_palette(window), text, window)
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
            let path = recent_path(recent, path)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            Some(format!(
                "{}\n{}",
                CloseRequest::native_label(name),
                CloseRequest::native_label(path.as_os_str())
            ))
        }
    }
}

/// The same path without the name, which the row's label already gives.
pub(super) fn row_path(
    sessions: &WindowSessions,
    recent: &[PathBuf],
    choice: &Choice,
) -> Option<String> {
    match choice {
        Choice::Tab(id) => current_path(sessions, *id),
        Choice::File(path) => Some(CloseRequest::native_label(
            recent_path(recent, path)?.as_os_str(),
        )),
    }
}

fn recent_path<'a>(recent: &'a [PathBuf], path: &Path) -> Option<&'a Path> {
    recent
        .iter()
        .map(PathBuf::as_path)
        .find(|known| *known == path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::{
        operations::OpenId,
        presentation::{Inspection, Presenter, SourceCommand, files::labels as text},
        window::Screen,
    };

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
                assert_eq!(row_path(&sessions, &recent, &file(path)), Some(shown));
            }
            recent.reverse();
        }
        recent.retain(|path| *path != first);
        assert_eq!(row_hint(&sessions, &recent, &file(&first)), None);
        assert_eq!(row_path(&sessions, &recent, &file(&first)), None);
        assert!(row_hint(&sessions, &recent, &file(&second)).is_some());

        // A tab's hint reads the open document, whichever tab is active.
        let draft = row_hint(&sessions, &recent, &tab).expect("draft hint");
        assert!(draft.ends_with(text::NO_DESTINATION));
        sessions.add(Screen::Example(Presenter::untitled()));
        assert_eq!(row_hint(&sessions, &recent, &tab), Some(draft));
        let unknown = Choice::Tab(OpenId::new());
        assert_eq!(row_hint(&sessions, &recent, &unknown), None);
        assert_eq!(row_path(&sessions, &recent, &unknown), None);
    }

    #[test]
    fn open_tabs_with_one_name_describe_their_own_paths() {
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
                let shown = row_path(&sessions, &[], &Choice::Tab(id));
                assert_eq!(shown, Some(path.display().to_string()));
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

        // Lost focus or another key ends it, even if focus returns.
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
        assert!(row_path(&sessions, &[], &choice).is_some());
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
