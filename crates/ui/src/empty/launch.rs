use super::{BUTTON_WIDTH, Host, Palette, button, modal};
use crate::ButtonKind;
use gpui::{Context, Div, Stateful, Window, prelude::*, px};
use pell_views::{presentation::CloseRequest, window::opening_title};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const STATUS: Duration = Duration::from_millis(150);
const CANCEL: Duration = Duration::from_millis(500);

pub(crate) struct Opening {
    pub(crate) generation: u64,
    name: String,
    started: Instant,
    _wake: [gpui::Task<()>; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Phase {
    Quiet,
    Status,
    Cancel,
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
        Phase::at(self.started.elapsed())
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
            name,
            started,
            _wake: wake,
        });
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
            self.finish_launch(window, cx);
        }
    }

    pub(super) fn launch_cancel_button(
        &mut self,
        generation: u64,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let id = ("cancel-launch", 0);
        let focus = self.button_focus(id, cx).clone();
        let face = button(
            self.tab_navigation,
            cx,
            p,
            id,
            CloseRequest::CANCEL,
            ButtonKind::Normal,
        )
        .aria_keyshortcuts("Escape")
        .w(px(BUTTON_WIDTH))
        .child(gpui::Text::new_inaccessible(CloseRequest::CANCEL.into()));
        self.guarded_action(
            face,
            modal::Target::Desktop(self.tabs.epoch(), id.1),
            &focus,
            cx,
            move |host, window, cx| host.cancel_launch(generation, window, cx),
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
