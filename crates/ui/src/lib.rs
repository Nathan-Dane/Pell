//! Both hosts launch the same kit with portable state.
//! ```no_run
//! use pell_views::presentation::{Gallery, Presenter};
//! pell_ui::run(Presenter::gallery(Gallery::default()));
//! ```
//! Native builders and styling stay private.
//! ```compile_fail
//! use pell_ui::island;
//! ```
//! ```compile_fail
//! use pell_ui::surface;
//! ```
//! ```compile_fail
//! use pell_ui::control;
//! ```
//! ```compile_fail
//! use pell_ui::Palette;
//! ```
mod caret;
mod chrome;
mod close;
mod content;
mod controls;
mod desktop;
#[path = "desktop/settings.rs"]
mod desktop_settings;
pub use desktop_settings::DesktopProfile;
pub use pell_platform::WindowOpenFailed;
#[cfg(windows)]
pub use pell_platform::show_startup_error;
mod editor;
mod empty;
mod field;
mod files;
mod frame;
mod gallery;
mod icon;
mod inspection;
mod launch;
pub use launch::FileLaunch;
mod modal;
mod new_note;
mod settings;
mod sidebar;
mod surfaces;
mod viewport;
#[cfg(windows)]
use controls::is_button_space;
use controls::{
    BUTTON_GAP, BUTTON_PADDING, ButtonKind, Face, button, clear_focus_cues, control, control_face,
    is_traversal, pointer_focus, repeated_activation,
};
use gpui::{Context, Div, FocusHandle, Render, Role, Stateful, Window, div, prelude::*, px, rgb};
use pell_design::appearance::{BorderPolicy, ColorScheme, Theme};
use pell_views::window::recovery::{DraftPass, DraftStatus, DraftWake};
use pell_views::{
    preferences::{Settings, SystemContrast, ThemeChoice},
    presentation::{Content, Control, Inspection, Intent, Presentation, Presenter},
    window::{Screen, WindowSessions},
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    theme: Theme,
    colors: pell_design::Palette,
    scale_factor: f32,
}

impl Palette {
    fn new(theme: Theme) -> Self {
        Self {
            theme,
            colors: theme.palette(),
            scale_factor: 1.,
        }
    }

    #[cfg(test)]
    fn for_scheme(scheme: ColorScheme) -> Self {
        Self::new(Theme {
            scheme,
            ..Theme::default()
        })
    }
}

impl std::ops::Deref for Palette {
    type Target = pell_design::Palette;

    fn deref(&self) -> &Self::Target {
        &self.colors
    }
}

// AppKit requires the process main thread. Run one window per invocation.
#[cfg(feature = "native-checks")]
#[doc(hidden)]
pub fn native_check(name: &str) {
    type Check = fn(&'static str);
    let checks: &[(&'static str, Check)] = &[
        #[cfg(target_os = "macos")]
        ("edited_quit_keeps_note", desktop::edited_quit_keeps_note),
        (
            "close_host_wakes_and_observes_occluded_controls",
            desktop::close_host_wakes_and_observes_occluded_controls,
        ),
        (
            "composing_source_survives_close_until_unmark_before_x",
            editor::composing_source_survives_close_until_unmark_before_x,
        ),
        (
            "composing_cell_survives_close_until_unmark_before_x",
            field::composing_cell_survives_close_until_unmark_before_x,
        ),
    ];
    let Some((name, run)) = checks
        .iter()
        .copied()
        .find(|(candidate, _)| *candidate == name)
    else {
        for (candidate, _) in checks {
            eprintln!("{candidate}");
        }
        std::process::exit(2);
    };
    // Panics in callbacks and detached tasks must fail the whole check.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        std::process::exit(1);
    }));
    run(name);
}

#[cfg(feature = "native-checks")]
fn native_pass(name: &str) {
    use std::io::Write;
    // AppKit can terminate the process inside quit without returning to main.
    let mut out = std::io::stdout().lock();
    writeln!(out, "PASS {name}").expect("write native check result");
    out.flush().expect("flush native check result");
}

pub fn run(presenter: Presenter) {
    launch(
        presenter.title(),
        WindowSessions::new(Screen::Example(presenter)),
        None,
    );
}

pub fn run_workspace() {
    launch_gallery(
        pell_views::presentation::gallery_documents::WORKSPACE,
        GalleryScene::Workspace,
    );
}

pub fn run_review() {
    launch_gallery(pell_views::gallery_review::TITLE, GalleryScene::Review);
}

pub use gallery::table::TablePreset;

pub fn run_table(preset: TablePreset) {
    launch(
        Presenter::gallery(Default::default()).title(),
        gallery::table::sample(preset),
        Some(GalleryScene::Table),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GalleryScene {
    Workspace,
    Review,
    Table,
}

fn launch_gallery(title: &'static str, scene: GalleryScene) {
    let presenter = Presenter::gallery(Default::default());
    launch(
        title,
        WindowSessions::new(Screen::Example(presenter)),
        Some(scene),
    );
}

pub fn inspect(session: Inspection) {
    launch(
        session.present().title,
        WindowSessions::new(Screen::Inspection(session)),
        None,
    );
}

use pell_views::presentation::files::Files;

/// Launch the desktop and run blocking profile operations on a worker.
pub fn desktop(
    files: Files,
    profile: DesktopProfile,
    styles_directory: fn() -> Option<std::path::PathBuf>,
    mut paths: impl Iterator<Item = std::path::PathBuf> + 'static,
    app_id: Option<&'static str>,
) -> Result<(), WindowOpenFailed> {
    let start = move |path| FileLaunch::start(path, files);
    let initial = paths.next().map(start);
    let title = pell_views::presentation::files::labels::EMPTY_WINDOW;
    pell_platform::run_window(title, true, app_id, move |mut events| {
        // Finder normally delivers before the launch callback. Check again
        // at construction for callbacks during asynchronous window creation.
        let initial = initial.or_else(|| events.first().map(start));
        move |window: &mut Window, cx: &mut Context<Host>| {
            let initial = initial.or_else(|| events.first().map(start));
            let (_, sessions, pending) = desktop_start(initial);
            let mut host = build_host(title, sessions, Some((files, pending)), None)(window, cx);
            host.styles_directory = Some(styles_directory);
            host.start_profile(profile, window, cx);
            host.accept_files(paths, events, window, cx);
            host
        }
    })
}

fn desktop_start(
    initial: Option<FileLaunch>,
) -> (&'static str, WindowSessions, Option<launch::Pending>) {
    desktop_start_with(initial, WindowSessions::new)
}

fn desktop_start_with(
    initial: Option<FileLaunch>,
    untitled: impl FnOnce(Screen) -> WindowSessions,
) -> (&'static str, WindowSessions, Option<launch::Pending>) {
    if let Some(initial) = initial {
        return (
            pell_views::presentation::files::labels::EMPTY_WINDOW,
            initial.sessions,
            Some(initial.pending),
        );
    }
    let presenter = Presenter::untitled();
    (
        presenter.title(),
        untitled(Screen::Example(presenter)),
        None,
    )
}

fn launch(title: &'static str, sessions: WindowSessions, scene: Option<GalleryScene>) {
    pell_platform::run(title, build_host(title, sessions, None, scene));
}

fn guard_close(scene: Option<GalleryScene>, desktop: bool, sessions: &WindowSessions) -> bool {
    desktop
        || (scene != Some(GalleryScene::Table)
            && matches!(sessions.active(), Some(Screen::Example(p)) if p.is_editable()))
}

fn build_host(
    title: &'static str,
    sessions: WindowSessions,
    desktop: Option<(Files, Option<launch::Pending>)>,
    scene: Option<GalleryScene>,
) -> impl FnOnce(&mut Window, &mut Context<Host>) -> Host {
    build_host_with_drafts(title, sessions, desktop, scene, None)
}

fn build_host_with_drafts(
    title: &'static str,
    sessions: WindowSessions,
    desktop: Option<(Files, Option<launch::Pending>)>,
    scene: Option<GalleryScene>,
    signals: Option<launch::DraftSignals>,
) -> impl FnOnce(&mut Window, &mut Context<Host>) -> Host {
    let (files, initial) = desktop.map_or((None, None), |(files, pending)| (Some(files), pending));
    move |window, cx| {
        if guard_close(scene, files.is_some(), &sessions) {
            pell_platform::guard_close(window, cx, Host::request_close);
        }
        let focus = cx.focus_handle();
        let grid_focus = cx.focus_handle().tab_stop(true);
        window.focus(
            if scene == Some(GalleryScene::Table) {
                &grid_focus
            } else {
                &focus
            },
            cx,
        );
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();
        cx.on_focus_lost(window, Host::restore_focus).detach();
        if scene == Some(GalleryScene::Table) || files.is_some() {
            cx.on_blur(&grid_focus, window, Host::grid_blurred).detach();
            cx.observe_window_bounds(window, |host, _, cx| host.cancel_table_move(cx))
                .detach();
        }
        cx.observe_window_activation(window, |host, window, cx| {
            host.session_activation(window.is_window_active(), cx);
            if !window.is_window_active() {
                host.sidebar.deactivate_files();
                #[cfg(target_os = "macos")]
                host.tabs.record_move(None);
            }
            #[cfg(target_os = "macos")]
            if let Some(dialog) = &mut host.dialog
                && dialog.speech.needs_active_paint(window.is_window_active())
            {
                cx.notify();
            }
            host.restore_focus(window, cx);
            if window.is_window_active() && !host.table_gallery {
                host.returned_to_files(window, cx);
                if host.opening.as_ref().is_some_and(empty::Opening::ready) {
                    window.focus(&host.focus, cx);
                }
                host.sessions.window_returned();
                host.recheck_file(cx);
                host.sessions.check_draft_setting();
            }
        })
        .detach();
        let workspace = scene == Some(GalleryScene::Workspace);
        cx.observe_window_bounds(window, |host, window, cx| {
            if let Some(scene) = &mut host.workspace {
                scene.interrupt_drag(window, cx);
                cx.notify();
            }
        })
        .detach();
        let mut host = Host {
            session_pause: Default::default(),
            profile: Default::default(),
            styles_directory: None,
            // The gallery stays opaque but follows the contrast setting.
            materials: Some(pell_platform::WindowMaterials::new(
                files.is_some(),
                window,
                cx,
            )),
            #[cfg(target_os = "macos")]
            lights: None,
            local: Default::default(),
            islands: Default::default(),
            caption: pell_platform::caption(window),
            #[cfg(windows)]
            caption_key: None,
            last_title: title.into(),
            files,
            tabs: Default::default(),
            sidebar: Default::default(),
            panel: None,
            file_lifecycle: Default::default(),
            file_failure: None,
            file_notice: Default::default(),
            file_hold: false,
            save_retry: None,
            tab_navigation: false,
            dialog: None,
            buttons: Default::default(),
            press: None,
            modal_press: None,
            patterns: None,
            workspace: workspace.then(|| Box::new(gallery::workspace::Workspace::new(cx))),
            workspace_visible: workspace,
            table_gallery: scene == Some(GalleryScene::Table),
            rebuild: Default::default(),
            table: None,
            review: (scene == Some(GalleryScene::Review))
                .then(|| Box::new(gallery::review::Scene::new())),
            note_focus: None,
            note_scroll: gpui::ScrollHandle::new(),
            focus,
            grid_focus,
            sessions,
            drafts: None,
            opening: None,
            native_events: None,
            launch_delivery: None,
            launch_keys: Default::default(),
            editor: editor::Editor::new(window, cx),
            scroll: gpui::ScrollHandle::new(),
        };
        // The gallery owns an editable sample solely for table history. Skip
        // document decisions, source focus, tab bookkeeping and file startup.
        if host.table_gallery {
            return host;
        }
        if let Some(signals) = signals {
            host.listen_for_drafts(signals, window, cx);
        }
        if let Some(Screen::Example(presenter)) = host.sessions.active_mut()
            && let Some(decision) = pell_views::operations::Decision::at_launch(presenter)
        {
            if decision.is_replacement() {
                host.show_confirmation(decision, window, cx);
            } else {
                // A supplied question has no owning window walk. Retire only
                // that request before checking the newly mounted window.
                let _ = presenter.answer_close(
                    &decision.request(),
                    pell_views::presentation::CloseAnswer::Cancel,
                );
                host.close_window(window, cx);
            }
        } else if matches!(host.sessions.active(), Some(Screen::Example(presenter)) if presenter.source_capture().is_some())
        {
            host.focus_editor(window, cx);
        }
        host.tabs.pristine =
            matches!(host.sessions.active(), Some(Screen::Example(p)) if p.destination().is_none());
        host.remember_current();
        if let Some(pending) = initial {
            host.launch_file(pending, window, cx);
        } else {
            host.schedule_read(cx);
        }
        host
    }
}

type ControlId = (&'static str, usize);

/// Header buttons built with their document. The host places them.
#[derive(Default)]
struct HeaderControls {
    plus: Option<gpui::AnyElement>,
    file: Option<gpui::AnyElement>,
}

// AccessKit posts live values before focus in the same update. Finish the
// first frame before allowing time for the follow-up native focus update.
#[cfg(target_os = "macos")]
#[derive(Default)]
struct Polite(std::rc::Rc<std::cell::Cell<Speech>>);

#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Speech {
    #[default]
    New,
    Waiting,
    Ready,
    Retired,
}

#[cfg(target_os = "macos")]
impl Polite {
    // Only the mounted question or latest move owns the state. A timer
    // left behind by a replacement cannot publish into its successor.
    fn begin(&self) -> Option<impl FnOnce() -> bool + use<>> {
        if self.0.get() != Speech::New {
            return None;
        }
        self.0.set(Speech::Waiting);
        let pending = std::rc::Rc::downgrade(&self.0);
        Some(move || {
            let Some(state) = pending.upgrade() else {
                return false;
            };
            if state.get() != Speech::Waiting {
                return false;
            }
            state.set(Speech::Ready);
            true
        })
    }

    fn defer(&self, window: &Window, cx: &Context<Host>) {
        let Some(pending) = self.begin() else { return };
        let host = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(100))
                        .await;
                    if pending() {
                        let _ = host.update(cx, |_, cx| cx.notify());
                    }
                })
                .detach();
        });
    }

    // An inactive window may never paint. Drop the old cell on deactivation
    // so even a timer firing after reactivation cannot shorten the new wait.
    fn needs_active_paint(&mut self, active: bool) -> bool {
        if !active && matches!(self.0.get(), Speech::Waiting | Speech::Ready) {
            *self = Self::default();
        }
        active && self.0.get() == Speech::New
    }

    fn take(&self) -> bool {
        if self.0.get() != Speech::Ready {
            return false;
        }
        self.retire();
        true
    }

    fn retire(&self) {
        self.0.set(Speech::Retired);
    }
}

struct Host {
    session_pause: close::SessionPause,
    // Retain refusal evidence and distinguish read failures from missing files.
    profile: desktop_settings::Profile,
    styles_directory: Option<fn() -> Option<std::path::PathBuf>>,
    opening: Option<empty::Opening>,
    native_events: Option<gpui::Task<()>>,
    launch_delivery: Option<gpui::Task<()>>,
    launch_keys: empty::LaunchKeys,
    materials: Option<pell_platform::WindowMaterials>,
    local: surfaces::Local,
    islands: chrome::Islands,
    caption: pell_platform::Caption,
    #[cfg(windows)]
    caption_key: Option<chrome::CaptionKey>,
    last_title: String,
    files: Option<Files>,
    tabs: desktop::Tabs,
    sidebar: sidebar::Sidebar,
    panel: Option<files::Panel>,
    file_failure: Option<&'static str>,
    /// A named background failure survives automatic tab activation.
    file_notice: files::Notices,
    /// An action was refused while file work is pending.
    file_hold: bool,
    save_retry: Option<gpui::Task<()>>,
    file_lifecycle: pell_views::operations::FileLifecycle,
    #[cfg(target_os = "macos")]
    lights: Option<gpui::Pixels>,
    tab_navigation: bool,
    dialog: Option<close::Dialog>,
    // Sample controls leave the tree during confirmation. Keep their focus
    // handles so cancellation can return to the exact invoking control.
    buttons: std::collections::HashMap<ControlId, FocusHandle>,
    press: Option<frame::Press>,
    modal_press: Option<modal::Press>,
    patterns: Option<Box<gallery::patterns::Gallery>>,
    workspace: Option<Box<gallery::workspace::Workspace>>,
    workspace_visible: bool,
    grid_focus: FocusHandle,
    table_gallery: bool,
    rebuild: content::table::Rebuild,
    table: Option<Box<content::table::Scene>>,
    review: Option<Box<gallery::review::Scene>>,
    note_focus: Option<frame::NoteFocus>,
    note_scroll: gpui::ScrollHandle,
    focus: FocusHandle,
    /// Owns the open documents, their file work and any pending close.
    sessions: WindowSessions,
    drafts: Option<Box<Drafts>>,
    editor: editor::Editor,
    scroll: gpui::ScrollHandle,
}

struct Drafts {
    _listener: gpui::Task<()>,
    turn: Option<gpui::Task<()>>,
    timer: Option<gpui::Task<()>>,
    schedule: DraftSchedule,
}

#[derive(Default)]
struct DraftSchedule {
    attempt: Option<pell_views::operations::CloseCheck>,
    pass: Option<DraftPass>,
    requested: bool,
    retry: Option<Instant>,
    capacity: Option<Instant>,
    needs_capacity: bool,
    timer_id: u64,
    due: Option<Instant>,
}

impl DraftSchedule {
    fn request(&mut self, restart: bool) {
        if restart {
            self.pass = None;
        }
        self.requested = true;
    }

    fn observe_edit(&mut self, sessions: &mut WindowSessions) {
        if sessions.take_draft_edit() {
            self.request(false);
        }
    }

    fn observe_close(&mut self, sessions: &WindowSessions) {
        let current = sessions.draft_close_check();
        if self.attempt.is_some() && self.attempt != current {
            self.request(true);
        }
        self.attempt = current;
    }

    // Keep an outstanding capacity deadline across overlapping passes. A
    // stream of unrelated notifications must not postpone it indefinitely.
    fn record(&mut self, wake: Option<DraftWake>, now: Instant) {
        let at = match wake {
            Some(DraftWake::RetryAt(at)) => at,
            Some(DraftWake::Capacity) => {
                self.needs_capacity = true;
                *self.capacity.get_or_insert(now + Duration::from_secs(1))
            }
            Some(DraftWake::Keeper) | None => return,
        };
        self.retry = Some(self.retry.map_or(at, |old| old.min(at)));
    }

    fn fire(&mut self, id: u64, now: Instant) -> bool {
        if self.timer_id != id || self.due.is_none_or(|at| now < at) {
            return false;
        }
        self.due = None;
        if self.capacity.is_some_and(|at| at <= now) {
            self.capacity = None;
        }
        self.request(false);
        true
    }

    fn finish_pass(&mut self) {
        self.pass = None;
        if !self.needs_capacity {
            self.capacity = None;
        }
        self.due = self.retry;
        self.timer_id += 1;
    }

    fn advance(&mut self, sessions: &mut WindowSessions) -> Option<DraftStatus> {
        let pass = self.pass.get_or_insert_with(|| {
            self.requested = false;
            self.retry = None;
            self.needs_capacity = false;
            sessions.draft_pass()
        });
        if let Some(status) = sessions.refresh_draft(pass) {
            self.record(status.wake, Instant::now());
            Some(status)
        } else {
            self.finish_pass();
            None
        }
    }
}

impl Host {
    fn listen_for_drafts(
        &mut self,
        mut signals: launch::DraftSignals,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let listener = cx.spawn_in(window, async move |host, cx| {
            loop {
                signals.receive().await;
                if host
                    .update_in(cx, |host, window, cx| {
                        if host.sessions.is_terminal() {
                            host.drafts = None;
                            return;
                        }
                        if let Some(check) =
                            host.tabs.checking.as_ref().map(|pending| pending.check)
                            && host.checking_close(cx)
                            && host.sessions.draft_close_check() == Some(check)
                        {
                            host.poll_close(check, window, cx);
                        }
                        host.request_drafts(cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        self.drafts = Some(Box::new(Drafts {
            _listener: listener,
            turn: None,
            timer: None,
            schedule: DraftSchedule::default(),
        }));
        cx.observe_self(Host::observe_draft_edit).detach();
        self.restart_drafts(cx);
    }

    // A large edit can miss checkpoint admission without sending a message
    // to the Keeper. Observe revisions independently of its notifications.
    fn observe_draft_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(drafts) = &mut self.drafts {
            drafts.schedule.observe_edit(&mut self.sessions);
            self.schedule_draft_turn(cx);
        }
    }

    fn request_drafts(&mut self, cx: &mut Context<Self>) {
        if let Some(drafts) = &mut self.drafts {
            drafts.schedule.request(false);
            self.schedule_draft_turn(cx);
        }
    }

    fn restart_drafts(&mut self, cx: &mut Context<Self>) {
        if let Some(drafts) = &mut self.drafts {
            self.sessions.take_draft_edit();
            drafts.schedule.request(true);
            drafts.schedule.attempt = self.sessions.draft_close_check();
            self.schedule_draft_turn(cx);
        }
    }

    fn observe_draft_close(&mut self, cx: &mut Context<Self>) {
        if let Some(drafts) = &mut self.drafts {
            drafts.schedule.observe_close(&self.sessions);
            self.schedule_draft_turn(cx);
        }
    }

    fn schedule_draft_turn(&mut self, cx: &mut Context<Self>) {
        if self.sessions.is_terminal() {
            self.drafts = None;
            return;
        }
        let Some(drafts) = &mut self.drafts else {
            return;
        };
        if drafts.turn.is_none() && (drafts.schedule.pass.is_some() || drafts.schedule.requested) {
            drafts.turn = Some(cx.spawn(async move |host, cx| {
                let _ = host.update(cx, |host, cx| host.draft_turn(cx));
            }));
        }
    }

    fn draft_turn(&mut self, cx: &mut Context<Self>) {
        if self.sessions.is_terminal() {
            self.drafts = None;
            return;
        }
        let Some(drafts) = &mut self.drafts else {
            return;
        };
        drafts.turn = None;
        if drafts.schedule.advance(&mut self.sessions).is_none() {
            let id = drafts.schedule.timer_id;
            drafts.timer = drafts.schedule.due.map(|at| {
                let executor = cx.background_executor().clone();
                cx.spawn(async move |host, cx| {
                    while let Some(left) = at.checked_duration_since(Instant::now()) {
                        executor.timer(left.max(Duration::from_millis(1))).await;
                    }
                    let _ = host.update(cx, |host, cx| {
                        if let Some(drafts) = &mut host.drafts
                            && drafts.schedule.fire(id, Instant::now())
                        {
                            drafts.timer = None;
                            host.schedule_draft_turn(cx);
                        }
                    });
                })
            });
        }
        self.schedule_draft_turn(cx);
    }
}

impl Host {
    fn showing_workspace(&self) -> bool {
        self.workspace_visible && !self.showing_pattern()
    }

    fn restore_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = self.patterns.as_mut() {
            g.backdrop.cancel()
        }
        if !window.is_window_active() {
            self.cancel_table_move(cx);
            self.launch_keys.deactivate();
            self.press = None;
            self.modal_press = None;
            self.disarm_tab_filter();
            // An inactive window may not draw, so lost focus cannot end it.
            self.cancel_key_hints(cx);
            self.end_sidebar_drag(cx);
            self.cancel_drag(window, cx);
            if let Some(review) = &mut self.review {
                review.clear_press();
            }
            if let Some(workspace) = &mut self.workspace {
                workspace.interrupt_drag(window, cx);
            }
            return;
        }
        if self.settings_open() {
            if window.focused(cx).is_none_or(|f| !f.is_rendered(window)) {
                let p = self.apply_appearance(window);
                self.sync_settings(p, true, window, cx);
            }
            return;
        }
        if window
            .focused(cx)
            .is_none_or(|handle| !handle.is_rendered(window))
        {
            if self.table_gallery {
                window.focus(&self.grid_focus, cx);
            } else if let Some(first) = self.command_focus() {
                window.focus(first, cx);
            } else if self.window_empty() {
                match self.sidebar_fallback(window, cx) {
                    Some(focus) => window.focus(&focus, cx),
                    None => self.focus_screen(window, cx),
                }
            } else if self.showing_workspace()
                && let Some(workspace) = &self.workspace
            {
                window.focus(workspace.default_focus(), cx);
            } else if let Some(focus) = self.patterns.as_ref().and_then(|g| g.default_focus()) {
                self.modal_press = None;
                window.focus(focus, cx);
            } else if let Some(focus) = self.file_review_focus() {
                let focus = focus.clone();
                self.modal_press = None;
                window.focus(&focus, cx);
            } else if let Some(focus) = self
                .tab_list_fallback(cx)
                .or_else(|| self.overview_fallback(window))
                .or_else(|| self.sidebar_fallback(window, cx))
            {
                window.focus(&focus, cx);
            } else if let Some(panel) = &self.panel {
                window.focus(
                    if self.file_lifecycle.phase().is_busy() {
                        &self.focus
                    } else {
                        &panel.focus
                    },
                    cx,
                );
            } else if let Some(dialog) = &self.dialog {
                window.focus(&dialog.cancel, cx);
            } else if self.style_open() {
                // The Styles stage owns focus while the document controls are unmounted.
            } else if let Some(focus) = window
                .focused(cx)
                .and_then(|focused| self.header_fallback(&focused, window))
            {
                window.focus(&focus, cx);
            } else if self.table_surface().is_some() {
                self.focus_screen(window, cx);
            } else if let Some(Screen::Example(presenter)) = self.sessions.active()
                && presenter.is_editable()
            {
                self.focus_document(&presenter.present(), None, window, cx);
            } else {
                window.focus(&self.focus, cx);
            }
        }
    }
}

fn profile_palette(
    settings: Settings,
    scheme: ColorScheme,
    increased: bool,
    scale: f32,
) -> Palette {
    let scheme = match settings.theme {
        ThemeChoice::FollowSystem => scheme,
        ThemeChoice::Light => ColorScheme::Light,
        ThemeChoice::Dark => ColorScheme::Dark,
    };
    let system = if increased {
        SystemContrast::Increased
    } else if cfg!(target_os = "macos") {
        SystemContrast::Standard
    } else {
        SystemContrast::Unavailable
    };
    use pell_design::appearance::Accent;
    use pell_views::preferences::AccentChoice;
    let accent = match settings.accent {
        AccentChoice::Lagoon => Accent::Lagoon,
        AccentChoice::Ember => Accent::Ember,
        AccentChoice::Rose => Accent::Rose,
        AccentChoice::Fern => Accent::Fern,
        AccentChoice::Nether => Accent::Nether,
    };
    native_palette(scheme, accent, settings.contrast.increased(system), scale)
}

impl Host {
    fn desktop_palette(&self, window: &Window) -> Palette {
        profile_palette(
            self.settings(),
            window_scheme(window),
            pell_platform::increased_contrast(),
            window.scale_factor(),
        )
    }

    fn apply_appearance(&mut self, window: &Window) -> Palette {
        let palette = self.desktop_palette(window);
        self.editor.set_style(palette, self.settings().line_spacing);
        palette
    }
}

#[cfg(test)]
mod desktop_palette_tests {
    use super::*;
    use pell_design::appearance::BorderPolicy;
    use pell_views::preferences::ContrastChoice;

    #[test]
    fn profile_accent_resolves_before_paint_and_resets_to_lagoon() {
        use pell_design::appearance::Accent;
        use pell_views::preferences::AccentChoice;

        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for (choice, accent) in [
                (AccentChoice::Lagoon, Accent::Lagoon),
                (AccentChoice::Ember, Accent::Ember),
                (AccentChoice::Rose, Accent::Rose),
                (AccentChoice::Fern, Accent::Fern),
                (AccentChoice::Nether, Accent::Nether),
                (AccentChoice::default(), Accent::Lagoon),
            ] {
                let settings = Settings {
                    accent: choice,
                    ..Settings::default()
                };
                let p = profile_palette(settings, scheme, false, 2.);
                let expected = Theme {
                    scheme,
                    accent,
                    ..Theme::default()
                };
                assert_eq!(p.theme, expected);
                let colors = expected.palette();
                assert_eq!(p.accent, colors.accent);
                assert_eq!(p.accent_solid, colors.accent_solid);
                assert_eq!(p.selected, colors.selected);
                assert_eq!(p.selection, colors.selection);
                assert_eq!(p.focus, colors.focus);
            }
        }
    }

    #[test]
    fn desktop_hints_follow_changes_of_display_with_a_saved_theme() {
        let settings = Settings {
            theme: ThemeChoice::Light,
            contrast: ContrastChoice::AlwaysOn,
            ..Settings::default()
        };
        for (scheme, scale) in [(ColorScheme::Dark, 1.25), (ColorScheme::Light, 2.)] {
            let palette = profile_palette(settings, scheme, false, scale);
            assert_eq!(palette.theme.scheme, ColorScheme::Light);
            assert_eq!(palette.theme.borders, BorderPolicy::HighContrast);
            assert_eq!(palette.scale_factor, scale);

            let automatic = profile_palette(Settings::default(), scheme, false, scale);
            assert_eq!(automatic.theme.scheme, scheme);
            assert_eq!(automatic.scale_factor, scale);
        }
    }

    #[test]
    fn overrides_follow_live_system_requests_without_changing_the_profile() {
        let mut settings = Settings {
            theme: ThemeChoice::Dark,
            ..Settings::default()
        };
        for increased in [false, true, false] {
            let p = profile_palette(settings, ColorScheme::Light, increased, 2.);
            assert_eq!(p.theme.scheme, ColorScheme::Dark);
            assert_eq!(p.theme.borders == BorderPolicy::HighContrast, increased);
            assert_eq!(p.scale_factor, 2.);
        }
        settings.contrast = ContrastChoice::AlwaysOn;
        settings.theme = ThemeChoice::FollowSystem;
        let p = profile_palette(settings, ColorScheme::Light, false, 1.);
        assert_eq!(p.theme.scheme, ColorScheme::Light);
        assert_eq!(p.theme.borders, BorderPolicy::HighContrast);
    }
}

fn window_scheme(window: &Window) -> ColorScheme {
    use gpui::WindowAppearance::*;
    match window.appearance() {
        Light | VibrantLight => ColorScheme::Light,
        Dark | VibrantDark => ColorScheme::Dark,
    }
}

fn window_palette(window: &Window) -> Palette {
    native_palette(
        window_scheme(window),
        Default::default(),
        pell_platform::increased_contrast(),
        window.scale_factor(),
    )
}

/// What the system asks for: its colors, stronger borders and scale.
fn native_palette(
    scheme: ColorScheme,
    accent: pell_design::appearance::Accent,
    increased_contrast: bool,
    scale_factor: f32,
) -> Palette {
    let borders = if increased_contrast {
        BorderPolicy::HighContrast
    } else {
        BorderPolicy::default()
    };
    Palette {
        scale_factor,
        ..Palette::new(Theme {
            scheme,
            accent,
            borders,
            ..Theme::default()
        })
    }
}

#[test]
fn increased_contrast_strengthens_every_window_border_and_nothing_else() {
    use pell_design::appearance::{BorderRole, SurfaceRole};
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let standard = native_palette(scheme, Default::default(), false, 2.);
        let strong = native_palette(scheme, Default::default(), true, 2.);
        assert_eq!(standard.theme, Palette::for_scheme(scheme).theme);
        assert_eq!(strong.scale_factor, 2.);
        assert_eq!((strong.ink, strong.paper), (standard.ink, standard.paper));
        for role in [
            BorderRole::Surface,
            BorderRole::Control,
            BorderRole::Field,
            BorderRole::Overlay,
            BorderRole::Entity,
            BorderRole::Divider,
        ] {
            let border = strong.theme.border(role).expect("high contrast border");
            assert_eq!((border.color.rgb, border.color.alpha), (strong.ink, 1.));
        }
        for role in [SurfaceRole::Island, SurfaceRole::Space, SurfaceRole::Menu] {
            assert_ne!(
                surfaces::recipe(strong, role).border,
                surfaces::recipe(standard, role).border
            );
        }
        // Keyboard focus still stands apart from a border at rest.
        assert_ne!(strong.theme.focus_ring().stroke.color.rgb, strong.ink);
    }
}

fn effective_palette(native: Palette, view: &Presentation) -> Palette {
    if let Content::Gallery { appearance, .. } = &view.content {
        Palette {
            scale_factor: native.scale_factor,
            ..Palette::new(gallery::appearance::theme(appearance.profile))
        }
    } else {
        native
    }
}

#[test]
fn effective_gallery_palette_keeps_the_native_window_scale() {
    let native = Palette {
        scale_factor: 4.,
        ..Palette::for_scheme(ColorScheme::Dark)
    };
    let view = Presenter::gallery(Default::default()).present();
    let effective = effective_palette(native, &view);
    assert_eq!(effective.theme.scheme, ColorScheme::Light);
    assert_eq!(effective.scale_factor, 4.);
}

fn content_layer(id: impl Into<gpui::ElementId>, p: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .size_full()
        .text_color(rgb(p.ink))
        .text_size(px(pell_design::BODY_SIZE))
}

fn application(id: impl Into<gpui::ElementId>, p: Palette) -> Stateful<Div> {
    content_layer(id, p).role(Role::Application)
}

fn island(p: Palette) -> Div {
    surfaces::Layer::default().island(p)
}

fn heading(title: &'static str) -> Stateful<Div> {
    div()
        .id("heading")
        .role(Role::Heading)
        .aria_level(1)
        .aria_label(title)
        .child(title)
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(windows)]
        pell_platform::clear_session_reason(window, || self.session_end_reason(cx).is_none());
        self.local.reset();
        self.islands = Default::default();
        self.settle_sidebar(window, cx);
        #[cfg(not(windows))]
        {
            self.caption = pell_platform::caption(window);
        }
        #[cfg(target_os = "macos")]
        if !window.is_fullscreen() {
            let position = chrome::Chrome::traffic_light_position(window.viewport_size().width);
            if self.lights != Some(position.x) {
                self.lights = Some(position.x);
                window.set_traffic_light_position(position);
            }
        }
        let workspace_gallery = self.showing_workspace();
        let (body, p, workspace_decision) = if self.settings_open() {
            #[cfg(target_os = "macos")]
            self.tabs.record_move(None);
            let p = self.apply_appearance(window);
            let (layer, backdrop) = self.settings_layers(p, window, cx);
            (backdrop, p, Some(layer))
        } else if workspace_gallery {
            let p = self.workspace_palette(window_palette(window));
            let (body, decision) = self.gallery_workspace(p, window, cx);
            (body, p, decision)
        } else if self.workspace_visible && self.showing_pattern() {
            let p = self.workspace_palette(window_palette(window));
            let body = self.gallery_pattern(p, window, cx);
            (body, p, None)
        } else {
            let (body, p) = self.content(window, cx);
            (body, p, None)
        };
        let review = self.save_review(p, window, cx);
        #[cfg(target_os = "macos")]
        {
            let busy = self.leave_actions_locked();
            if let Some(dialog) = &mut self.dialog {
                if review.is_some() || busy {
                    dialog.speech.retire();
                } else if dialog.speech.needs_active_paint(window.is_window_active()) {
                    dialog.speech.defer(window, cx);
                }
            }
        }
        let (interactive, backdrop) = if let Some(review) = review {
            (review, Some(body))
        } else if let Some(dialog) = &self.dialog {
            (self.confirm_close(p, dialog, window, cx), Some(body))
        } else if let Some(decision) = workspace_decision {
            // Keep the passive workspace below the native caption masks.
            (decision, Some(body))
        } else if self.showing_gallery_panel() {
            (self.gallery_panel(p, window, cx), Some(body))
        } else if self.showing_pattern() {
            (
                body.absolute().inset_0(),
                Some(div().id("pattern-backdrop").size_full()),
            )
        } else {
            (body, None)
        };
        // A table rebuild can mount a new field during this paint.
        self.pause_cell_if_needed(cx);
        let content = pointer_focus(interactive, cx)
            .child(desktop::check_pointer_activity(cx))
            .capture_key_down(cx.listener(|host, event: &gpui::KeyDownEvent, window, cx| {
                if host.session_pause.blocks_input() {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if host.check_key_activity(event, window, cx) {
                    return;
                }
                host.settings_key(event, window, cx);
                if let Some(request) = &mut host.opening {
                    request.key_down();
                }
                if host.sidebar.holds_file_key(&event.keystroke.key)
                    || host.launch_keys.suppress(host.opening.is_some(), event)
                {
                    // X11 checks propagation before forwarding key_char to
                    // the text handler, independently of the default action.
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|host, event: &gpui::KeyUpEvent, window, cx| {
                host.launch_keys.release(&event.keystroke.key);
                host.tree_key_up(event, window, cx);
            }))
            // Native caption presses fall outside the client hitbox.
            .on_mouse_down_out(cx.listener(clear_focus_cues))
            .on_key_down(cx.listener(|host, event: &gpui::KeyDownEvent, window, cx| {
                if host.settings_open() {
                    return;
                }
                let key = &event.keystroke;
                // Let the focused button arm first. On Windows, propagating
                // Space to TranslateMessage can queue a character behind the
                // release that restores the editor.
                #[cfg(windows)]
                if is_button_space(key)
                    && ((host.panel.is_some() && !host.tab_filter_focused(window, cx))
                        || (host.showing_workspace()
                            && host
                                .workspace
                                .as_ref()
                                .is_some_and(|scene| scene.has_control_focus(window)))
                        || host.dialog.is_some()
                        || (host.showing_pattern() && !host.pattern_field_focused(window))
                        || host
                            .buttons
                            .values()
                            .any(|button| button.is_focused(window))
                        || host.tab_focused(window)
                        || host.tab_row_focused(window))
                {
                    cx.stop_propagation();
                    return;
                }
                if host.hold_popup_key(event, window, cx) {
                    return;
                }
                if host.workspace.is_none()
                    && host.review.is_none()
                    && !host.table_gallery
                    && host.patterns.is_none()
                    && host.new_shortcut(event, window, cx)
                {
                    return;
                }
                if !is_traversal(key) {
                    return;
                }
                host.leave_pattern_field(window, cx);
                host.modal_press = None;
                if let Some(review) = &mut host.review {
                    review.leave_input(window, cx);
                    review.clear_press();
                }
                if host.showing_workspace()
                    && let Some(scene) = &mut host.workspace
                {
                    scene.clear_press();
                }
                host.tab_navigation = true;
                let reverse = key.modifiers.shift;
                if !(host.showing_workspace()
                    && host
                        .workspace
                        .as_ref()
                        .is_some_and(|scene| scene.traverse_overflow(reverse, window, cx)))
                {
                    host.change_focus(window, cx, |window, cx| {
                        if reverse {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                    });
                }
                cx.notify();
                cx.stop_propagation();
            }));
        #[cfg(windows)]
        self.sync_caption(window, cx);
        let frame = |body| {
            chrome::window(
                body,
                window,
                self.caption,
                self.islands,
                self.chrome(window),
                p,
                workspace_gallery,
            )
        };
        let root = if let Some(backdrop) = backdrop {
            // Put the decision above the caption paint. The full-client
            // overlay is nonblocking outside its own controls.
            frame(backdrop).child(content)
        } else {
            frame(content)
        };
        // One background below both the live document and passive modal content.
        let capabilities = self
            .materials
            .as_ref()
            .map(|m| m.capabilities())
            .unwrap_or_default();
        surfaces::paint(
            self.local.finish(root),
            surfaces::window_recipe(p, capabilities),
        )
    }
}

impl Host {
    fn content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> (Stateful<Div>, Palette) {
        let p = self.apply_appearance(window);
        self.prepare_table(window, cx);
        if self.table_gallery {
            return (self.gallery_table(p, window, cx), p);
        }
        if self.review.is_some() {
            return (self.gallery_review(p, window, cx), p);
        }
        if self.files.is_some() {
            if let Some(stage) = self.style_stage(p, window, cx) {
                return (stage, p);
            }
            self.clear_style_grid();
        }
        let Some((body, p, controls)) = self.screen_content(p, window, cx) else {
            let body = self.empty_window(p, window, cx);
            let body = self.sidebar_backdrop(body, cx);
            let body = self.empty_files(body, p, window, cx);
            // More draws its open menu too, which goes in front of Files.
            let body = if self.tabs.menu.is_some() {
                let body = self.sidebar_layer(body, p, window, cx);
                self.empty_more(body, p, window, cx)
            } else {
                let body = self.empty_more(body, p, window, cx);
                self.sidebar_layer(body, p, window, cx)
            };
            return (body, p);
        };
        // Decisions keep the header, and with it the title.
        let body = if self.files.is_some() {
            let body = self.sidebar_backdrop(body, cx);
            self.desktop_header(body, p, controls, window, cx)
        } else {
            let chrome = self.chrome(window);
            let place =
                |control: gpui::AnyElement| island(p).absolute().top(px(frame::TOP)).child(control);
            body.children(controls.file.map(|file| place(file).right(chrome.trailing)))
                .children(
                    controls
                        .plus
                        .map(|plus| place(plus).left(chrome.new_left())),
                )
        };
        let body = self.sidebar_layer(body, p, window, cx);
        if self.tabs.menu.is_some() {
            self.follow_commands(window, cx);
            return (self.desktop_menu(body, p, window, cx), p);
        }
        if let Some(panel) = &self.panel
            && self.dialog.is_none()
            && self.file_lifecycle.review().is_none()
        {
            let overlay = self.file_panel(p, panel, window, cx);
            (
                body.child(overlay)
                    .capture_key_down(cx.listener(Host::panel_key)),
                p,
            )
        } else {
            (body, p)
        }
    }

    fn screen_content(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Stateful<Div>, Palette, HeaderControls)> {
        let presenter = match self.sessions.active()? {
            Screen::Example(presenter) => presenter,
            Screen::Inspection(session) => {
                let chrome = self.chrome(window);
                let identity = session.file_details().map(|details| details.identity);
                let view = session.present();
                self.islands.new_note = true;
                self.islands.identity = chrome.show_identity && identity.is_some();
                let title = identity
                    .as_ref()
                    .map_or(view.title, |file| file.title.as_str());
                if self.last_title != title {
                    window.set_window_title(title);
                    self.last_title = title.to_owned();
                }
                // Keep focus targets alive for a canceled Open. Action elements
                // are rekeyed separately to retire presses on stale pages.
                for id in std::iter::once(inspection::LISTING).chain(
                    view.navigation
                        .iter()
                        .chain(view.edit_copy.as_ref().map(|(item, _)| item))
                        .filter(|item| item.activation.is_some())
                        .map(|item| item.id),
                ) {
                    self.buttons
                        .entry(id)
                        .or_insert_with(|| cx.focus_handle().tab_stop(true));
                }
                let page = session.page_id();
                let new = session.new_note();
                let root = if let Some(grid) =
                    self.table_surface().and_then(|key| session.table(key.open))
                {
                    let status = pell_views::presentation::table_tools::status(&grid);
                    let pane = self.document_pane(window);
                    let heading = view.reason.map_or_else(
                        || view.title.to_owned(),
                        |reason| format!("{} · {reason}", view.title),
                    );
                    let (lower, notice) = frame::status::inspection_status(
                        window,
                        p,
                        pane.width(),
                        heading,
                        (view.status, Some(status)),
                        view.failed,
                        content::table::tools::bar_width(pane.width()),
                    );
                    let mut top = frame::notices_top(chrome.depth);
                    let notices = self.file_notices(
                        p,
                        pane.width(),
                        chrome.depth,
                        self.background_file_feedback(),
                        window,
                        |bottom| top = bottom + px(frame::CLEAR),
                    );
                    let root = application("inspection-window", p).aria_label(view.title);
                    let body = self.desktop_grid(p, top, lower, window, cx);
                    let controls = (!self.sheet_open())
                        .then(|| viewport::in_pane(pane).child(notice).children(notices));
                    content::mount(root, pane, body, controls)
                } else {
                    self.inspection(p, view, session, window, cx)
                };
                let generation = self.file_lifecycle.generation();
                let menu = new.activation.filter(|_| {
                    self.files.is_some() && !self.menu_open() && !self.file_in_flight()
                });
                let plus = div()
                    .id(inspection::action_id("inspection-new", page, generation))
                    .flex_none()
                    .child(self.new_button(p, new, window, cx));
                let file = identity.filter(|_| chrome.show_identity).map(|file| {
                    div()
                        .id(inspection::action_id("inspection-file", page, generation))
                        .flex_none()
                        .child(self.file_button(p, file, menu, chrome, cx))
                        .into_any_element()
                });
                let controls = HeaderControls {
                    plus: Some(plus.into_any_element()),
                    file,
                };
                return Some((root, p, controls));
            }
        };
        let title = presenter
            .file_identity()
            .map_or_else(|| presenter.title().to_owned(), |i| i.title);
        if self.last_title != title {
            window.set_window_title(&title);
            self.last_title = title;
        }
        let view = presenter.present();
        let p = effective_palette(p, &view);
        if matches!(view.content, Content::Gallery { .. }) {
            let body = self.gallery_controls(p, view, window, cx);
            return Some((body, p, HeaderControls::default()));
        }
        let (body, new, file) = self.document_frame(p, view, window, cx);
        let plus = new.map(|new| self.new_button(p, new, window, cx).into_any_element());
        Some((body, p, HeaderControls { plus, file }))
    }
}

impl Host {
    fn activate(
        &mut self,
        id: ControlId,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(intent) = self.session_pause.admit(intent) else {
            return;
        };
        self.cancel_check(cx);
        if self.dialog.is_some() || self.control_blocked(intent) || self.showing_pattern() {
            return;
        }
        if self.commit_table_input(window, cx) {
            return;
        }
        if intent.is_new() {
            if self.files.is_some() {
                self.open_menu(id, intent, window, cx);
            } else {
                self.request_new(intent, window, cx);
            }
            return;
        }
        if intent.is_inspection() {
            let Some(Screen::Inspection(session)) = self.sessions.active_mut() else {
                return;
            };
            if let Some(presenter) = session.promote(intent) {
                if self.files.is_none() {
                    pell_platform::guard_close(window, cx, Host::request_close);
                }
                self.last_title = presenter.title().into();
                window.set_window_title(&self.last_title);
                // The copy has no disk identity. Retire work for the inspection.
                self.sessions.replace_active(Screen::Example(presenter));
                self.restart_drafts(cx);
                self.focus_editor(window, cx);
            } else if inspection::navigate(session, intent) {
                // Both navigation buttons are unavailable while the page loads.
                window.focus(&self.buttons[&inspection::LISTING], cx);
                self.schedule_read(cx);
            }
            cx.notify();
            return;
        }
        self.end_input(window, cx);
        if let Some(Screen::Example(presenter)) = self.sessions.active_mut() {
            let before = presenter.source_capture();
            presenter.activate(intent);
            if !presenter.is_editable() {
                cx.notify();
                return;
            }
            let after = presenter.source_capture();
            if let (Some(before), Some(after)) = (&before, &after) {
                self.editor.reveal_change(before, after);
            }
            if before.is_none() && after.is_some() {
                self.editor.reveal();
            }
            let view = presenter.present();
            self.focus_document(&view, Some(id), window, cx);
        }
        cx.notify();
    }

    fn button_focus(&mut self, id: ControlId, cx: &Context<Self>) -> &FocusHandle {
        self.buttons
            .entry(id)
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
    }

    fn tracked_button(
        &mut self,
        p: Palette,
        mut item: Control,
        shown: Face,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let blocked = match item.activation {
            Some(intent) => self.control_blocked(intent),
            None => self.modal_open(),
        };
        if blocked {
            let enabled = item.activation.take().is_some();
            if let Some(tool) = item.tool.filter(|_| shown == Face::Icon) {
                let face = button(false, cx, p, item.id, item.label, ButtonKind::Disabled);
                return icon::decorate(tool.icon(), face, p, item.label, enabled);
            }
        }
        let id = item.id;
        let activation = item.activation;
        let kind = controls::control_kind(&item, shown);
        let tab_navigation = self.tab_navigation;
        // The contour-free checkbox row keeps its edge cue clear of the glyph.
        let edge_focus = kind == ButtonKind::Checkbox;
        control_face(tab_navigation && edge_focus, p, item, shown, cx).when_some(
            activation,
            |button, intent| {
                let focus = self.button_focus(id, cx);
                let button =
                    controls::keyboard_cue(button, tab_navigation && !edge_focus, p, kind, focus);
                if intent.is_document() {
                    frame::AccessibleFocus::Button(intent).track(button, focus, cx)
                } else {
                    button.track_focus(focus)
                }
            },
        )
    }
}
