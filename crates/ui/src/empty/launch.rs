use super::{BUTTON_WIDTH, Host, Palette, button, modal};
use crate::ButtonKind;
use gpui::{Context, Div, Stateful, Window, prelude::*, px};
use pell_views::{
    operations::{FileCommand, OpenReply, OpenResult},
    presentation::{CloseRequest, files::labels},
    window::opening_title,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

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

    fn acknowledge(
        &mut self,
        keys: &mut LaunchKeys,
        command: Option<FileCommand>,
    ) -> Option<OpenReply> {
        if matches!(self, Self::Required | Self::Ready(_)) {
            // Clear stale symbols, retaining only an active shortcut so its
            // own unflagged repeat cannot create a second note or picker.
            keys.0.retain(|key| {
                command.is_some_and(|cmd| FileCommand::shortcut(key, false) == Some(cmd))
            });
        }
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
pub(crate) struct LaunchKeys(Vec<String>);

impl LaunchKeys {
    pub(crate) fn suppress(&mut self, opening: bool, event: &gpui::KeyDownEvent) -> bool {
        // X11 drops the synthetic key-up between repeats but reports each
        // down as fresh. Only an actual release ends a launch press.
        let key = &event.keystroke.key;
        if self.0.contains(key) {
            return true;
        }
        if opening {
            self.0.push(key.clone());
        }
        opening && event.is_held
    }

    pub(crate) fn deactivate(&mut self) {
        // The release may go to another window.
        self.0.clear();
    }

    pub(crate) fn release(&mut self, key: &str) {
        self.0.retain(|pressed| pressed != key);
    }
}

impl Host {
    pub(crate) fn launch_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = Instant::now();
        let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
        self.start_open(path, window, cx);
        if !self.sessions.opening() {
            return;
        }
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
            generation: self.file_lifecycle.generation(),
            handoff: Handoff::new(cx.compositor_name()),
            name,
            started,
            wake: Some(wake),
        });
    }

    /// Continue, New and Open are explicit handoffs. The original reply
    /// stays reserved until the host delivers it through the normal route.
    pub(crate) fn acknowledge_launch(&mut self, command: Option<FileCommand>) -> Option<OpenReply> {
        self.opening
            .as_mut()?
            .handoff
            .acknowledge(&mut self.launch_keys, command)
    }

    pub(crate) fn finish_launch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opening = None;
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
            if let Some(Opening {
                handoff: Handoff::Ready(reply),
                ..
            }) = self.opening.take()
            {
                // The worker has already returned. Settle its abandoned slot.
                let result = self.sessions.finish_open(*reply);
                debug_assert!(matches!(result, OpenResult::Ignore));
            }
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
            assert!(handoff.acknowledge(&mut keys, None).is_none());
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
            assert!(handoff.acknowledge(&mut keys, Some(command)).is_none());
            assert!(matches!(handoff, Handoff::Automatic));
            assert!(keys.suppress(false, &event));
            keys.release(key);
            assert!(!keys.suppress(false, &event));
        }
    }

    #[test]
    fn a_ready_file_waits_for_one_acknowledgement_and_keeps_its_generation() {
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
        let mut keys = LaunchKeys::default();
        for key in ["space", "enter"] {
            assert!(!keys.suppress(true, &down(key, false)));
            assert!(keys.suppress(true, &down(key, false)));
            assert!(keys.suppress(true, &down(key, true)));
            keys.release(key);
        }
        assert_eq!(opening.phase(), Phase::Ready);
        assert!(sessions.opening() && sessions.active().is_none());
        let reply = opening
            .handoff
            .acknowledge(&mut keys, None)
            .expect("continue");
        assert!(opening.handoff.acknowledge(&mut keys, None).is_none());
        assert!(matches!(
            sessions.finish_open(reply),
            OpenResult::Opened(_, true)
        ));
    }

    #[test]
    fn launch_only_mounts_an_editor_without_a_file() {
        let (_, sessions) = crate::desktop_start(true);
        assert!(sessions.active().is_none());
        assert!(matches!(
            sessions.file_source(),
            pell_views::operations::FileSource::Empty
        ));
        let (_, mut sessions) = crate::desktop_start(false);
        let Some(crate::Screen::Example(note)) = sessions.active_mut() else {
            panic!("expected a starter note");
        };
        assert!(note.destination().is_none());
        let input = note.source_capture().expect("ready to type");
        note.insert_source(&input, None, "a").expect("first key");
        assert!(sessions.active().expect("starter note").dirty());
    }
}
