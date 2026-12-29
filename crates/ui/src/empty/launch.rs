use super::{BUTTON_WIDTH, Host, Palette, button, modal};
use crate::ButtonKind;
use gpui::{Context, Div, Stateful, Window, prelude::*, px};
use pell_views::{
    operations::{FileCommand, OpenReply, OpenResult},
    presentation::{CloseRequest, files::labels},
    window::opening_title,
};
use std::time::{Duration, Instant};

const STATUS: Duration = Duration::from_millis(150);
const CANCEL: Duration = Duration::from_millis(500);

pub(crate) struct Opening {
    pub(crate) generation: u64,
    handoff: Handoff,
    name: String,
    started: Instant,
    wake: Option<[gpui::Task<()>; 2]>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase {
    Quiet,
    Status,
    Cancel,
    Ready,
}

/// X11 may change the symbol of a held key between downs. Keep the
/// acknowledgement independent of which keys still appear pressed.
enum Handoff {
    Automatic,
    Watching,
    Required,
    Ready(Box<OpenReply>),
}

impl Handoff {
    fn new(compositor: &str) -> Self {
        if compositor == "X11" {
            Self::Watching
        } else {
            Self::Automatic
        }
    }

    fn key_down(&mut self) {
        if matches!(self, Self::Watching) {
            *self = Self::Required;
        }
    }

    fn take_reply(&mut self) -> Option<OpenReply> {
        match std::mem::replace(self, Self::Automatic) {
            Self::Ready(reply) => Some(*reply),
            _ => None,
        }
    }
}

impl Phase {
    fn at(elapsed: Duration) -> Self {
        if elapsed >= CANCEL {
            Self::Cancel
        } else if elapsed >= STATUS {
            Self::Status
        } else {
            Self::Quiet
        }
    }
}

impl Opening {
    pub(super) fn phase(&self) -> Phase {
        if self.ready() {
            Phase::Ready
        } else {
            Phase::at(self.started.elapsed())
        }
    }

    pub(crate) fn ready(&self) -> bool {
        matches!(self.handoff, Handoff::Ready(_))
    }

    pub(crate) fn key_down(&mut self) {
        self.handoff.key_down();
    }

    pub(crate) fn should_hold(&self, reply: &OpenReply) -> bool {
        self.generation == reply.generation()
            && matches!(self.handoff, Handoff::Required)
            && reply.succeeded()
    }

    pub(crate) fn hold(&mut self, reply: OpenReply) {
        self.wake = None;
        self.handoff = Handoff::Ready(Box::new(reply));
    }

    pub(super) fn title(&self, window: &Window) -> String {
        let width = window.viewport_size().width;
        let name = modal::filename::fit_middle(&self.name, "", width.as_f32(), |name| {
            crate::desktop::title_width(window, &opening_title(name))
        });
        opening_title(&name)
    }
}

/// A repeat can reach a newly focused editor before the original key goes up.
#[derive(Default)]
pub(crate) struct LaunchKeys {
    pressed: Vec<String>,
    awaiting_command: bool,
}

impl LaunchKeys {
    pub(crate) fn suppress(&mut self, opening: bool, event: &gpui::KeyDownEvent) -> bool {
        // X11 drops the synthetic key-up between repeats but reports each
        // down as fresh. Only an actual release ends a launch press.
        let key = &event.keystroke.key;
        if self.pressed.contains(key) {
            return true;
        }
        let tracking = opening || self.awaiting_command;
        if tracking {
            self.pressed.push(key.clone());
        }
        tracking && event.is_held
    }

    /// Cancel and failure remove the request, but the next deliberate
    /// command still needs to retire symbols whose release changed with Shift.
    fn exit(&mut self, handoff: &Handoff) {
        self.awaiting_command = matches!(handoff, Handoff::Required | Handoff::Ready(_));
    }

    fn acknowledge(
        &mut self,
        handoff: Option<&mut Handoff>,
        command: Option<FileCommand>,
    ) -> Option<OpenReply> {
        if self.awaiting_command || matches!(handoff, Some(Handoff::Required | Handoff::Ready(_))) {
            self.awaiting_command = false;
            self.pressed.retain(|key| {
                matches!(key.as_str(), "enter" | "space" | "escape" | "tab")
                    || command.is_some_and(|cmd| FileCommand::shortcut(key, false) == Some(cmd))
            });
        }
        handoff?.take_reply()
    }

    fn next_handoff(&self, sessions: &mut pell_views::window::WindowSessions) -> Option<Opening> {
        if !self.awaiting_command {
            return None;
        }
        let reply = sessions.take_system_handoff()?;
        let path = reply.path();
        Some(Opening {
            generation: reply.generation(),
            name: CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str())),
            handoff: Handoff::Ready(Box::new(reply)),
            started: Instant::now(),
            wake: None,
        })
    }

    pub(crate) fn deactivate(&mut self) {
        // The release may go to another window.
        self.pressed.clear();
    }

    pub(crate) fn release(&mut self, key: &str) {
        self.pressed.retain(|pressed| pressed != key);
    }
}

impl Host {
    pub(crate) fn hold_next_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(opening) = self.launch_keys.next_handoff(&mut self.sessions) else {
            return false;
        };
        self.opening = Some(opening);
        self.show_launch_handoff(window, cx);
        true
    }

    pub(crate) fn show_launch_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.retire_empty_controls();
        self.modal_press = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn launch_file(
        &mut self,
        pending: crate::launch::Pending,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let crate::launch::Pending {
            path,
            started,
            flow,
            delivery,
        } = pending;
        let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
        self.file_lifecycle = flow;
        let generation = self.file_lifecycle.generation();
        // Cancel retires the request, but the worker still owes its slot.
        // Only closing the window can drop the receiver early.
        self.launch_delivery = Some(cx.spawn_in(window, async move |host, cx| {
            let reply = delivery.receive().await;
            let _ = host.update_in(cx, |host, window, cx| {
                let files = host.files.expect("desktop launch");
                if let Some(reply) = reply {
                    host.open_result(reply, files, window, cx);
                } else {
                    let result = host.sessions.fail_open(generation, path);
                    host.apply_open(generation, result, files, window, cx);
                }
                host.refresh_tab_list(window, cx);
            });
        }));
        // The deadlines only request a frame. A late frame goes straight to
        // the current phase, and mounting a document drops both timers.
        let wake = [STATUS, CANCEL].map(|deadline| {
            let timer = cx
                .background_executor()
                .timer(deadline.saturating_sub(started.elapsed()));
            cx.spawn(async move |host, cx| {
                timer.await;
                let _ = host.update(cx, |_, cx| cx.notify());
            })
        });
        self.opening = Some(Opening {
            generation,
            handoff: Handoff::new(cx.compositor_name()),
            name,
            started,
            wake: Some(wake),
        });
    }

    /// Continue, New and Open are explicit handoffs. The original reply
    /// stays reserved until the host delivers it through the normal route.
    pub(crate) fn acknowledge_launch(&mut self, command: Option<FileCommand>) -> Option<OpenReply> {
        self.launch_keys.acknowledge(
            self.opening.as_mut().map(|request| &mut request.handoff),
            command,
        )
    }

    pub(crate) fn finish_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(request) = self.opening.take() {
            self.launch_keys.exit(&request.handoff);
            if let Handoff::Ready(reply) = request.handoff {
                // A cancelled read already returned. Settle its abandoned slot.
                let result = self.sessions.finish_open(*reply);
                debug_assert!(matches!(result, OpenResult::Ignore));
            }
        }
        self.tabs.retire_empty_controls();
        self.modal_press = None;
        self.focus_empty_open(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_launch(
        &mut self,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .opening
            .as_ref()
            .is_some_and(|request| request.generation == generation)
            && self.sessions.cancel_open(generation)
        {
            self.finish_launch(window, cx);
        }
    }

    pub(super) fn launch_button(
        &mut self,
        generation: u64,
        proceed: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = ("launch", usize::from(proceed));
        let focus = self.button_focus(id, cx).clone();
        let (label, kind) = if proceed {
            (labels::CONTINUE, ButtonKind::Affirmative)
        } else {
            (CloseRequest::CANCEL, ButtonKind::Normal)
        };
        let face = button(self.tab_navigation, cx, p, id, label, kind)
            .when(!proceed, |face| face.aria_keyshortcuts("Escape"))
            .w(px(BUTTON_WIDTH))
            .child(gpui::Text::new_inaccessible(label.into()));
        let epoch = self.tabs.epoch();
        let activate = move |host: &mut Host, window: &mut Window, cx: &mut Context<Host>| {
            if !proceed {
                host.cancel_launch(generation, window, cx);
            } else if host
                .opening
                .as_ref()
                .is_some_and(|request| request.generation == generation && request.ready())
                && let Some(reply) = host.acknowledge_launch(None)
            {
                host.open_result(reply, host.files.expect("desktop launch"), window, cx);
            }
        };
        let host = cx.weak_entity();
        let face = face.on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| {
                if host.desktop_current(epoch) {
                    activate(host, window, cx);
                }
            });
        });
        self.guarded_action(
            face,
            modal::Target::Desktop(epoch, id.1),
            &focus,
            cx,
            activate,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_waits_for_each_deadline_even_when_frames_are_skipped() {
        for (ms, expected) in [
            (0, Phase::Quiet),
            (149, Phase::Quiet),
            (150, Phase::Status),
            (499, Phase::Status),
            (500, Phase::Cancel),
            (900, Phase::Cancel),
        ] {
            assert_eq!(Phase::at(Duration::from_millis(ms)), expected);
        }
    }

    fn down(key: &'static str, is_held: bool) -> gpui::KeyDownEvent {
        gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(key).expect("valid key"),
            is_held,
            prefer_character_input: false,
        }
    }

    #[test]
    fn escape_needs_a_release_before_it_can_cancel_after_reveal() {
        let mut keys = LaunchKeys::default();
        let escape = down("escape", false);
        assert!(!keys.suppress(true, &escape));
        assert!(keys.suppress(true, &escape));
        assert!(keys.suppress(true, &down("escape", true)));
        keys.release("escape");
        assert!(!keys.suppress(true, &escape));
        assert!(keys.suppress(false, &escape));
    }

    #[test]
    fn a_launch_press_cannot_deliver_characters_to_the_arriving_editor() {
        let mut keys = LaunchKeys::default();
        let mut letter = down("a", false);
        letter.keystroke.key_char = Some("a".into());
        assert!(!keys.suppress(true, &letter));
        assert!(!keys.suppress(true, &down("tab", false)));
        keys.release("tab");
        assert!(keys.suppress(false, &letter));
        assert!(keys.suppress(false, &down("a", true)));
        assert!(!keys.suppress(false, &down("b", false)));
        keys.release("a");
        assert!(!keys.suppress(false, &letter));
        assert!(!keys.suppress(false, &letter));
        assert!(!keys.suppress(false, &down("a", true)));
    }

    #[test]
    fn losing_window_focus_retires_launch_presses_even_without_key_up() {
        let mut keys = LaunchKeys::default();
        assert!(keys.suppress(true, &down("a", true)));
        assert!(!keys.suppress(true, &down("escape", false)));
        keys.deactivate();
        assert!(!keys.suppress(true, &down("escape", false)));
        assert!(!keys.suppress(false, &down("a", false)));
    }

    #[test]
    fn only_early_x11_input_requires_a_handoff_even_after_focus_loss() {
        for backend in ["", "Wayland", "X11"] {
            let mut handoff = Handoff::new(backend);
            assert!(!matches!(handoff, Handoff::Required));
            let mut keys = LaunchKeys::default();
            handoff.key_down();
            assert!(!keys.suppress(true, &down("escape", false)));
            keys.release("escape");
            keys.deactivate();
            assert_eq!(matches!(handoff, Handoff::Required), backend == "X11");
        }
    }

    #[test]
    fn modifier_changes_do_not_bypass_the_handoff_or_block_subsequent_typing() {
        for (start, end) in [("!", "1"), ("1", "!")] {
            let mut handoff = Handoff::new("X11");
            let mut keys = LaunchKeys::default();
            handoff.key_down();
            assert!(!keys.suppress(true, &down(start, false)));
            assert!(!keys.suppress(true, &down(end, false)));
            keys.release(end);
            assert!(matches!(handoff, Handoff::Required));
            assert!(keys.acknowledge(Some(&mut handoff), None).is_none());
            assert!(!keys.suppress(false, &down(start, false)));
            assert!(!keys.suppress(false, &down(end, false)));
        }
    }

    #[test]
    fn explicit_commands_do_not_repeat_through_the_handoff() {
        for (key, command) in [("n", FileCommand::New), ("o", FileCommand::Open)] {
            let mut handoff = Handoff::new("X11");
            let mut keys = LaunchKeys::default();
            handoff.key_down();
            let event = down(key, false);
            assert!(!keys.suppress(true, &event));
            assert!(
                keys.acknowledge(Some(&mut handoff), Some(command))
                    .is_none()
            );
            assert!(matches!(handoff, Handoff::Automatic));
            assert!(keys.suppress(false, &event));
            keys.release(key);
            assert!(!keys.suppress(false, &event));
        }
    }

    fn ready_file() -> (pell_views::window::WindowSessions, Opening) {
        use pell_views::{
            operations::{FileKind, FileLifecycle, PickerCompletion},
            presentation::{Inspection, SourcePage, files::Files},
            window::WindowSessions,
        };
        let mut sessions = WindowSessions::empty();
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let source = sessions.file_source();
        let picker = flow.start_picker(FileKind::Open, source).expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, source, Ok::<_, ()>(Some("note".into())))
        else {
            panic!("open job")
        };
        let work = sessions.start_open(&mut flow, job).expect("accepted read");
        let reply = work.execute(Files {
            inspect: |_| {
                Inspection::new(|_| {
                    Ok(SourcePage {
                        offset: 0,
                        more: false,
                        spans: Vec::new(),
                        editable: None,
                    })
                })
            },
            ..Files::native(&[])
        });
        let mut opening = Opening {
            generation: reply.generation(),
            handoff: Handoff::new("X11"),
            name: "note".into(),
            started: Instant::now(),
            wake: None,
        };
        assert!(!opening.should_hold(&reply));
        opening.key_down();
        assert!(opening.should_hold(&reply));
        opening.hold(reply);
        (sessions, opening)
    }

    #[test]
    fn x11_cancel_or_failure_carries_the_handoff_to_the_next_ready_file() {
        use pell_views::presentation::{Inspection, SourcePage, files::Files};
        for cancel in [false, true] {
            let (launch, read) = crate::FileLaunch::prepare("first".into());
            let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
            let pending = pending.expect("launch");
            let id = pending.flow.generation();
            let mut keys = LaunchKeys::default();
            let mut handoff = Handoff::new("X11");
            handoff.key_down();
            assert!(!keys.suppress(true, &down("!", false)));
            assert!(sessions.queue_system_open("second".into()));
            let second = sessions.start_system_open().expect("second");
            let reply = second.execute(Files {
                inspect: |_| {
                    Inspection::new(|_| {
                        Ok(SourcePage {
                            offset: 0,
                            more: false,
                            spans: Vec::new(),
                            editable: None,
                        })
                    })
                },
                ..Files::native(&[])
            });
            assert!(sessions.stage_system_reply(reply).is_none());
            assert!(sessions.next_system_result().is_none());
            if cancel {
                assert!(sessions.cancel_open(id));
            } else {
                assert!(matches!(
                    sessions.fail_open(id, pending.path),
                    OpenResult::Failed(..)
                ));
            }
            drop(read);
            keys.exit(&handoff);
            let mut next = keys.next_handoff(&mut sessions).expect("Continue");
            assert_eq!(next.name, "second");
            assert_eq!(next.phase(), Phase::Ready);
            assert!(sessions.active().is_none());
            assert!(!keys.suppress(true, &down("1", false)));
            assert!(keys.suppress(true, &down("1", false)));
            keys.release("1");
            let reply = keys
                .acknowledge(Some(&mut next.handoff), None)
                .expect("confirmed");
            assert!(matches!(
                sessions.finish_open(reply),
                OpenResult::Opened(_, true)
            ));
            assert!(!keys.suppress(false, &down("!", false)));
            assert!(!keys.suppress(false, &down("1", false)));
        }
    }

    #[test]
    fn cancel_and_failure_leave_symbol_cleanup_to_the_next_new_or_open() {
        for (shortcut, command) in [("n", FileCommand::New), ("o", FileCommand::Open)] {
            for exit in [Handoff::Required, ready_file().1.handoff] {
                let mut keys = LaunchKeys::default();
                assert!(!keys.suppress(true, &down("!", false)));
                keys.release("1");
                assert!(!keys.suppress(true, &down("enter", false)));
                keys.exit(&exit);
                assert!(keys.suppress(false, &down("enter", false)));
                assert!(!keys.suppress(false, &down(shortcut, false)));
                assert!(keys.acknowledge(None, Some(command)).is_none());
                assert!(!keys.suppress(false, &down("!", false)));
                assert!(keys.suppress(false, &down(shortcut, false)));
                assert!(keys.suppress(false, &down("enter", false)));
                keys.release(shortcut);
                keys.release("enter");
                assert!(!keys.suppress(false, &down(shortcut, false)));
                assert!(!keys.suppress(false, &down("enter", false)));
            }
        }
    }

    #[test]
    fn a_ready_file_waits_for_one_acknowledgement_and_keeps_its_generation() {
        let (mut sessions, mut opening) = ready_file();
        let mut keys = LaunchKeys::default();
        for key in ["space", "enter"] {
            assert!(!keys.suppress(true, &down(key, false)));
            assert!(keys.suppress(true, &down(key, false)));
            assert!(keys.suppress(true, &down(key, true)));
            keys.release(key);
        }
        assert_eq!(opening.phase(), Phase::Ready);
        assert!(sessions.opening() && sessions.active().is_none());
        let reply = keys
            .acknowledge(Some(&mut opening.handoff), None)
            .expect("continue");
        assert!(keys.acknowledge(Some(&mut opening.handoff), None).is_none());
        assert!(matches!(
            sessions.finish_open(reply),
            OpenResult::Opened(_, true)
        ));
    }

    /// Any path, read without a disk.
    fn pages() -> pell_views::presentation::files::Files {
        use pell_views::presentation::{Inspection, SourcePage, files::Files};
        Files {
            inspect: |_| {
                Inspection::new(|_| {
                    Ok(SourcePage {
                        offset: 0,
                        more: false,
                        spans: Vec::new(),
                        editable: None,
                    })
                })
            },
            ..Files::native(&[])
        }
    }

    #[test]
    fn a_listed_file_retires_the_keys_of_an_abandoned_launch() {
        let exits: [fn() -> Handoff; 2] = [|| Handoff::Required, || ready_file().1.handoff];
        for exit in exits {
            let mut keys = LaunchKeys::default();
            // Shift changes the first symbol, and its release never matches.
            for key in ["!", "left", "backspace"] {
                assert!(!keys.suppress(true, &down(key, false)));
            }
            keys.release("1");
            keys.exit(&exit());
            // Files opens and a row is chosen with a key that may repeat.
            assert!(!keys.suppress(false, &down("enter", false)));
            assert!(keys.suppress(false, &down("left", false)));
            assert!(keys.acknowledge(None, None).is_none());
            // The first file has mounted. Its editor hears each repeat.
            for key in ["left", "backspace", "!"] {
                assert!(!keys.suppress(false, &down(key, false)), "{key}");
                assert!(!keys.suppress(false, &down(key, true)), "{key}");
            }
            // The key that chose the row stays held until its release.
            assert!(keys.suppress(false, &down("enter", false)));
            assert!(keys.suppress(false, &down("enter", true)));
            keys.release("enter");
            assert!(!keys.suppress(false, &down("enter", false)));
            assert!(!keys.suppress(false, &down("enter", true)));
        }
    }

    #[test]
    fn a_listed_file_leaves_no_later_system_file_waiting() -> std::io::Result<()> {
        use pell_views::operations::OpenWork;
        let folder = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-launch-listed-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        std::fs::write(folder.join("listed.txt"), "listed")?;

        let (launch, read) = crate::FileLaunch::prepare("first".into());
        let (_, mut sessions, pending) = crate::desktop_start(Some(launch));
        let id = pending.expect("launch").flow.generation();
        let mut keys = LaunchKeys::default();
        let mut handoff = Handoff::new("X11");
        handoff.key_down();
        assert!(!keys.suppress(true, &down("left", false)));
        assert!(sessions.cancel_open(id));
        drop(read);
        keys.exit(&handoff);

        let browser = sessions.browser_mut();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(folder.clone())));
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
        let entry = sessions.browser().row(0).expect("listed.txt").target;
        // The slow read is accepted, which acknowledges the launch at once.
        let listed = sessions.start_listed_open(&entry, true).expect("accepted");
        assert!(keys.acknowledge(None, None).is_none());

        // A system file is read first. Nothing holds it for Continue now.
        let system = |sessions: &mut pell_views::window::WindowSessions, name: &str| {
            assert!(sessions.queue_system_open(name.into()));
            let work: OpenWork = sessions.start_system_open().expect("a free slot");
            let reply = work.execute(pages());
            assert!(sessions.stage_system_reply(reply).is_none());
        };
        system(&mut sessions, "second");
        assert!(keys.next_handoff(&mut sessions).is_none());
        let Some((_, OpenResult::Opened(second, _))) = sessions.next_system_result() else {
            panic!("the system file mounts as the first document")
        };
        sessions.add(second.into());

        // The listed file follows, after a second look if the tabs changed.
        let mut reply = listed.execute(pell_views::presentation::files::Files::native(&[]));
        let opened = loop {
            match sessions.finish_open(reply) {
                OpenResult::Retry(work) => {
                    reply = work.execute(pell_views::presentation::files::Files::native(&[]));
                }
                OpenResult::Opened(opened, focus) => {
                    assert!(!focus, "another document arrived meanwhile");
                    break opened;
                }
                _ => panic!("the listed file still opens"),
            }
        };
        sessions.add_background(opened.into());

        // A third file is not stuck behind either of them.
        system(&mut sessions, "third");
        assert!(keys.next_handoff(&mut sessions).is_none());
        let Some((_, OpenResult::Opened(third, _))) = sessions.next_system_result() else {
            panic!("the third file is delivered")
        };
        sessions.add_background(third.into());
        assert_eq!(sessions.items().count(), 3);
        assert!(!sessions.opening());
        // And a held key repeats in the editor again.
        assert!(!keys.suppress(false, &down("left", false)));
        assert!(!keys.suppress(false, &down("left", true)));
        drop(sessions);
        std::fs::remove_dir_all(folder)
    }

    #[test]
    fn launch_only_mounts_an_editor_without_a_file() {
        let (launch, _read) = crate::FileLaunch::prepare("note".into());
        let (_, sessions, _) = crate::desktop_start(Some(launch));
        assert!(sessions.opening());
        assert!(sessions.active().is_none());
        assert!(matches!(
            sessions.file_source(),
            pell_views::operations::FileSource::Empty
        ));
        let (_, mut sessions, _) = crate::desktop_start(None);
        let Some(crate::Screen::Example(note)) = sessions.active_mut() else {
            panic!("expected a starter note");
        };
        assert!(note.destination().is_none());
        let input = note.source_capture().expect("ready to type");
        note.insert_source(&input, None, "a").expect("first key");
        assert!(sessions.active().expect("starter note").dirty());
    }
}
