use super::{
    ButtonKind, Host, Palette, Screen, button,
    icon::{Icon, IconSize, LEAD, icon, text_icon, text_lead},
    modal::{
        decision::{self, DecisionLayout},
        filename,
    },
    surfaces,
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, Pixels, Role, ScrollHandle, Stateful, Window,
    accesskit::{Live, Node},
    div, point,
    prelude::*,
    px, rgb,
};
use pell_design::appearance::SurfaceRole;
use pell_views::operations::{
    CloseCheck, ClosePoll, CloseRefusal, CloseReply, CloseScope, CloseWork, Continuation, Decision,
    FileCommand, FileKind, FileLifecycle, FilePhase, OpenId, Transition,
};
use pell_views::presentation::{
    CloseAnswer, CloseRequest,
    files::{Files, labels},
    shell::OpenState,
};
use pell_views::{
    file_type::FileType,
    tool::Tool,
    window::{SessionEndBlocker, WindowSessions, session},
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

const DETAIL_LINE: f32 = 18.;
const DETAIL_LINES: f32 = 3.;
const FEEDBACK_SIZE: f32 = 13.;
const FEEDBACK_GAP: f32 = 6.;

fn leave_save_in_flight(phase: &FilePhase) -> bool {
    matches!(phase, FilePhase::Picking(_) | FilePhase::Working { .. })
}

fn detail_offset(offset: Pixels, lines: f32, limit: Pixels) -> Pixels {
    let line = (offset.as_f32() / DETAIL_LINE).round();
    px((line + lines) * DETAIL_LINE).clamp(-limit, px(0.))
}

fn wheel_offset(offset: Pixels, total: f32, limit: Pixels) -> (Pixels, f32) {
    let steps = (total / DETAIL_LINE).trunc();
    let next = if steps == 0. {
        offset
    } else {
        detail_offset(offset, steps, limit)
    };
    let remainder = if next == px(0.) && total > 0. || next == -limit && total < 0. {
        0.
    } else {
        total - steps * DETAIL_LINE
    };
    (next, remainder)
}

/// Where a save goes if that is not the folder of the shown file.
fn elsewhere<'a>(phase: &'a FilePhase, shown: &Path) -> Option<&'a Path> {
    match phase {
        FilePhase::Working {
            kind: FileKind::Save | FileKind::SaveAs,
            path,
        } if path.parent() != shown.parent() => Some(path),
        _ => None,
    }
}

/// Locations of the shown file and of a save to another folder. Preparing them
/// reads every open file with the same name, so redraws reuse the last answer.
#[derive(Default)]
struct Places {
    open: OpenState,
    destination: Option<PathBuf>,
    shown: Option<String>,
    elsewhere: Option<String>,
}

impl Places {
    /// `opened` says that the open files may have changed. Ask for `peers`, the
    /// others with the same name, only if an answer depends on them.
    fn refresh(
        &mut self,
        opened: bool,
        shown: &Path,
        destination: Option<&Path>,
        peers: impl FnOnce() -> Vec<PathBuf>,
    ) {
        if !opened && self.destination.as_deref() == destination {
            return;
        }
        let peers = peers();
        let paths: Vec<&Path> = std::iter::once(shown)
            .chain(destination)
            .chain(peers.iter().map(PathBuf::as_path))
            .collect();
        let mut found = CloseRequest::locations(&paths).into_iter();
        self.shown = found.next().flatten();
        self.elsewhere = destination.and(found.next().flatten());
        self.destination = destination.map(Path::to_owned);
    }
}

#[derive(Debug, PartialEq)]
struct Feedback {
    message: String,
    location: Option<String>,
    failed: bool,
}

impl Feedback {
    fn full(&self) -> String {
        match &self.location {
            Some(name) if self.failed => labels::save_reason(name, &self.message),
            Some(location) => format!("{} · {location}", self.message),
            None => self.message.clone(),
        }
    }

    /// A reason wraps, so that no word of it is lost. Progress keeps one line.
    /// It shortens the name first, since the location tells files apart.
    fn visible(&self, width: f32, measure: impl Fn(&str) -> f32) -> String {
        if self.failed {
            return match &self.location {
                Some(name) => labels::save_reason(
                    &filename::fit_middle(name, "", width / 2., &measure),
                    &self.message,
                ),
                None => self.message.clone(),
            };
        }
        let location = self.location.as_ref().map_or_else(String::new, |location| {
            format!(
                " · {}",
                filename::fit_middle(location, "", width / 2., &measure)
            )
        });
        filename::fit_middle(&self.message, &location, width, measure)
    }
}

/// Name the destination only if it is not the file the question already shows.
fn leave_save_feedback(
    phase: &FilePhase,
    shown: Option<&Path>,
    location: Option<String>,
) -> Option<Feedback> {
    match phase {
        FilePhase::Working {
            kind: FileKind::Save | FileKind::SaveAs,
            path,
        } => {
            let message = if shown == Some(path.as_path()) {
                labels::SAVING.into()
            } else {
                let name = CloseRequest::native_label(path.file_name().unwrap_or(path.as_os_str()));
                format!("{} · {name}", labels::SAVING)
            };
            Some(Feedback {
                message,
                location,
                failed: false,
            })
        }
        FilePhase::Failed {
            kind: FileKind::Save | FileKind::SaveAs,
            error,
            ..
        } => Some(Feedback {
            message: error.message().into(),
            location: None,
            failed: true,
        }),
        _ => None,
    }
}

fn leave_label(command: FileCommand, protected: bool) -> (&'static str, &'static str) {
    match command {
        FileCommand::Save if protected => (labels::TRY_AGAIN, labels::TRY_AGAIN),
        FileCommand::SaveAs => (labels::LEAVE_SAVE_AS, command.label()),
        _ => (command.label(), command.label()),
    }
}

// Cancel is on the left. Keep the primary action at the far right.
fn leave_actions<T>(primary: Option<T>, copy: Option<T>, discard: T) -> [Option<T>; 3] {
    [Some(discard), copy, primary]
}

fn save_kind(command: FileCommand, primary: Option<FileCommand>, busy: bool) -> ButtonKind {
    if busy {
        ButtonKind::Disabled
    } else if primary == Some(command) {
        ButtonKind::Affirmative
    } else {
        ButtonKind::Normal
    }
}

fn shown_alone(path: Option<&str>, files: &[(String, &'static str)]) -> bool {
    matches!((path, files), (Some(path), [(file, _)]) if file == path)
}

struct CloseQuestion {
    dialog_id: gpui::ElementId,
    footer_id: gpui::ElementId,
    title: &'static str,
    announcement: String,
}

fn close_question(
    opening_id: u64,
    request: CloseRequest,
    name: &str,
    save: Option<FileCommand>,
) -> CloseQuestion {
    let title = request.title(save.is_some());
    CloseQuestion {
        dialog_id: ("close-dialog", opening_id).into(),
        footer_id: ("close-footer", request.id()).into(),
        title,
        announcement: if cfg!(target_os = "macos") {
            title.to_owned()
        } else {
            request.opening_announcement(name, save)
        },
    }
}

fn announce_question(node: &mut Node, announcement: Option<String>) {
    node.set_modal();
    if let Some(announcement) = announcement {
        node.set_value(announcement);
        node.set_live(Live::Polite);
    } else {
        node.set_live(Live::Off);
    }
}

fn quiet_detail(node: &mut Node) {
    node.set_live(Live::Off);
}

fn save_status(attempt: u64, message: String, failed: bool) -> Stateful<Div> {
    div()
        .id(("leave-save-feedback", attempt))
        .role(if failed { Role::Alert } else { Role::Status })
        .when(!cfg!(target_os = "macos"), |el| {
            el.aria_label(message.clone())
        })
        .aria_value(message)
        .a11y_synthetic_children(move |builder| announce_feedback(builder.parent_node(), failed))
}

fn announce_feedback(node: &mut Node, failed: bool) {
    node.set_live(if failed {
        Live::Assertive
    } else {
        Live::Polite
    });
}

fn affected_card(
    p: Palette,
    name: &str,
    state: &str,
    shown: Option<&str>,
    files: &[(String, &'static str)],
    summary: &str,
) -> Stateful<Div> {
    let mut value = format!("{}\n{state}", shown.unwrap_or(name));
    // The shown file's reasons can be separated by saves to other paths.
    // Read them together so that each reason belongs to the last path heard.
    for (path, reason) in files {
        if Some(path.as_str()) == shown {
            value.push('\n');
            value.push_str(reason);
        }
    }
    for (path, reason) in files {
        if Some(path.as_str()) != shown {
            value.push('\n');
            value.push_str(&labels::save_reason(path, reason));
        }
    }
    value.push('\n');
    value.push_str(summary);
    surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Card))
        .id("affected-document")
        .role(Role::Label)
        .aria_value(value)
        .a11y_synthetic_children(|builder| quiet_detail(builder.parent_node()))
}

pub(super) struct Dialog {
    // Rechecks can replace the request while the same question remains open.
    opening_id: u64,
    #[cfg(target_os = "macos")]
    pub(super) speech: super::Polite,
    pub cancel: FocusHandle,
    pub(super) note_backdrop_offset: Rc<Cell<Option<Pixels>>>,
    save: FocusHandle,
    save_as: FocusHandle,
    discard: FocusHandle,
    previous: FocusHandle,
    places: RefCell<Places>,
    details: ScrollHandle,
    wheel_remainder: Rc<Cell<f32>>,
    layout: DecisionLayout,
}

impl Dialog {
    fn details_overflow(&self) -> bool {
        self.details.max_offset().y > px(0.)
    }
}

const NOTICE_DELAY: Duration = Duration::from_millis(150);

pub(super) struct Checking {
    pub(super) check: CloseCheck,
    visible: bool,
    notice_at: Instant,
    _wake: Option<[gpui::Task<()>; 2]>,
    readers: Vec<Option<gpui::Task<()>>>,
}

impl Checking {
    pub(super) fn begin(
        sessions: &mut WindowSessions,
        scope: CloseScope,
        now: Instant,
    ) -> Result<Self, CloseRefusal> {
        let check = sessions.begin_close_check(scope, now)?;
        Ok(Self {
            check,
            visible: false,
            notice_at: now + NOTICE_DELAY,
            _wake: None,
            readers: Vec::new(),
        })
    }

    pub(super) fn reveal(&mut self, now: Instant) -> bool {
        now >= self.notice_at && !std::mem::replace(&mut self.visible, true)
    }
}

pub(super) fn refusal_owner(reason: CloseRefusal) -> Option<OpenId> {
    match reason {
        CloseRefusal::Question(id) | CloseRefusal::Composing(id) => Some(id),
        _ => None,
    }
}

pub(super) fn explain_refusal(sessions: &mut WindowSessions, reason: CloseRefusal) -> &'static str {
    match reason {
        CloseRefusal::Saving => labels::SAVE_BUSY,
        CloseRefusal::Opening => labels::FILES_BUSY,
        CloseRefusal::Composing(_) => labels::CLOSE_COMPOSING,
        CloseRefusal::Question(id) if sessions.active_id() == Some(id) => {
            // No host dialog owns this question. Release it without answering
            // Discard so a fresh Close can capture the entire window again.
            sessions.cancel_close();
            labels::CLOSE_CHANGED
        }
        _ => labels::CLOSE_CHANGED,
    }
}

fn checking_status() -> Stateful<Div> {
    div()
        .id("checking-files")
        .role(Role::Status)
        .aria_value(labels::CHECKING_FILES)
        .a11y_synthetic_children(|b| polite_check(b.parent_node()))
        .child(gpui::Text::new_inaccessible(labels::CHECKING_FILES.into()))
}

fn polite_check(node: &mut Node) {
    node.set_live(Live::Polite);
}

#[test]
fn checking_files_has_one_polite_value() {
    use gpui::Element;
    let status = checking_status();
    let mut node = Node::new(Role::Status);
    status.write_a11y_info(&mut node);
    polite_check(&mut node);
    assert_eq!(node.live(), Some(Live::Polite));
    assert_eq!(node.value(), Some(labels::CHECKING_FILES));
    assert_eq!(node.label(), None);
}

// CloseWork owns the process-wide reader permit until I/O finishes.
// A failed spawn drops the sender and leaves the deadline in charge.
fn start_read(work: CloseWork, files: Files) -> super::launch::Delivery<CloseReply> {
    let (delivery, sender) = super::launch::Delivery::pair();
    let _ = std::thread::Builder::new()
        .name("pell-close".into())
        .spawn(move || sender.run(|| work.execute(files)));
    delivery
}

#[cfg(test)]
pub(crate) fn checked_close(sessions: &mut WindowSessions, scope: CloseScope) {
    let now = Instant::now();
    let pending = Checking::begin(sessions, scope, now).expect("admitted");
    loop {
        match sessions.poll_close_check(pending.check, now) {
            ClosePoll::Work(read) => {
                let reply =
                    gpui::block_on(start_read(read, Files::native(&[])).receive()).expect("reader");
                assert!(sessions.deliver_close_check(reply, now));
            }
            ClosePoll::Ready => return,
            _ => panic!("synchronous close should finish"),
        }
    }
}

#[derive(Default)]
pub(super) struct StartingClose {
    question: Option<u64>,
}

impl StartingClose {
    pub(super) fn install(&mut self, flow: &mut FileLifecycle, decision: Decision) -> u64 {
        let id = decision.request().id();
        self.question = Some(id);
        flow.set_decision(decision);
        id
    }

    // Focus or layout can panic between installing the decision and
    // presenting the dialog. Retire only the pieces owned by this walk.
    pub(super) fn retire<D>(
        &self,
        flow: &mut FileLifecycle,
        dialog: &mut Option<D>,
        opening_id: impl FnOnce(&D) -> u64,
    ) {
        let Some(id) = self.question else { return };
        if flow
            .decision()
            .is_some_and(|decision| decision.request().id() == id)
        {
            let _ = flow.take_decision();
        }
        if dialog.as_ref().map(opening_id) == Some(id) {
            *dialog = None;
        }
    }
}

// Ready consumes the check before retiring input. Only an admitted first
// poll can have created a new walk in this update. Leave earlier questions alone.
pub(super) fn abort_quit_check(
    sessions: &mut WindowSessions,
    slot: &mut Option<Checking>,
    starting: bool,
) {
    let pending = slot.take();
    if starting && !sessions.checking_close() {
        let _ = sessions.cancel_close();
    } else {
        sessions.cancel_close_check();
    }
    drop(pending);
}

// The host alone owns the strong reference. Replaced cells and stale timers
// keep only weak references to the pause they observed.
#[derive(Default)]
pub(super) struct SessionPause {
    ticket: Option<Rc<()>>,
    inactive: bool,
}

impl SessionPause {
    fn begin(&mut self, active: bool) -> std::rc::Weak<()> {
        self.inactive = !active;
        Rc::downgrade(self.ticket.insert(Rc::new(())))
    }

    pub(crate) fn ticket(&self) -> Option<&Rc<()>> {
        self.ticket.as_ref()
    }

    pub(crate) fn blocks_input(&self) -> bool {
        self.ticket.is_some()
    }

    // Drop the request here, before a command can dismiss UI, retire input
    // or capture a revision for a worker. Nothing is queued for replay.
    pub(crate) fn admit<T>(&self, request: T) -> Option<T> {
        (!self.blocks_input()).then_some(request)
    }

    fn resume(&mut self) -> bool {
        self.ticket.take().is_some()
    }

    fn returned(&mut self, active: bool) -> bool {
        if !self.blocks_input() {
            return false;
        }
        self.inactive |= !active;
        active && self.inactive && self.resume()
    }

    fn expire(&mut self, ticket: &std::rc::Weak<()>) -> bool {
        self.ticket()
            .is_some_and(|current| ticket.ptr_eq(&Rc::downgrade(current)))
            && self.resume()
    }
}

#[derive(Default)]
struct SessionWork {
    settings_write: bool,
    style_write: bool,
    dialog: bool,
    panel: bool,
    folder_picker: bool,
    editor_transfer: bool,
}

fn session_reason(
    sessions: &WindowSessions,
    flow: &FileLifecycle,
    work: SessionWork,
    unfinished_table: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if work.settings_write
        || work.style_write
        || matches!(
            flow.phase(),
            FilePhase::Working {
                kind: FileKind::Save | FileKind::SaveAs,
                ..
            }
        )
    {
        return Some(session::SAVING);
    }
    match sessions.session_end_blocker() {
        Some(SessionEndBlocker::Writing) => Some(session::SAVING),
        Some(SessionEndBlocker::NeedsConfirmation) => Some(session::UNSAVED),
        // The decision is final. Only the wording needs another look at the tabs.
        Some(_) => {
            if sessions
                .items()
                .any(|(_, screen)| screen.needs_confirmation())
            {
                Some(session::UNSAVED)
            } else {
                Some(session::UNFINISHED)
            }
        }
        None => (work.dialog
            || work.panel
            || work.folder_picker
            || matches!(flow.phase(), FilePhase::Picking(_))
            || flow.review().is_some()
            || work.editor_transfer
            || unfinished_table())
        .then_some(session::UNFINISHED),
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;
    use pell_views::presentation::{Inspection, Presenter, SourceChange, SourcePage, SourceSpan};

    fn answer(w: &WindowSessions, flow: &FileLifecycle) -> Option<&'static str> {
        session_reason(w, flow, SessionWork::default(), || false)
    }

    #[test]
    fn session_pause_releases_input_only_for_the_current_answer() {
        use pell_views::{
            preferences::Settings,
            presentation::{SourceCommand, TableEdit, styles::Intent},
        };

        fn check(pause: &SessionPause, allowed: bool) {
            let mut p = Presenter::untitled();
            let input = p.source_capture().expect("source");
            if let Some(text) = pause.admit("typed") {
                p.insert_source(&input, None, text).expect("input");
            }
            assert_eq!(p.needs_confirmation(), allowed);
            if let Some(undo) = pause.admit(SourceCommand::Undo) {
                p.source_command(&p.source_capture().expect("source"), undo)
                    .expect("undo");
            }
            assert!(!p.needs_confirmation());
            if let Some(mark) = pause.admit("字") {
                p.mark_source(&p.source_capture().expect("source"), None, mark, None)
                    .expect("preedit");
            }
            assert_eq!(p.source_capture().expect("input").is_marked(), allowed);
            assert_eq!(
                pause.admit(TableEdit::Replace("cell".into())).is_some(),
                allowed
            );
            assert_eq!(pause.admit(FileCommand::Save).is_some(), allowed);
            assert_eq!(pause.admit(Settings::default()).is_some(), allowed);
            assert_eq!(pause.admit(Intent::Save("style".into())).is_some(), allowed);
        }

        let mut pause = SessionPause::default();
        assert!(!pause.blocks_input());
        for exit in 0..3 {
            let stale = pause.begin(true);
            let current = pause.begin(true);
            let field = Rc::downgrade(pause.ticket().expect("mounted field"));
            assert!(!pause.expire(&stale));
            assert!(!pause.returned(true));
            assert!(pause.blocks_input());
            assert!(field.upgrade().is_some());
            check(&pause, false);
            match exit {
                0 => assert!(pause.resume()),
                1 => {
                    assert!(!pause.returned(false));
                    assert!(pause.blocks_input());
                    assert!(pause.returned(true));
                }
                _ => assert!(pause.expire(&current)),
            }
            assert!(!pause.blocks_input());
            check(&pause, true);
            assert!(field.upgrade().is_none());
            assert!(!pause.expire(&current));
        }
        let _ = pause.begin(false);
        assert!(pause.returned(true));
    }

    #[test]
    fn session_query_reads_fresh_text_and_preserves_a_question_on_either_tab() {
        for parked in [false, true] {
            let flow = FileLifecycle::default();
            let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
            assert_eq!(answer(&w, &flow), None);
            let Some(Screen::Example(p)) = w.active_mut() else {
                panic!("note")
            };
            p.insert_source(&p.source_capture().expect("input"), None, "edit")
                .expect("change");
            assert_eq!(answer(&w, &flow), Some(session::UNSAVED));
            let Some(Screen::Example(p)) = w.active_mut() else {
                panic!("note")
            };
            let request = p.request_close().expect("question");
            let before = p.source_input().expect("input");
            // Mount a pre-existing question without a tab switch retiring it.
            let mut mounted = WindowSessions::empty();
            if parked {
                mounted.add(Screen::Example(Presenter::untitled()));
            }
            let owner = mounted
                .add_background(Screen::Example(std::mem::replace(p, Presenter::untitled())));
            let ids = || mounted.items().map(|(id, _)| id).collect::<Vec<_>>();
            let tabs = ids();
            let active = mounted.active_id();
            let attempt = flow.generation();
            for _ in 0..2 {
                assert_eq!(
                    mounted.session_end_blocker(),
                    Some(SessionEndBlocker::Closing)
                );
                assert_eq!(answer(&mounted, &flow), Some(session::UNSAVED));
                assert_eq!(active, mounted.active_id());
                assert_eq!(tabs, ids());
                assert_eq!(attempt, flow.generation());
                assert!(mounted.writer().is_none());
                let (_, Screen::Example(p)) = mounted
                    .at(mounted.position(owner).expect("tab"))
                    .expect("note")
                else {
                    panic!("editor")
                };
                assert!(p.pending_close() == Some(request));
                let after = p.source_input().expect("input");
                assert_eq!(after.change_from(&before), SourceChange::Unchanged);
                assert_eq!(after.text, before.text);
                assert_eq!(after.selection, before.selection);
                assert_eq!(after.marked, before.marked);
                let writing = SessionWork {
                    settings_write: true,
                    ..Default::default()
                };
                assert_eq!(
                    session_reason(&mounted, &flow, writing, || unreachable!()),
                    Some(session::SAVING)
                );
            }
        }
    }

    #[test]
    fn session_work_stops_at_the_first_reason_and_ignores_finished_messages() {
        let w = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let mut flow = FileLifecycle::default();
        for work in [
            SessionWork {
                dialog: true,
                ..Default::default()
            },
            SessionWork {
                panel: true,
                ..Default::default()
            },
            SessionWork {
                folder_picker: true,
                ..Default::default()
            },
            SessionWork {
                editor_transfer: true,
                ..Default::default()
            },
        ] {
            assert_eq!(
                session_reason(&w, &flow, work, || unreachable!()),
                Some(session::UNFINISHED)
            );
        }
        assert_eq!(
            session_reason(&w, &flow, Default::default(), || true),
            Some(session::UNFINISHED)
        );
        for work in [
            SessionWork {
                settings_write: true,
                ..Default::default()
            },
            SessionWork {
                style_write: true,
                ..Default::default()
            },
        ] {
            assert_eq!(
                session_reason(&w, &flow, work, || unreachable!()),
                Some(session::SAVING)
            );
        }
        flow.open_menu();
        assert_eq!(answer(&w, &flow), None);
        let picker = flow
            .start_picker(FileKind::Open, w.file_source())
            .expect("picker");
        assert_eq!(answer(&w, &flow), Some(session::UNFINISHED));
        assert!(flow.awaits(&picker));
        let _ = flow.picked(picker, w.file_source(), Err(()));
        assert!(matches!(flow.phase(), FilePhase::Failed { .. }));
        let generation = flow.generation();
        assert_eq!(answer(&w, &flow), None);
        assert_eq!(flow.generation(), generation);
        assert!(matches!(flow.phase(), FilePhase::Failed { .. }));
        for kind in [FileKind::Open, FileKind::SaveAs] {
            let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
            flow.open_menu();
            let picker = flow.start_picker(kind, w.file_source()).expect("picker");
            assert_eq!(answer(&w, &flow), Some(session::UNFINISHED));
            let _job = flow.picked(
                picker,
                w.file_source(),
                Ok::<_, ()>(Some("note.txt".into())),
            );
            assert!(matches!(flow.phase(), FilePhase::Working { .. }));
            if kind == FileKind::Open {
                assert_eq!(answer(&w, &flow), None);
                let mut edited = Presenter::untitled();
                let input = edited.source_capture().expect("input");
                edited.insert_source(&input, None, "edit").expect("change");
                w.add_background(Screen::Example(edited));
                assert_eq!(answer(&w, &flow), Some(session::UNSAVED));
            } else {
                assert_eq!(answer(&w, &flow), Some(session::SAVING));
            }
            flow = FileLifecycle::default();
        }
    }

    #[test]
    #[ignore = "measure the complete decision in a Windows release build"]
    fn session_end_time_for_one_hundred_full_notes() {
        use pell_views::window::EDITABLE_LIMIT;

        let mut w = WindowSessions::empty();
        let flow = FileLifecycle::default();
        for _ in 0..100 {
            let mut inspection = Inspection::new(|_| {
                let text = "a".repeat(EDITABLE_LIMIT);
                Ok(SourcePage {
                    offset: 0,
                    more: false,
                    spans: vec![SourceSpan::Text(text.clone())],
                    editable: Some((b"", text)),
                })
            });
            let read = inspection.take_read().expect("reader");
            assert!(inspection.deliver(read.execute()));
            let (control, _) = inspection.present().edit_copy.expect("copy");
            let mut p = inspection
                .promote(control.activation.expect("edit"))
                .expect("note");
            // Prime the modified revision, then restore the last byte.
            // Every tab must compare equal before the window can say yes.
            for value in ["b", "a"] {
                p.insert_source(
                    &p.source_capture().expect("input"),
                    Some(EDITABLE_LIMIT - 1..EDITABLE_LIMIT),
                    value,
                )
                .expect("overwrite");
                if value == "b" {
                    assert!(p.needs_confirmation());
                }
            }
            w.add_background(Screen::Example(p));
        }
        assert_eq!(w.count(), 100);
        for label in ["new", "cached"] {
            let start = Instant::now();
            let result = answer(&w, &flow);
            let elapsed = start.elapsed();
            assert_eq!(result, None);
            println!("{label} session answer for 100 × {EDITABLE_LIMIT} bytes: {elapsed:?}");
        }
    }
}

impl pell_platform::QuitHost for Host {
    type Check = CloseCheck;
    const SESSION_BUSY: &'static str = session::BUSY;
    const SESSION_INSTALL_FAILED: fn(&mut Self) = |host| {
        host.file_failure = Some(session::INSTALL_FAILED);
    };

    fn query_session_end(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<&'static str> {
        if let Some(reason) = self.session_end_reason(cx) {
            return Some(reason);
        }
        let ticket = self.session_pause.begin(window.is_window_active());
        let timer = cx.background_executor().timer(Duration::from_secs(60));
        let handle = window
            .window_handle()
            .downcast::<Self>()
            .expect("window root");
        cx.spawn(async move |_, cx| {
            timer.await;
            while ticket.strong_count() != 0 {
                if handle
                    .update(cx, |host, _, cx| {
                        if host.session_pause.expire(&ticket) {
                            cx.notify();
                        }
                    })
                    .is_ok()
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(20))
                    .await;
            }
        })
        .detach();
        self.pause_cell_if_needed(cx);
        None
    }

    fn session_continues(&mut self, cx: &mut Context<Self>) {
        if self.session_pause.resume() {
            cx.notify();
        }
    }

    fn poll_quit(&mut self, check: CloseCheck, cx: &mut Context<Self>) -> bool {
        self.owns_check(check) && self.checking_close(cx)
    }

    fn abort_quit(&mut self, cx: &mut Context<Self>) {
        let start = self.tabs.starting_close.take();
        let starting = start.is_some();
        if let Some(start) = start {
            start.retire(&mut self.file_lifecycle, &mut self.dialog, |dialog| {
                dialog.opening_id
            });
        }
        abort_quit_check(&mut self.sessions, &mut self.tabs.checking, starting);
        self.file_failure = Some(labels::CLOSE_STOPPED);
        cx.notify();
    }

    fn stop_quit(&mut self, check: CloseCheck, cx: &mut Context<Self>) {
        if self.owns_check(check) {
            self.stop_for_input(cx);
        }
    }
}

impl Host {
    pub(super) fn session_end_reason(&self, cx: &Context<Self>) -> Option<&'static str> {
        let work = SessionWork {
            settings_write: self.profile.writing(),
            style_write: self.writing_style(),
            dialog: self.dialog.is_some(),
            panel: self.panel.is_some(),
            folder_picker: self.sidebar_picking(),
            editor_transfer: self.editor_transfer_pending(),
        };
        session_reason(&self.sessions, &self.file_lifecycle, work, || {
            self.unfinished_table_input(cx)
        })
    }

    pub(super) fn session_activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.session_pause.returned(active) {
            cx.notify();
        }
    }

    pub(super) fn checking_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tabs.checking.is_some() && !self.sessions.checking_close() {
            self.file_failure = Some(labels::CLOSE_CHANGED);
            self.cancel_check(cx);
        }
        self.tabs.checking.is_some()
    }

    pub(super) fn stop_for_input(&mut self, cx: &mut Context<Self>) {
        if self.tabs.checking.is_some() {
            self.file_failure = Some(labels::CLOSE_STOPPED);
            self.cancel_check(cx);
        }
    }

    pub(super) fn cancel_check(&mut self, cx: &mut Context<Self>) {
        if self.tabs.checking.take().is_some() {
            self.sessions.cancel_close_check();
            self.restart_drafts(cx);
            self.recheck_file(cx);
            cx.notify();
        }
    }

    pub(super) fn start_close_check(
        &mut self,
        scope: CloseScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let mut pending = match Checking::begin(&mut self.sessions, scope, now) {
            Ok(pending) => pending,
            Err(reason) => {
                if let Some(id) = refusal_owner(reason)
                    && self.sessions.active_id() != Some(id)
                {
                    self.switch_tab(id, window, cx);
                }
                self.file_failure = Some(explain_refusal(&mut self.sessions, reason));
                self.recheck_file(cx);
                cx.notify();
                return;
            }
        };
        self.tabs.starting_close = Some(StartingClose::default());
        let check = pending.check;
        // Arm both clocks before dispatch. Neither waits for a reader slot.
        pending._wake = Some([pending.notice_at, check.deadline()].map(|at| {
            let executor = cx.background_executor().clone();
            let timer = executor.timer(at.saturating_duration_since(Instant::now()));
            cx.spawn_in(window, async move |host, cx| {
                timer.await;
                // Some platform timers round down to whole milliseconds.
                while let Some(left) = at.checked_duration_since(Instant::now()) {
                    executor.timer(left.max(Duration::from_millis(1))).await;
                }
                let _ = host.update_in(cx, |host, window, cx| {
                    if !host.owns_check(check) || !host.checking_close(cx) {
                        return;
                    }
                    host.poll_close(check, window, cx);
                    if let Some(current) = &mut host.tabs.checking
                        && current.check == check
                        && current.reveal(Instant::now())
                    {
                        cx.notify();
                    }
                });
            })
        }));
        if self.file_failure.take().is_some() {
            cx.notify();
        }
        self.tabs.checking = Some(pending);
        self.observe_draft_close(cx);
        self.poll_close(check, window, cx);
        self.tabs.starting_close = None;
    }

    pub(super) fn owns_check(&self, check: CloseCheck) -> bool {
        self.tabs
            .checking
            .as_ref()
            .is_some_and(|c| c.check == check)
    }

    pub(super) fn poll_close(
        &mut self,
        check: CloseCheck,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        loop {
            match self.sessions.poll_close_check(check, Instant::now()) {
                ClosePoll::Work(work) => {
                    let Some(files) = self.files else {
                        // A non-desktop presenter has no reader. Let the deadline
                        // produce the same safe question as an unanswered read.
                        continue;
                    };
                    let delivery = start_read(work, files);
                    let readers = &mut self.tabs.checking.as_mut().expect("live check").readers;
                    let slot = readers.iter().position(Option::is_none).unwrap_or_else(|| {
                        readers.push(None);
                        readers.len() - 1
                    });
                    readers[slot] = Some(cx.spawn_in(window, async move |host, cx| {
                        let reply = delivery.receive().await;
                        let _ = host.update_in(cx, |host, window, cx| {
                            if host.owns_check(check) && host.checking_close(cx) {
                                host.tabs.checking.as_mut().expect("live check").readers[slot] =
                                    None;
                                // A failed spawn leaves this read unanswered.
                                // The deadline will ask before discarding it.
                                if let Some(reply) = reply {
                                    host.sessions.deliver_close_check(reply, Instant::now());
                                }
                                host.poll_close(check, window, cx);
                            }
                        });
                    }));
                }
                ClosePoll::Wait => return,
                ClosePoll::Stale => {
                    self.file_failure = Some(labels::CLOSE_CHANGED);
                    self.cancel_check(cx);
                    return;
                }
                ClosePoll::Ready => {
                    self.tabs.checking = None;
                    self.file_lifecycle.dismiss();
                    self.modal_press = None;
                    self.press = None;
                    self.end_input(window, cx);
                    self.request_leave(Continuation::Close, None, window, cx);
                    return;
                }
            }
        }
    }

    pub(super) fn cancel_visible_check(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.tabs.checking.as_ref().is_some_and(|c| c.visible) {
            return false;
        }
        self.cancel_check(cx);
        true
    }

    pub(super) fn check_notice(&self, p: Palette, cx: &Context<Self>) -> Option<Div> {
        let current = self.tabs.checking.as_ref().filter(|c| c.visible)?;
        let check = current.check;
        let cancel = button(
            false,
            cx,
            p,
            "cancel-check",
            CloseRequest::CANCEL,
            ButtonKind::Normal,
        )
        .child(CloseRequest::CANCEL)
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |host, _, window, cx| {
                window.prevent_default();
                if host.owns_check(check) {
                    host.cancel_check(cx);
                }
            }),
        )
        .on_click(cx.listener(move |host, _, _, cx| {
            if host.owns_check(check) {
                host.cancel_check(cx);
            }
        }));
        Some(
            super::island(p)
                .absolute()
                .bottom(px(48.))
                .right(px(16.))
                .items_center()
                .gap_2()
                .px_2()
                .child(checking_status())
                .child(cancel),
        )
    }

    pub(super) fn commit_before_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.cell_composing(cx) {
            self.file_failure = Some(labels::CLOSE_COMPOSING);
            cx.notify();
            return true;
        }
        self.commit_table_input(window, cx)
    }

    pub(super) fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.request_close(window, cx, pell_platform::CloseOrigin::Window);
    }

    pub(super) fn request_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        origin: pell_platform::CloseOrigin,
    ) -> pell_platform::CloseProgress<CloseCheck> {
        use pell_platform::CloseProgress::*;
        if self.session_pause.blocks_input() {
            return Stopped;
        }
        if self.checking_close(cx) {
            return Checking(self.tabs.checking.as_ref().expect("live check").check);
        }
        if let Some(result) = self.dismiss_settings(window, cx, origin) {
            if matches!(result, Stopped) && origin == pell_platform::CloseOrigin::Quit {
                self.file_failure = Some(labels::CLOSE_STOPPED);
                cx.notify();
            }
            return result;
        }
        if self.commit_before_close(window, cx) {
            return Stopped;
        }
        if self.defer_style_close(origin) {
            if origin == pell_platform::CloseOrigin::Quit {
                self.file_failure = Some(labels::CLOSE_STOPPED);
                cx.notify();
            }
            return Stopped;
        }
        self.sessions.yield_focus();
        if self.file_in_flight() {
            if !self.hold_file_work(cx) && self.sessions.writer().is_some() {
                self.file_failure = Some(labels::SAVE_BUSY);
                cx.notify();
            }
            return Stopped;
        }
        if self.panel.is_some() {
            self.cancel_panel(window, cx);
            return Dismissed;
        }
        if self.dialog.is_some() {
            self.request_leave(Continuation::Close, None, window, cx);
            return Stopped;
        }
        // Like a mounted comparison, a parked one is settled before leaving.
        if let Some(id) = self.sessions.pending_review() {
            self.switch_tab(id, window, cx);
            return Stopped;
        }
        self.leave_sheet(window, cx);
        self.start_close_check(CloseScope::Window, window, cx);
        self.tabs
            .checking
            .as_ref()
            .map_or(Stopped, |pending| Checking(pending.check))
    }

    pub(super) fn request_leave(
        &mut self,
        next: Continuation,
        previous: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.leave_actions_locked() {
            return;
        }
        let transition = match self.sessions.active_mut() {
            Some(Screen::Example(p)) => Decision::start(p, next),
            // Nothing here can be lost.
            Some(Screen::Inspection(_)) | None => Transition::Proceed(next),
        };
        match transition {
            Transition::Proceed(next) => self.proceed(next, window, cx),
            Transition::Confirm(decision) => {
                if let Some(previous) = previous {
                    window.focus(&previous, cx);
                }
                self.show_confirmation(decision, window, cx);
            }
            Transition::Stay => {
                if let Some(dialog) = &self.dialog {
                    self.tab_navigation = window.last_input_was_keyboard();
                    window.focus(&dialog.cancel, cx);
                    cx.notify();
                }
            }
        }
    }

    pub(super) fn proceed(
        &mut self,
        next: Continuation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(owner) = self.sessions.active_id() {
            self.file_notice.remove_save(owner);
        }
        match next {
            Continuation::Close => self.finish_desktop_close(window, cx),
            Continuation::New => self.start_untitled(window, cx),
            Continuation::Open(opened) => self.install_opened(opened, window, cx),
        }
    }

    pub(super) fn show_confirmation(
        &mut self,
        decision: Decision,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab_navigation = window.last_input_was_keyboard();
        let opening_id = if let Some(start) = &mut self.tabs.starting_close {
            start.install(&mut self.file_lifecycle, decision)
        } else {
            let id = decision.request().id();
            self.file_lifecycle.set_decision(decision);
            id
        };
        let dialog = self.dialog.insert(Dialog {
            opening_id,
            #[cfg(target_os = "macos")]
            speech: Default::default(),
            cancel: cx.focus_handle().tab_stop(true),
            note_backdrop_offset: Rc::default(),
            save: cx.focus_handle().tab_stop(true),
            save_as: cx.focus_handle().tab_stop(true),
            discard: cx.focus_handle().tab_stop(true),
            previous: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
            places: RefCell::default(),
            details: ScrollHandle::new(),
            wheel_remainder: Rc::new(Cell::new(0.)),
            layout: DecisionLayout::new(window),
        });
        window.focus(&dialog.cancel, cx);
        cx.notify();
    }

    fn answer_close(
        &mut self,
        request: &CloseRequest,
        answer: CloseAnswer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.is_some() || self.dialog.is_none() {
            return;
        }
        let replacement = self
            .file_lifecycle
            .decision()
            .is_some_and(Decision::is_replacement);
        let origin = self.sessions.close_origin();
        let Some(transition) =
            self.file_lifecycle
                .answer_leave(&mut self.sessions, *request, answer)
        else {
            return;
        };
        let dialog = self.dialog.take().expect("active confirmation");
        match transition {
            Transition::Proceed(next) => {
                self.proceed(next, window, cx);
            }
            Transition::Confirm(decision) => {
                self.file_lifecycle.set_decision(decision);
                window.focus(&dialog.cancel, cx);
                self.dialog = Some(dialog);
                self.reset_leave_details();
                cx.notify();
            }
            Transition::Stay => {
                self.file_failure = None;
                self.recheck_file(cx);
                self.tab_navigation = window.last_input_was_keyboard();
                if self.files.is_some() && !replacement {
                    self.restore_close_focus(origin, window, cx);
                } else if replacement
                    && matches!(self.sessions.active(), Some(Screen::Example(p)) if p.source_input().is_some())
                {
                    self.focus_editor(window, cx);
                } else {
                    self.focus_control(&dialog.previous, window, cx);
                }
                self.observe_draft_close(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn reset_leave_details(&mut self) {
        if let Some(dialog) = &self.dialog {
            self.modal_press = None;
            dialog.details.set_offset(point(px(0.), px(0.)));
            dialog.wheel_remainder.set(0.);
        }
    }

    pub(super) fn leave_actions_locked(&self) -> bool {
        self.dialog.is_some() && leave_save_in_flight(self.file_lifecycle.phase())
    }

    pub(super) fn focus_leave_save(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = &self.dialog else { return };
        let Some(decision) = self.file_lifecycle.decision() else {
            return;
        };
        // Returning to Cancel prevents another Return from reopening the picker.
        let focus = if !self.leave_actions_locked()
            && self.leave_save_command(decision.request()).is_some()
            && self.disk_warning().is_none()
            && self.save_refusal().is_none()
        {
            &dialog.save
        } else {
            &dialog.cancel
        };
        window.focus(focus, cx);
        cx.notify();
    }

    fn leave_save_command(&self, request: CloseRequest) -> Option<FileCommand> {
        self.files?;
        self.sessions.file_source().leave_save(request)
    }

    fn save_before_leave(
        &mut self,
        request: CloseRequest,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.leave_actions_locked()
            || self.file_lifecycle.decision().map(Decision::request) != Some(request)
        {
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(dialog) = &self.dialog {
            dialog.speech.retire();
        }
        self.run_file(self.file_target(), command, window, cx);
    }

    /// A file can finish opening or saving behind the question, so look at the
    /// open files on each frame. That allocates nothing until one changed.
    fn close_places(
        &self,
        dialog: &Dialog,
        shown: Option<&Path>,
    ) -> (Option<String>, Option<String>) {
        let (Some(shown), Some(active)) = (shown, self.sessions.active_id()) else {
            return (None, None);
        };
        let mut places = dialog.places.borrow_mut();
        let opened = places.open.changed(self.sessions.items(), active);
        let destination = elsewhere(self.file_lifecycle.phase(), shown);
        places.refresh(opened, shown, destination, || {
            self.sessions
                .items()
                .filter_map(|(_, screen)| screen.path())
                .filter(|peer| peer != shown && peer.file_name() == shown.file_name())
                .collect()
        });
        (places.shown.clone(), places.elsewhere.clone())
    }

    // The paint-only document and native caption masks sit below this overlay.
    pub(super) fn confirm_close(
        &self,
        p: Palette,
        dialog: &Dialog,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let decision = self.file_lifecycle.decision().expect("active confirmation");
        let request = decision.request();
        let details_overflow = dialog.details_overflow();
        let save_command = self.leave_save_command(request);
        let can_save = save_command.is_some();
        let note_discard = !can_save
            && matches!(self.sessions.active(), Some(Screen::Example(p)) if p.source_input().is_none());
        let busy = self.leave_actions_locked();
        let phase = self.file_lifecycle.phase();
        let Some(Screen::Example(presenter)) = self.sessions.active() else {
            unreachable!("leave confirmation needs an editor");
        };
        let item = presenter.close_item(&request).expect("active leave item");
        let question = close_question(dialog.opening_id, request, &item.0, save_command);
        let shown = item.2;
        let files = presenter.close_files(request);
        let (here, elsewhere) = self.close_places(dialog, shown);
        let feedback = if let Some(refusal) = self.save_refusal() {
            // The list already gives the full reason for this receipt.
            refusal.current_receipt().is_none().then(|| Feedback {
                message: refusal.message().to_owned(),
                location: refusal
                    .latest
                    .as_ref()
                    .filter(|_| shown != Some(refusal.destination()))
                    .map(|attempt| attempt.name()),
                failed: true,
            })
        } else {
            leave_save_feedback(phase, shown, elsewhere).or_else(|| {
                self.file_failure.map(|message| Feedback {
                    message: message.to_owned(),
                    location: None,
                    failed: true,
                })
            })
        };
        let attempt = self.file_lifecycle.generation();
        let title = question.title;
        #[cfg(target_os = "macos")]
        let announcement = dialog.speech.take().then_some(question.announcement);
        #[cfg(not(target_os = "macos"))]
        let announcement = Some(question.announcement);
        let summary = if note_discard {
            CloseRequest::FINAL_DISCARD_WARNING
        } else {
            request.summary(can_save)
        };
        let details = dialog.details.clone();
        let wheel_remainder = dialog.wheel_remainder.clone();
        let answer_button = |id: &'static str, label: &'static str, answer| {
            // Cancel retires the close request. An admitted write can still
            // update its own baseline but can no longer close the window.
            let busy = self.file_lifecycle.answer_locked(answer);
            let (kind, focus) = match answer {
                CloseAnswer::Cancel => (ButtonKind::Normal, &dialog.cancel),
                CloseAnswer::Discard if busy => (ButtonKind::Disabled, &dialog.discard),
                CloseAnswer::Discard if note_discard => (ButtonKind::Discard, &dialog.discard),
                CloseAnswer::Discard => (ButtonKind::Destructive, &dialog.discard),
            };
            let el = super::controls::keyboard_cue(
                button(false, cx, p, id, label, kind),
                self.tab_navigation,
                p,
                kind,
                focus,
            )
            .min_h(px(32.))
            .px_3()
            .font_weight(FontWeight::SEMIBOLD)
            .when(kind == ButtonKind::Discard, |el| {
                el.child(text_icon(Tool::Discard.icon(), IconSize::Small))
            })
            .child(label);
            if busy {
                el
            } else {
                self.modal_action(el, id, focus, cx, move |host, window, cx| {
                    host.answer_close(&request, answer, window, cx);
                })
            }
        };
        let save = |command: FileCommand, focus: &FocusHandle| {
            let id = command.id();
            let (label, spoken) = leave_label(command, request.has_protection());
            let kind = save_kind(command, save_command, busy);
            let el = super::controls::keyboard_cue(
                button(false, cx, p, id, spoken, kind),
                self.tab_navigation,
                p,
                kind,
                focus,
            )
            .min_h(px(32.))
            .aria_keyshortcuts(command.accessible_shortcuts())
            .min_w(px(if request.has_protection() { 76. } else { 88. }))
            .px_3()
            .font_weight(FontWeight::SEMIBOLD)
            .child(label);
            if busy {
                el
            } else {
                self.modal_action(el, id, focus, cx, move |host, window, cx| {
                    host.tab_navigation = window.last_input_was_keyboard();
                    host.save_before_leave(request, command, window, cx);
                })
            }
        };
        let discard = answer_button("discard", CloseRequest::DISCARD, CloseAnswer::Discard);
        let primary = save_command.map(|command| save(command, &dialog.save));
        let copy = (save_command == Some(FileCommand::Save)
            && (request.has_protection() || self.sessions.file_source().retry().is_some()))
        .then(|| save(FileCommand::SaveAs, &dialog.save_as));
        let actions = leave_actions(primary, copy, discard);
        // GPUI derives AccessKit node IDs from the full element path. A delayed
        // click on any retired button must never resolve to the next listener.
        let footer = decision::footer(
            answer_button("cancel", CloseRequest::CANCEL, CloseAnswer::Cancel),
            actions.into_iter().flatten(),
        )
        .id(question.footer_id);

        div()
            .id(question.dialog_id)
            .absolute()
            .inset_0()
            .text_color(rgb(p.ink))
            .text_size(px(pell_design::BODY_SIZE))
            .track_focus(&self.focus)
            .flex()
            .items_center()
            .justify_center()
            .p(px(decision::CLIENT_MARGIN))
            .child(decision::scrim(p))
            .role(Role::AlertDialog)
            .aria_label(title)
            .when(details_overflow, |el| {
                el.aria_keyshortcuts("PageUp PageDown Home End")
            })
            .a11y_synthetic_children(move |builder| {
                announce_question(builder.parent_node(), announcement);
            })
            .on_key_down(
                cx.listener(move |host, event: &gpui::KeyDownEvent, window, cx| {
                    if let Some(escape) = super::modal::Escape::from_event(event) {
                        window.prevent_default();
                        cx.stop_propagation();
                        if escape == super::modal::Escape::Fresh {
                            host.answer_close(&request, CloseAnswer::Cancel, window, cx);
                        }
                    } else if let Some(command) = super::new_note::file_shortcut(event)
                        && matches!(command, FileCommand::Save | FileCommand::SaveAs)
                    {
                        if !event.is_held
                            && let Some(primary) = save_command
                        {
                            let command = if command == FileCommand::Save {
                                primary
                            } else {
                                command
                            };
                            host.save_before_leave(request, command, window, cx);
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    } else if details_overflow && !event.keystroke.modifiers.modified() {
                        let limit = details.max_offset().y;
                        if limit == px(0.) {
                            return;
                        }
                        let offset = details.offset().y;
                        let next = match event.keystroke.key.as_str() {
                            "pageup" => detail_offset(offset, DETAIL_LINES, limit),
                            "pagedown" => detail_offset(offset, -DETAIL_LINES, limit),
                            "home" => px(0.),
                            "end" => -limit,
                            _ => return,
                        };
                        wheel_remainder.set(0.);
                        details.set_offset(point(px(0.), next));
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                }),
            )
            .child(
                dialog
                    .layout
                    .shell("decision", p)
                    .child(decision::attention_heading(
                        p,
                        title,
                        if request.has_edits() { summary } else { "" },
                        None,
                        icon(Icon::Leave, IconSize::Large, p.theme.warning().rgb),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(affected_item(
                                p,
                                dialog,
                                item,
                                files,
                                summary,
                                here,
                                window.viewport_size().height.as_f32(),
                            ))
                            .when(!request.has_edits(), |el| {
                                el.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(FEEDBACK_SIZE))
                                        .line_height(px(DETAIL_LINE))
                                        .text_color(rgb(p.quiet))
                                        .whitespace_normal()
                                        .child(gpui::Text::new_inaccessible(summary.into())),
                                )
                            })
                            .child(div().flex_none().min_h(px(DETAIL_LINE)).when_some(
                                feedback,
                                |row, feedback| {
                                    let (message, failed) = (feedback.full(), feedback.failed);
                                    let visible = feedback.visible(
                                        dialog.layout.body_width(
                                            window,
                                            p,
                                            decision::DECISION_WIDTH,
                                        ) - LEAD
                                            - FEEDBACK_GAP
                                            - 1.,
                                        |text| {
                                            filename::measure_at(window, text, FEEDBACK_SIZE, false)
                                        },
                                    );
                                    row.child(
                                        save_status(attempt, message, failed)
                                            .flex()
                                            .gap(px(FEEDBACK_GAP))
                                            .when(!failed, |el| {
                                                el.overflow_hidden().whitespace_nowrap()
                                            })
                                            .text_size(px(FEEDBACK_SIZE))
                                            .line_height(px(DETAIL_LINE))
                                            .text_color(rgb(if failed {
                                                p.danger
                                            } else {
                                                p.quiet
                                            }))
                                            .child(
                                                text_lead(if failed {
                                                    Icon::Warning
                                                } else {
                                                    Icon::Loading
                                                })
                                                .h(px(DETAIL_LINE)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .when(failed, |el| el.whitespace_normal())
                                                    .child(gpui::Text::new_inaccessible(
                                                        visible.into(),
                                                    )),
                                            ),
                                    )
                                },
                            )),
                    )
                    .child(footer),
            )
    }
}

/// Names and reasons share one scrollable area. Expose every full path
/// and reason to assistive technology even when the list is scrolled.
fn affected_item(
    p: Palette,
    dialog: &Dialog,
    item: (String, &'static str, Option<&Path>),
    files: Vec<(String, &'static str)>,
    summary: &str,
    folder: Option<String>,
    height: f32,
) -> Stateful<Div> {
    let (name, state, path) = item;
    let details_overflow = dialog.details_overflow();
    let shown = path.map(|path| CloseRequest::native_label(path.as_os_str()));
    let lines = if !files.is_empty() && height >= 450. {
        6.
    } else {
        DETAIL_LINES
    };
    let only_shown = shown_alone(shown.as_deref(), &files);
    let show_name = only_shown
        || shown.is_none()
        || files.first().map(|(file, _)| file.as_str()) != shown.as_deref();
    let layout_scroll = dialog.details.clone();
    let wheel_scroll = dialog.details.clone();
    let wheel_remainder = dialog.wheel_remainder.clone();

    affected_card(p, &name, state, shown.as_deref(), &files, summary)
        .on_scroll(move |event, window, cx| {
            let limit = wheel_scroll.max_offset().y;
            if !details_overflow || limit == px(0.) {
                return;
            }
            // Accumulate trackpad input, but move in full lines so neither
            // edge of the capped viewport cuts through the text.
            let delta = event.delta.pixel_delta(px(DETAIL_LINE)).y.as_f32();
            let offset = wheel_scroll.offset().y;
            let (next, remainder) = wheel_offset(offset, wheel_remainder.get() + delta, limit);
            wheel_remainder.set(remainder);
            if next != offset {
                wheel_scroll.set_offset(point(px(0.), next));
                window.refresh();
            }
            cx.stop_propagation();
        })
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .p_3()
        .child(icon(FileType::of(&name).icon(), IconSize::Medium, p.quiet))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .on_children_prepainted(move |_, window, _| {
                            if (layout_scroll.max_offset().y > px(0.)) != details_overflow {
                                window.request_animation_frame();
                            }
                        })
                        .id("leave-details")
                        .flex()
                        .flex_col()
                        .w_full()
                        .max_h(px(lines * DETAIL_LINE))
                        .overflow_hidden()
                        .track_scroll(&dialog.details)
                        .whitespace_normal()
                        .text_size(px(14.))
                        .line_height(px(DETAIL_LINE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(show_name, |el| {
                            el.child(
                                div()
                                    .flex_none()
                                    .child(gpui::Text::new_inaccessible(name.into())),
                            )
                        })
                        .children(files.into_iter().map(|(path, reason)| {
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .w_full()
                                .text_size(px(FEEDBACK_SIZE))
                                .when(!only_shown, |el| {
                                    el.child(div().child(gpui::Text::new_inaccessible(path.into())))
                                })
                                .child(
                                    div()
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(rgb(p.ink))
                                        .child(gpui::Text::new_inaccessible(reason.into())),
                                )
                        })),
                )
                .child(
                    div()
                        .mt(px(2.))
                        .flex()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .line_height(px(DETAIL_LINE))
                        .text_color(rgb(p.quiet))
                        .when_some(folder, |row, folder| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .text_ellipsis_middle()
                                    .child(gpui::Text::new_inaccessible(folder.into())),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .child(gpui::Text::new_inaccessible(" · ".into())),
                            )
                        })
                        .child(
                            div()
                                .flex_none()
                                .child(gpui::Text::new_inaccessible(state.into())),
                        ),
                )
                .when(details_overflow, |el| {
                    el.child(
                        div()
                            .id("leave-details-cue")
                            .role(Role::Label)
                            .aria_value(CloseRequest::SCROLL_DETAILS)
                            // Overflow can change after layout. Keep the cue
                            // readable without inheriting the live announcement.
                            .a11y_synthetic_children(|builder| {
                                quiet_detail(builder.parent_node());
                            })
                            .text_size(px(12.))
                            .line_height(px(DETAIL_LINE))
                            .text_color(rgb(p.quiet))
                            .child(gpui::Text::new_inaccessible(
                                CloseRequest::SCROLL_DETAILS.into(),
                            )),
                    )
                }),
        )
}

#[test]
fn leave_actions_lock_from_picker_start_until_the_attempt_settles() {
    use pell_views::operations::FileError;

    assert!(leave_save_in_flight(&FilePhase::Picking(FileKind::SaveAs)));
    assert!(leave_save_in_flight(&FilePhase::Working {
        kind: FileKind::SaveAs,
        path: "fresh.md".into(),
    }));
    assert!(!leave_save_in_flight(&FilePhase::Failed {
        kind: FileKind::SaveAs,
        path: None,
        error: FileError::Write,
    }));
    assert!(!leave_save_in_flight(&FilePhase::Idle));
}

#[cfg(test)]
fn saving(path: &Path) -> FilePhase {
    FilePhase::Working {
        kind: FileKind::SaveAs,
        path: path.to_owned(),
    }
}

#[test]
fn save_feedback_names_only_a_different_destination_and_retains_errors() {
    use pell_views::operations::FileError;

    let shown = Path::new("a").join("src").join("notes.md");
    let other = Path::new("b").join("src").join("notes.md");
    let say = |path: &Path, shown: Option<&Path>| {
        let phase = saving(path);
        let mut places = Places::default();
        if let Some(shown) = shown {
            places.refresh(true, shown, elsewhere(&phase, shown), Vec::new);
        }
        leave_save_feedback(&phase, shown, places.elsewhere)
            .expect("saving feedback")
            .full()
            .replace(std::path::MAIN_SEPARATOR, "/")
    };
    assert_eq!(say(&shown, Some(&shown)), "Saving…");
    assert_eq!(
        say(&shown.with_file_name("copy.md"), Some(&shown)),
        "Saving… · copy.md"
    );
    // The same name in another folder is a different file.
    assert_eq!(say(&other, Some(&shown)), "Saving… · notes.md · b/src");
    assert_eq!(
        say(&other.with_file_name("copy.md"), Some(&shown)),
        "Saving… · copy.md · b/src"
    );
    assert_eq!(say(&shown, None), "Saving… · notes.md");

    let failed = FilePhase::Failed {
        kind: FileKind::SaveAs,
        path: Some(other),
        error: FileError::Exists,
    };
    let feedback = leave_save_feedback(&failed, Some(&shown), None).expect("reason");
    assert!(feedback.failed);
    assert_eq!(feedback.full(), FileError::Exists.message());
    assert!(leave_save_feedback(&FilePhase::Picking(FileKind::SaveAs), None, None).is_none());
}

#[test]
fn locations_are_prepared_again_only_when_a_file_or_the_destination_changes() {
    let shown = Path::new("a").join("src").join("notes.md");
    let other = Path::new("b").join("src").join("notes.md");
    let to_other = saving(&other);
    let mut places = Places::default();
    let reads = Cell::new(0);
    let mut look = |opened, phase: &FilePhase, peers: &[PathBuf]| {
        places.refresh(opened, &shown, elsewhere(phase, &shown), || {
            reads.set(reads.get() + 1);
            peers.to_vec()
        });
        let read = |place: &Option<String>| {
            place
                .as_ref()
                .map(|text| text.replace(std::path::MAIN_SEPARATOR, "/"))
        };
        (read(&places.shown), read(&places.elsewhere), reads.get())
    };
    let some = |text: &str| Some(text.to_owned());
    let peers = std::slice::from_ref(&other);

    assert_eq!(look(true, &FilePhase::Idle, &[]), (some("src"), None, 1));
    assert_eq!(look(false, &FilePhase::Idle, &[]), (some("src"), None, 1));
    // A file with the same name opens behind the question, then closes.
    assert_eq!(
        look(true, &FilePhase::Idle, peers),
        (some("a/src"), None, 2)
    );
    assert_eq!(look(true, &FilePhase::Idle, &[]), (some("src"), None, 3));
    // A destination in a folder with the same name counts as well.
    let both = (some("a/src"), some("b/src"));
    assert_eq!(
        look(false, &to_other, &[]),
        (both.0.clone(), both.1.clone(), 4)
    );
    assert_eq!(look(false, &to_other, &[]), (both.0, both.1, 4));
    assert_eq!(look(false, &FilePhase::Idle, &[]), (some("src"), None, 5));
}

#[test]
fn long_save_feedback_keeps_the_location_and_the_accessible_value() {
    let name = format!("{}\u{200B}-final.md", "survey".repeat(90));
    let phase = saving(Path::new(&name));
    let feedback = leave_save_feedback(&phase, None, None).expect("saving feedback");
    let width = |text: &str| text.chars().count() as f32;
    assert_eq!(
        feedback.full(),
        format!("Saving… · \\!{}\\u{{200B}}-final.md", "survey".repeat(90))
    );
    let visible = feedback.visible(42., width);
    assert!(visible.contains('…'));
    assert!(visible.starts_with(labels::SAVING));
    assert!(visible.ends_with("-final.md"));

    let located = Feedback {
        location: Some("b/src".into()),
        ..feedback
    };
    let visible = located.visible(42., width);
    assert!(visible.ends_with(" · b/src") && width(&visible) <= 42.);
    assert!(located.full().ends_with("-final.md · b/src"));
}

#[test]
fn a_failed_save_keeps_every_word_of_its_reason_in_a_narrow_window() {
    use pell_views::operations::FileError;

    for error in [
        FileError::NoSpace,
        FileError::Denied,
        FileError::CannotReplace,
        FileError::InUse,
        FileError::Unclear(pell_views::operations::SaveCause::NoSpace),
        FileError::OwnMoved,
        FileError::OpenElsewhere,
        FileError::Unverified,
        FileError::UnsupportedTarget,
        FileError::Write,
    ] {
        let phase = FilePhase::Failed {
            kind: FileKind::SaveAs,
            path: None,
            error,
        };
        let feedback = leave_save_feedback(&phase, None, None).expect("reason");
        assert!(feedback.failed);
        let shown = feedback.visible(42., |text| text.chars().count() as f32);
        assert_eq!(shown, error.message());
    }
}

#[test]
fn detail_paging_realigns_after_reaching_a_fractionally_snapped_end() {
    let end = px(89.75);
    assert_eq!(detail_offset(px(0.), -6., end), -end);
    assert_eq!(detail_offset(-end, 3., end), px(-36.));
    assert_eq!(detail_offset(px(-36.), 3., end), px(0.));
}

#[test]
fn wheel_accumulates_a_full_line_and_clears_outward_motion_at_an_edge() {
    let limit = px(36.);
    let (offset, remainder) = wheel_offset(px(0.), -10., limit);
    assert_eq!((offset, remainder), (px(0.), -10.));
    let (offset, remainder) = wheel_offset(offset, remainder - 10., limit);
    assert_eq!((offset, remainder), (px(-18.), -2.));
    assert_eq!(wheel_offset(offset, remainder - 30., limit), (px(-36.), 0.));
}

#[test]
fn retry_and_save_as_keep_spoken_names_and_search_terms() {
    assert_eq!(
        leave_label(FileCommand::Save, true),
        ("Try again", "Try again")
    );
    assert_eq!(leave_label(FileCommand::Save, false), ("Save", "Save"));
    let (visible, spoken) = leave_label(FileCommand::SaveAs, true);
    assert_eq!(visible, "Save\u{a0}As…");
    assert_eq!(visible.replace('\u{a0}', " "), spoken);
    assert_eq!(spoken, "Save As…");
    for message in [
        labels::DENIED,
        labels::NO_SPACE,
        labels::IN_USE,
        labels::UNSAFE_REPLACE,
        labels::MISSING,
        labels::FILE_MISSING,
    ] {
        assert!(message.contains("Save\u{a0}As"));
    }
}

#[test]
fn renewed_questions_follow_the_file_and_retire_only_the_footer() {
    use pell_views::{operations::FileLifecycle, presentation::files::Files};
    use std::{fs, time::SystemTime};

    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("pell-question-{}-{unique}", std::process::id()));
    fs::create_dir(&dir).expect("fixture directory");
    let path = dir.canonicalize().expect("folder").join("M.md");
    let away = path.with_extension("away");
    fs::write(&path, "original").expect("note");
    let files = Files::native(&[]);
    let mut sessions = WindowSessions::new(files.open(path.clone()).expect("open").into());
    let recheck = |sessions: &mut WindowSessions| {
        sessions.window_returned();
        let reply = sessions.start_recheck().expect("comparison").execute(files);
        assert!(sessions.finish_recheck(reply));
    };
    fs::rename(&path, &away).expect("move aside");
    recheck(&mut sessions);
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("editor");
    };
    let first = p.request_close().expect("missing original");
    let opening_id = first.id();
    let current = |sessions: &WindowSessions, request: CloseRequest| {
        let Some(Screen::Example(p)) = sessions.active() else {
            panic!("editor");
        };
        let (name, _, _) = p.close_item(&request).expect("current item");
        let command = sessions.file_source().leave_save(request);
        close_question(opening_id, request, &name, command)
    };
    let clean = current(&sessions, first);
    #[cfg(target_os = "macos")]
    let speech = super::Polite::default();
    #[cfg(target_os = "macos")]
    let pending = speech.begin().expect("first question");
    assert_eq!(
        clean.announcement,
        if cfg!(target_os = "macos") {
            "Close this document?"
        } else {
            "Close this document? M.md. Choose Save As to keep a copy, or Discard to continue without one."
        }
    );
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("editor");
    };
    p.insert_source(&p.source_capture().expect("source"), None, "edit")
        .expect("insert");
    let request = p.request_close().expect("edited note");
    let decision = Decision::at_launch(p).expect("pending close");
    let edited = current(&sessions, request);
    assert_eq!(edited.dialog_id, clean.dialog_id);
    assert_ne!(edited.footer_id, clean.footer_id);
    assert_eq!(
        edited.announcement,
        if cfg!(target_os = "macos") {
            "Save before closing?"
        } else {
            "Save before closing? M.md. Choose Save As to keep your edits, or Discard to lose them."
        }
    );

    #[cfg(target_os = "macos")]
    {
        assert_ne!(clean.title, edited.title);
        assert!(speech.begin().is_none(), "renewal keeps the original wait");
        assert!(pending());
        let mut node = Node::new(Role::AlertDialog);
        announce_question(
            &mut node,
            speech.take().then(|| edited.announcement.clone()),
        );
        assert_eq!(node.value(), Some(edited.title));
    }
    let mut flow = FileLifecycle::default();
    flow.set_decision(decision);
    fs::rename(&away, &path).expect("restore original");
    recheck(&mut sessions);
    sessions.refresh_file_decision(&mut flow);
    let restored = flow.decision().expect("edits remain").request();
    let save = current(&sessions, restored);
    #[cfg(target_os = "macos")]
    assert!(speech.begin().is_none(), "renewal after speech stays quiet");
    assert_eq!(save.dialog_id, edited.dialog_id);
    assert_ne!(save.footer_id, edited.footer_id);
    assert_eq!(
        save.announcement,
        if cfg!(target_os = "macos") {
            "Save before closing?"
        } else {
            "Save before closing? M.md. Choose Save to keep your edits, or Discard to lose them."
        }
    );
    let renamed = close_question(opening_id, restored, "Other.md", Some(FileCommand::Save));
    assert_eq!(
        renamed.announcement,
        save.announcement.replace("M.md", "Other.md")
    );

    // The evidence changed twice before the answer arrived. The choices did not.
    fs::rename(&path, &away).expect("move aside");
    recheck(&mut sessions);
    fs::rename(&away, &path).expect("restore original");
    recheck(&mut sessions);
    let Some(Transition::Confirm(renewed)) =
        flow.answer_leave(&mut sessions, restored, CloseAnswer::Discard)
    else {
        panic!("stale discard must renew the question");
    };
    let again = current(&sessions, renewed.request());
    assert_eq!(again.dialog_id, save.dialog_id);
    assert_ne!(again.footer_id, save.footer_id);
    assert_eq!(again.announcement, save.announcement);

    flow.set_decision(renewed);
    fs::rename(&path, &away).expect("move aside");
    recheck(&mut sessions);
    sessions.refresh_file_decision(&mut flow);
    let missing = current(&sessions, flow.decision().expect("missing again").request());
    assert_eq!(missing.dialog_id, again.dialog_id);
    assert_ne!(missing.footer_id, again.footer_id);
    assert_eq!(missing.announcement, edited.announcement);
    drop(sessions);
    fs::remove_dir_all(dir).expect("remove fixture");
}

#[test]
fn identical_untitled_questions_have_separate_openings() {
    let open = || {
        let mut p = pell_views::presentation::Presenter::untitled();
        p.insert_source(&p.source_capture().expect("source"), None, "edit")
            .expect("insert");
        let request = p.request_close().expect("edited note");
        let (name, _, _) = p.close_item(&request).expect("item");
        close_question(request.id(), request, &name, Some(FileCommand::SaveAs))
    };
    let first = open();
    let second = open();
    assert_eq!(first.announcement, second.announcement);
    assert_ne!(first.dialog_id, second.dialog_id);
    assert_ne!(first.footer_id, second.footer_id);
}

#[cfg(target_os = "macos")]
#[test]
fn inactive_question_waits_for_an_uninterrupted_active_frame() {
    let mut speech = super::Polite::default();
    assert!(!speech.needs_active_paint(false), "opened inactive");
    assert!(speech.needs_active_paint(true));
    let old = speech.begin().expect("first active paint");
    assert!(!speech.needs_active_paint(false));
    assert!(speech.needs_active_paint(true));
    let current = speech.begin().expect("fresh wait on return");
    assert!(!old());
    assert!(!speech.take());
    assert!(current());
    assert!(
        !speech.needs_active_paint(false),
        "inactive before delivery"
    );
    assert!(!speech.take());
    assert!(speech.needs_active_paint(true));
    let resumed = speech.begin().expect("wait again before delivery");
    assert!(resumed());
    assert!(speech.take());
    assert!(!speech.needs_active_paint(false));
    assert!(!speech.needs_active_paint(true));
    assert!(speech.begin().is_none(), "already spoken");
}

#[cfg(target_os = "macos")]
#[test]
fn only_the_current_opening_speaks_its_visible_title_once() {
    let speech = super::Polite::default();
    let mut before = Node::new(Role::AlertDialog);
    announce_question(&mut before, None);
    assert!(before.is_modal());
    assert_eq!(before.live(), Some(Live::Off));
    assert_eq!(before.value(), None);
    let pending = speech.begin().expect("first render");
    assert!(speech.begin().is_none(), "redraw while waiting");
    assert!(!speech.take());
    assert!(pending());
    let mut p = pell_views::presentation::Presenter::untitled();
    p.insert_source(&p.source_capture().expect("source"), None, "edit")
        .expect("insert");
    let request = p.request_close().expect("edited note");
    let question = close_question(request.id(), request, "Untitled", Some(FileCommand::SaveAs));
    let mut after = Node::new(Role::AlertDialog);
    announce_question(&mut after, speech.take().then_some(question.announcement));
    assert_eq!(after.value(), Some(question.title));
    assert_eq!(after.live(), Some(Live::Polite));
    assert!(!speech.take(), "redraw");
    assert!(speech.begin().is_none(), "return after failure");
    let closed = super::Polite::default().begin().expect("another opening");
    assert!(!closed(), "closed before delivery");
    let interrupted = super::Polite::default();
    let pending = interrupted.begin().expect("next question");
    interrupted.retire();
    assert!(!pending(), "save or deactivation before delivery");
    assert!(interrupted.begin().is_none());
}

#[test]
fn only_the_question_and_save_feedback_are_live() {
    let mut dialog = Node::new(Role::AlertDialog);
    announce_question(&mut dialog, Some("Question? Name. Choice.".into()));
    assert!(dialog.is_modal());
    assert_eq!(dialog.value(), Some("Question? Name. Choice."));
    assert_eq!(dialog.live(), Some(Live::Polite));

    let mut cue = Node::new(Role::Label);
    cue.set_value(CloseRequest::SCROLL_DETAILS);
    quiet_detail(&mut cue);
    assert_eq!(cue.live(), Some(Live::Off));
    assert_eq!(cue.value(), Some(CloseRequest::SCROLL_DETAILS));

    let render = |text: &str, failed| {
        use gpui::Element;
        let face = save_status(1, text.into(), failed);
        let mut node = Node::new(face.a11y_role().expect("save feedback"));
        face.write_a11y_info(&mut node);
        announce_feedback(&mut node, failed);
        assert_eq!(node.value(), Some(text));
        assert_eq!(node.label(), (!cfg!(target_os = "macos")).then_some(text));
        (Element::id(&face).expect("save attempt"), node)
    };
    let saving = render("Saving", false);
    assert_eq!(saving, render("Saving", false));
    let (_, status) = saving;
    assert_eq!(status.role(), Role::Status);
    assert_eq!(status.live(), Some(Live::Polite));
    let failure = render("Save failed", true);
    assert_eq!(failure, render("Save failed", true));
    let (_, alert) = failure;
    assert_eq!(alert.role(), Role::Alert);
    assert_eq!(alert.live(), Some(Live::Assertive));
}

#[cfg(test)]
fn card_value(
    name: &str,
    state: &str,
    shown: Option<&str>,
    files: &[(String, &'static str)],
    summary: &str,
) -> String {
    use gpui::Element;

    let card = affected_card(
        Palette::new(Default::default()),
        name,
        state,
        shown,
        files,
        summary,
    );
    let role = card.a11y_role().expect("file card");
    let mut node = Node::new(role);
    card.write_a11y_info(&mut node);
    // GPUI applies the parent callback after writing the element attributes.
    quiet_detail(&mut node);
    assert_eq!(node.live(), Some(Live::Off));
    assert_eq!(role, Role::Label);
    assert_eq!(node.label(), None);
    assert_eq!(node.description(), None);
    let value = node.value().expect("file card text");
    assert_eq!(value.matches(summary).count(), 1);
    value.to_owned()
}

#[test]
fn affected_files_announce_each_reason_even_at_the_same_path() {
    let path = CloseRequest::native_label("one\nnote".as_ref());
    let state = labels::CHECK_SAVE;
    let summary = "Discard closes this document without keeping a recovery copy. It won't delete the files listed here.";
    let missing = labels::ORIGINAL_UNAVAILABLE;
    let unclear = labels::UNCLEAR_DOCUMENT;
    let other = labels::save_reason("two/note", labels::UNSETTLED_WRITE);
    let mut reasons = vec![(path.clone(), missing)];
    assert_eq!(
        card_value("note", state, Some(&path), &reasons, summary),
        format!("{path}\n{state}\n{missing}\n{summary}"),
    );
    reasons.push((path.clone(), unclear));
    let both = format!("{path}\n{state}\n{missing}\n{unclear}");
    assert_eq!(
        card_value("note", state, Some(&path), &reasons, summary),
        format!("{both}\n{summary}"),
    );
    // Keep reasons for the shown file together, even with an intervening save.
    reasons.insert(1, ("two/note".into(), labels::UNSETTLED_WRITE));
    assert_eq!(
        card_value("note", state, Some(&path), &reasons, summary),
        format!("{both}\n{other}\n{summary}"),
    );
    let feedback = Feedback {
        message: labels::DENIED.into(),
        location: Some("name".repeat(90)),
        failed: true,
    };
    let visible = feedback.visible(42., |s| s.chars().count() as f32);
    assert!(visible.ends_with(labels::DENIED));
    assert!(visible.contains('…') && feedback.full().contains(&"name".repeat(90)));
}

#[test]
fn edited_files_end_with_the_summary_even_without_save_entries() {
    let summary = "Discarded edits cannot be recovered.";
    let state = labels::UNSAVED_EDITS;
    assert_eq!(
        card_value("note", state, Some("one/note"), &[], summary),
        format!("one/note\n{state}\n{summary}"),
    );
    let files = [("two/note".into(), labels::UNSETTLED_WRITE)];
    let other = labels::save_reason("two/note", labels::UNSETTLED_WRITE);
    for (name, state) in [
        ("Untitled", state),
        ("Copy", "Temporary copy · Unsaved edits"),
    ] {
        assert_eq!(
            card_value(name, state, None, &files, summary),
            format!("{name}\n{state}\n{other}\n{summary}"),
        );
    }
}

#[test]
fn protected_questions_only_offer_cancel_available_saves_and_discard() {
    let labels = |primary, copy| {
        std::iter::once(CloseRequest::CANCEL)
            .chain(
                leave_actions(primary, copy, CloseRequest::DISCARD)
                    .into_iter()
                    .flatten(),
            )
            .collect::<Vec<_>>()
    };
    let retry = leave_label(FileCommand::Save, true).1;
    let copy = leave_label(FileCommand::SaveAs, true).1;
    assert_eq!(
        labels(Some(retry), Some(copy)),
        ["Cancel", "Discard", "Save As…", "Try again"]
    );
    assert_eq!(labels(Some(copy), None), ["Cancel", "Discard", "Save As…"]);
    assert_eq!(labels(None, None), ["Cancel", "Discard"]);
    assert_eq!(labels(Some("Save"), None), ["Cancel", "Discard", "Save"]);
}

#[test]
fn only_the_primary_save_is_affirmative() {
    use FileCommand::{Save, SaveAs};
    assert!(save_kind(SaveAs, Some(Save), false) == ButtonKind::Normal);
    for command in [Save, SaveAs] {
        assert!(save_kind(command, Some(command), false) == ButtonKind::Affirmative);
        assert!(save_kind(command, Some(command), true) == ButtonKind::Disabled);
    }
}

#[test]
fn a_single_current_file_uses_its_name_but_speaks_its_path() {
    let path = "one/note";
    let files = [("one/note".to_owned(), labels::ORIGINAL_UNAVAILABLE)];
    assert!(shown_alone(Some(path), &files));
    let summary = "Discarded edits cannot be recovered.";
    assert_eq!(
        card_value("note", labels::UNSAVED_EDITS, Some(path), &files, summary),
        format!(
            "{path}\n{}\n{}\n{summary}",
            labels::UNSAVED_EDITS,
            labels::ORIGINAL_UNAVAILABLE
        ),
    );
    assert!(!shown_alone(Some("two/note"), &files));
    assert!(!shown_alone(None, &files));
}
