//! One modal operation per window. Keep the old screen until a replacement is ready.
use super::{ButtonKind, Host, Palette, Screen, button};
use gpui::{Context, Div, FocusHandle, Role, Window, div, prelude::*, px, rgb};
use pell_views::operations::{
    Continuation, FileCommand, FileDelivery, FileError, FileOutcome, FileScope, FileSource,
    FileTarget, Picker, Transition,
};
use pell_views::presentation::{
    Intent,
    files::{Opened, labels as text},
};
use std::path::{Path, PathBuf};

pub(super) struct Panel {
    id: u64,
    pub focus: FocusHandle,
    previous: FocusHandle,
    actions: [FocusHandle; 3],
    trailing: bool,
    feedback: Feedback,
}

enum FileWork {
    Open,
    SaveAs,
}

#[derive(Default)]
enum Feedback {
    #[default]
    Guidance,
    Working {
        work: FileWork,
        path: PathBuf,
    },
    Failed {
        error: FileError,
        path: Option<PathBuf>,
    },
}

impl Feedback {
    fn message(&self, can_save: bool) -> Option<&'static str> {
        match self {
            Self::Guidance => can_save.then_some(text::HINT),
            Self::Working { work, .. } => Some(match work {
                FileWork::Open => text::OPENING,
                FileWork::SaveAs => text::SAVING,
            }),
            Self::Failed { error, .. } => Some(error.message()),
        }
    }

    fn path(&self) -> Option<&Path> {
        match self {
            Self::Guidance => None,
            Self::Working { path, .. } => Some(path),
            Self::Failed { path, .. } => path.as_deref(),
        }
    }

    fn fail(&mut self, error: FileError) {
        let Self::Working { path, .. } = std::mem::take(self) else {
            unreachable!("only accepted file work can deliver a result");
        };
        *self = Self::Failed {
            error,
            path: Some(path),
        };
    }
}

impl Panel {
    pub(super) fn is_busy(&self) -> bool {
        matches!(self.feedback, Feedback::Working { .. })
    }
}

impl Screen {
    pub(super) fn file_source(&self) -> FileSource<'_> {
        match self {
            Self::Example(p) => FileSource::Document(p),
            Self::Inspection(i) => FileSource::Inspection(i),
        }
    }
}

impl Host {
    pub(super) fn file_scope(&self) -> FileScope {
        let decision = self.dialog.as_ref().map(|d| d.decision.request());
        match &self.panel {
            Some(p) if p.is_busy() => FileScope::Busy,
            Some(p) => FileScope::Panel(p.id, decision),
            None => decision.map_or(FileScope::Background, FileScope::Confirmation),
        }
    }

    fn allows_file(&self, target: FileTarget, command: FileCommand) -> bool {
        target.allows(command, self.screen.file_source(), self.file_scope())
    }

    pub(super) fn open_menu(
        &mut self,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The + and File controls share New's displayed source, but only open the menu.
        if self.files.is_some()
            && self.retire_for_file(FileTarget::displayed(intent), FileCommand::New, window, cx)
        {
            self.begin_panel(window, cx);
        }
    }

    fn retire_for_file(
        &mut self,
        target: FileTarget,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.allows_file(target, command) {
            return false;
        }
        self.press = None;
        self.end_input(window, cx);
        self.allows_file(target, command)
    }

    fn begin_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_navigation = false;
        self.modal_press = None;
        self.file_serial += 1;
        let focus = cx.focus_handle().tab_stop(true);
        self.panel = Some(Panel {
            id: self.file_serial,
            focus: focus.clone(),
            actions: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            trailing: self
                .buttons
                .get(&("file-state", 0))
                .is_some_and(|handle| handle.is_focused(window)),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            feedback: Feedback::Guidance,
        });
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(super) fn cancel_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.as_ref().is_some_and(Panel::is_busy) {
            return;
        }
        if let Some(panel) = self.panel.take() {
            let focus = self.dialog.as_ref().map_or(&panel.previous, |d| &d.cancel);
            self.focus_control(focus, window, cx);
            cx.notify();
        }
    }

    pub(super) fn pick_file(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.screen.file_source().target(self.file_scope());
        let command = if save {
            FileCommand::SaveAs
        } else {
            FileCommand::Open
        };
        self.run_file(target, command, window, cx);
    }

    pub(super) fn run_file(
        &mut self,
        target: FileTarget,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(command, FileCommand::New) {
            if self.retire_for_file(target, command, window, cx) {
                self.panel = None;
                self.request_leave(Continuation::New, None, window, cx);
            }
            return;
        }
        let Some(files) = self.files else { return };
        if self.panel.is_none() {
            if !self.retire_for_file(target, command, window, cx) {
                return;
            }
            self.begin_panel(window, cx);
        } else if !self.allows_file(target, command) {
            return;
        }
        let save = matches!(command, FileCommand::SaveAs);
        let id = self.file_serial + 1;
        let Some(request) = Picker::start(id, self.screen.file_source(), save) else {
            self.cancel_panel(window, cx);
            return;
        };
        self.file_serial = id;
        let mut panel = self.panel.take().expect("active picker");
        // The native dialog owns modality. Restore the underlying tree before
        // presenting it. Its completion may arrive after the next key event.
        let focus = self.dialog.as_ref().map_or(&panel.previous, |d| &d.cancel);
        self.focus_control(focus, window, cx);
        cx.notify();
        let picker = pell_platform::pick_file(cx, save);
        cx.spawn_in(window, async move |host, cx| {
            let selected = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(picked) =
                    request.picked(host.file_serial, host.screen.file_source(), selected)
                else {
                    return;
                };
                host.press = None;
                host.end_input(window, cx);
                panel.id = id;
                let job = match picked {
                    Ok(job) => job,
                    Err(error) => {
                        panel.feedback = Feedback::Failed { error, path: None };
                        let panel = host.panel.insert(panel);
                        window.focus(&panel.focus, cx);
                        cx.notify();
                        return;
                    }
                };
                panel.feedback = Feedback::Working {
                    work: if save {
                        FileWork::SaveAs
                    } else {
                        FileWork::Open
                    },
                    path: job.path().to_owned(),
                };
                host.panel = Some(panel);
                window.focus(&host.focus, cx);
                cx.notify();
                let job = cx.background_spawn(async move { job.execute(files) });
                cx.spawn_in(window, async move |host, cx| {
                    let result = job.await;
                    let _ =
                        host.update_in(cx, |host, window, cx| host.file_result(result, window, cx));
                })
                .detach();
            });
        })
        .detach();
    }

    fn file_result(&mut self, delivery: FileDelivery, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.panel else {
            return;
        };
        let Feedback::Working { path, .. } = &panel.feedback else {
            return;
        };
        let Some(result) = delivery.finish(panel.id, Some(path), self.screen.file_source()) else {
            return;
        };
        cx.notify();
        match result {
            Err(error) => {
                panel.feedback.fail(error);
                window.focus(&panel.focus, cx);
            }
            Ok(FileOutcome::Read(next)) => {
                let previous = panel.previous.clone();
                self.panel = None;
                self.request_leave(Continuation::Open(next), Some(previous), window, cx);
            }
            Ok(FileOutcome::Written(receipt)) => {
                if let Screen::Example(p) = &mut self.screen {
                    if let Some(mut dialog) = self.dialog.take() {
                        match dialog.decision.written(p, receipt) {
                            Transition::Proceed(next) => {
                                self.panel = None;
                                self.proceed(next, window, cx);
                                return;
                            }
                            Transition::Confirm(decision) => {
                                dialog.decision = decision;
                                self.dialog = Some(dialog);
                            }
                            Transition::Stay => unreachable!("a save cannot cancel a decision"),
                        }
                    } else if receipt.record(p) {
                        self.panel = None;
                        self.focus_editor(window, cx);
                        return;
                    }
                }
                panel.feedback.fail(FileError::Stale);
                window.focus(&panel.focus, cx);
            }
        }
    }

    pub(super) fn install_opened(
        &mut self,
        next: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_focus = None;
        self.press = None;
        self.editor.reset_viewport();
        self.tab_navigation = false;
        match next {
            Opened::Editable(p) => {
                self.screen = Screen::Example(p);
                self.focus_editor(window, cx);
            }
            Opened::ReadOnly(i) => {
                self.last_title = i.present().title.into();
                window.set_window_title(&self.last_title);
                self.screen = Screen::Inspection(i);
                self.scroll.set_offset(Default::default());
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn panel_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = &self.panel else { return };
        if let Some(escape) = super::modal::Escape::from_event(event) {
            window.prevent_default();
            cx.stop_propagation();
            if !panel.is_busy() {
                self.modal_press = None;
                if escape == super::modal::Escape::Fresh {
                    self.cancel_panel(window, cx);
                }
            }
            return;
        }
        if panel.is_busy() {
            cx.stop_propagation();
            return;
        }
        let key = &event.keystroke;
        if !super::repeated_activation(event) {
            self.modal_press = None;
        }
        if super::is_traversal(key) {
            let mut handles = vec![&panel.focus];
            let target = self.screen.file_source().target(self.file_scope());
            for (index, _, _, _) in self.panel_commands(target) {
                handles.push(&panel.actions[index]);
            }
            let current = handles
                .iter()
                .position(|f| f.is_focused(window))
                .unwrap_or(0);
            let step = if key.modifiers.shift {
                handles.len() - 1
            } else {
                1
            };
            window.focus(handles[(current + step) % handles.len()], cx);
            self.tab_navigation = true;
            cx.notify();
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn panel_commands(
        &self,
        target: FileTarget,
    ) -> impl Iterator<Item = (usize, &'static str, &'static str, FileCommand)> {
        [
            (0, "new", text::NEW, FileCommand::New),
            (1, "open", text::OPEN, FileCommand::Open),
            (2, "save", text::SAVE, FileCommand::SaveAs),
        ]
        .into_iter()
        .filter(move |&(_, _, _, command)| self.allows_file(target, command))
    }

    pub(super) fn file_panel(
        &self,
        p: Palette,
        panel: &Panel,
        window: &Window,
        cx: &Context<Self>,
    ) -> Div {
        let id = panel.id;
        let target = self.screen.file_source().target(self.file_scope());
        let action = |key: &'static str,
                      label: &'static str,
                      command: Option<FileCommand>,
                      index: Option<usize>| {
            let handle = index.map_or(&panel.focus, |i| &panel.actions[i]);
            let row = button(self.tab_navigation, cx, p, key, label, ButtonKind::Normal)
                .w_full()
                .flex_none()
                .justify_between()
                .child(label)
                .when_some(index, |row, i| {
                    row.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.quiet))
                            .child(text::KEYS[i]),
                    )
                });
            self.modal_action(row, key, handle, cx, move |host, window, cx| {
                if let Some(command) = command {
                    host.run_file(target, command, window, cx);
                } else if host.panel.as_ref().is_some_and(|p| p.id == id) {
                    host.cancel_panel(window, cx);
                }
            })
        };
        let path = panel.feedback.path().or_else(|| match &self.screen {
            Screen::Example(p) => p.destination(),
            _ => None,
        });
        let chrome = self.chrome(window);
        let size = window.viewport_size();
        let top = px(super::frame::TOP + super::frame::GROUP + 9.);
        let width = px(226.).min(size.width - px(28.));
        let left = menu_left(chrome, size.width, width, panel.trailing);
        let message = panel
            .feedback
            .message(self.allows_file(target, FileCommand::SaveAs));
        let failed = matches!(panel.feedback, Feedback::Failed { .. });
        let card = super::modal::elevated_card(("file", id), p)
            .role(Role::Dialog)
            .aria_label(text::TITLE)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .absolute()
            .top(top)
            .left(left)
            .w(width)
            .max_h(size.height - top - px(14.))
            .occlude()
            .p(px(8.))
            .gap(px(2.))
            .text_size(px(pell_design::LABEL_SIZE))
            .text_color(rgb(p.ink))
            .when(!panel.is_busy(), |el| {
                el.children(
                    self.panel_commands(target)
                        .map(|(index, key, label, command)| {
                            action(key, label, Some(command), Some(index))
                        }),
                )
                .child(action("cancel", text::CANCEL, None, None))
                .when(message.is_some() || path.is_some(), |el| {
                    el.child(div().mx_2().my_1().h(px(1.)).flex_none().bg(rgb(p.line)))
                })
            })
            .when_some(message, |el, message| {
                el.child(feedback_line(id, message, failed, p))
            })
            .when_some(path, |el, path| {
                el.child(
                    div()
                        .px_2()
                        .pb_1()
                        .flex_none()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(path.display().to_string()),
                )
            });
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .on_any_mouse_down(cx.listener(move |host, _, window, cx| {
                        window.prevent_default();
                        if host.panel.as_ref().is_some_and(|p| p.id == id) {
                            host.cancel_panel(window, cx);
                        }
                        cx.stop_propagation();
                    })),
            )
            .child(card)
    }
}

fn feedback_line(
    attempt: u64,
    message: &'static str,
    failed: bool,
    p: Palette,
) -> gpui::Stateful<Div> {
    // The attempt ID stays stable on redraw and changes for an identical retry.
    let line = div()
        .id(("file-feedback", attempt))
        .px_2()
        .py_1()
        .flex_none()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(rgb(if failed { p.danger } else { p.quiet }));
    if failed {
        line.font_weight(gpui::FontWeight::MEDIUM)
            .role(Role::Status)
            .aria_label(message)
            .aria_value(message)
            .a11y_synthetic_children(|b| {
                b.parent_node().set_live(gpui::accesskit::Live::Polite);
            })
            .child(gpui::Text::new_inaccessible(message.into()))
    } else {
        line.child(gpui::text!(message))
    }
}

fn menu_left(
    chrome: super::chrome::Chrome,
    client: gpui::Pixels,
    width: gpui::Pixels,
    trailing: bool,
) -> gpui::Pixels {
    let anchor = if trailing {
        client - chrome.trailing - width
    } else {
        chrome.new_left()
    };
    anchor.min(client - px(14.) - width).max(px(14.))
}

#[test]
fn file_feedback_guidance_work_and_failure() {
    let guidance = Feedback::Guidance;
    assert_eq!(guidance.message(true), Some(text::HINT));
    assert_eq!(guidance.message(false), None);
    assert_eq!(guidance.path(), None);

    let path = Path::new("note.txt");
    for (work, progress, error) in [
        (FileWork::Open, text::OPENING, FileError::Read),
        (FileWork::SaveAs, text::SAVING, FileError::Exists),
    ] {
        let mut feedback = Feedback::Working {
            work,
            path: path.to_owned(),
        };
        assert_eq!(feedback.message(false), Some(progress));
        assert_eq!(feedback.path(), Some(path));

        let message = error.message();
        feedback.fail(error);
        assert_eq!(feedback.message(false), Some(message));
        assert_eq!(feedback.path(), Some(path));
    }

    let picker_failure = Feedback::Failed {
        error: FileError::Write,
        path: None,
    };
    assert_eq!(picker_failure.message(true), Some(text::WRITE));
    assert_eq!(picker_failure.path(), None);
}

#[test]
fn file_feedback_identical_retry_creates_a_fresh_status() {
    use gpui::Element;

    let render_failure = |attempt| {
        let mut feedback = Feedback::Working {
            work: FileWork::SaveAs,
            path: PathBuf::from("existing.txt"),
        };
        feedback.fail(FileError::Exists);
        feedback_line(
            attempt,
            feedback.message(true).expect("failure feedback"),
            matches!(feedback, Feedback::Failed { .. }),
            super::LIGHT,
        )
    };
    let failure = render_failure(2);
    let redraw = render_failure(2);
    let retry = render_failure(3);
    assert_eq!(Element::id(&failure), Element::id(&redraw));
    assert_ne!(Element::id(&failure), Element::id(&retry));
    for line in [failure, redraw, retry] {
        assert_eq!(line.a11y_role(), Some(Role::Status));
        let mut node = gpui::accesskit::Node::new(Role::Status);
        line.write_a11y_info(&mut node);
        assert_eq!(node.label(), Some(text::EXISTS));
        assert_eq!(node.value(), Some(text::EXISTS));
    }
}

#[test]
fn popup_tracks_its_invoker_and_stays_inside_the_client() {
    use pell_platform::Caption;
    let width = px(226.);
    for client in [px(430.), px(740.), px(4300.)] {
        for native in [
            Caption::TrafficLights,
            Caption::Overlay {
                right: px(138.),
                height: px(32.),
            },
        ] {
            let frame = super::chrome::Chrome::layout(native, client);
            let start = menu_left(frame, client, width, false);
            let end = menu_left(frame, client, width, true) + width;
            assert_eq!(start, frame.new_left().max(px(14.)));
            assert_eq!(end, client - frame.trailing.max(px(14.)));
            assert!(start + width <= client - px(14.) && end - width >= px(14.));
        }
    }
}
