//! Window ownership of desktop preferences, independent of the dialog lifetime.
use crate::{
    Host, Palette, Screen, content, frame,
    settings::{Appearance, Event, SettingsPanel, Snapshot},
};
use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, KeyDownEvent, Stateful, Window, div, prelude::*,
};
use pell_views::preferences::{
    Access, ProfileIssue, Settings, SystemContrast,
    storage::{ChangeError, ReadError, StoredSettings},
};

/// Blocking desktop operations. Only the background executor calls these.
#[derive(Clone, Copy)]
pub struct DesktopProfile {
    pub read: fn() -> Result<StoredSettings, ReadError>,
    pub change: fn(&StoredSettings, Settings) -> Result<StoredSettings, ChangeError>,
}

/// The window's settings. At most one job is outstanding. Its result is the
/// only thing that settles `work`, `issue` and a held window close.
#[derive(Default)]
pub(super) struct Profile {
    io: Option<DesktopProfile>,
    /// The last file delivered. A failed read or change leaves it alone.
    stored: Option<StoredSettings>,
    revision: u64,
    work: Option<Work>,
    /// Why editing waits for a reload. Always empty while a job runs.
    issue: Option<ProfileIssue>,
    /// The window was asked to close during a change.
    close: bool,
    /// A failure that no open Settings dialog could show.
    notice: Option<ProfileIssue>,
    dialog: Option<Dialog>,
}

struct Dialog {
    panel: Entity<SettingsPanel>,
    previous: Option<FocusHandle>,
    appearance: Appearance,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Startup,
    Reload,
    Change,
}

enum Job {
    Startup,
    Reload,
    Change(StoredSettings, Settings),
}

impl Job {
    fn work(&self) -> Work {
        match self {
            Self::Startup => Work::Startup,
            Self::Reload => Work::Reload,
            Self::Change(..) => Work::Change,
        }
    }
}

/// The Settings dialog as the person sees it. It stays mounted while it fades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Open,
    Leaving,
    Gone,
}

/// Where a request to close the window goes.
#[derive(Debug, PartialEq, Eq)]
enum Close {
    /// Only close the dialog.
    Dialog,
    /// Wait for the change that is still being saved.
    Hold,
    /// Unmount the fading dialog now, then close the window.
    Retire,
    Window,
}

/// What the window does after a job settles.
#[derive(Debug, PartialEq, Eq)]
enum Settled {
    Stay,
    /// Resume the held close through the normal checks.
    Close,
}

impl Profile {
    pub(super) fn writing(&self) -> bool {
        self.work == Some(Work::Change)
    }

    fn snapshot(&self) -> Snapshot {
        let editable = self.stored.is_some() && self.work.is_none() && self.issue.is_none();
        Snapshot {
            values: self
                .stored
                .as_ref()
                .map(StoredSettings::settings)
                .unwrap_or_default(),
            access: if editable {
                Access::Editable
            } else {
                Access::ReadOnly
            },
            revision: self.revision,
            issue: self.issue,
            pending: self.work.is_some(),
        }
    }

    fn proposal(&self, revision: u64, values: Settings) -> Option<Job> {
        if self.revision != revision || self.snapshot().access != Access::Editable {
            return None;
        }
        let stored = self.stored.as_ref()?;
        if !cfg!(target_os = "macos") && stored.settings().transparency != values.transparency {
            return None;
        }
        Some(Job::Change(stored.clone(), values))
    }

    /// Every settled issue can be read again, including a protected file.
    fn reload(&self, revision: u64) -> Option<Job> {
        (self.revision == revision && self.work.is_none() && self.issue.is_some())
            .then_some(Job::Reload)
    }

    /// What a failed read means depends on whether values were ever delivered.
    fn unread(&self) -> ProfileIssue {
        if self.stored.is_some() {
            ProfileIssue::Retained
        } else {
            ProfileIssue::Startup
        }
    }

    /// Admit one job and return the revision that its result must match.
    fn begin(&mut self, work: Work) -> Option<u64> {
        if self.work.is_some() {
            return None;
        }
        self.work = Some(work);
        self.issue = None;
        Some(self.revision)
    }

    fn finish(
        &mut self,
        revision: u64,
        result: Result<StoredSettings, ProfileIssue>,
        shown: Shown,
    ) -> Option<Settled> {
        if revision != self.revision {
            return None;
        }
        let work = self.work.take()?;
        self.revision += 1;
        let close = std::mem::take(&mut self.close);
        match result {
            Ok(stored) => {
                self.issue = stored.refusal().map(|_| ProfileIssue::Protected);
                self.stored = Some(stored);
                Some(if close { Settled::Close } else { Settled::Stay })
            }
            Err(issue) => {
                self.issue = Some(issue);
                // Nobody asked for the first read. Settings explains it there.
                if shown != Shown::Open && work != Work::Startup {
                    self.notice = Some(issue);
                }
                Some(Settled::Stay)
            }
        }
    }

    fn close_for(&mut self, shown: Shown, origin: pell_platform::CloseOrigin) -> Close {
        let held = self.close;
        let result = self.request_close(shown);
        if origin == pell_platform::CloseOrigin::Quit {
            // A quit cannot leave its own hold or cancel a previous window close.
            self.close = held;
        }
        result
    }

    /// Only a write is worth waiting for. Repeated requests stay one close.
    fn request_close(&mut self, shown: Shown) -> Close {
        if shown == Shown::Open {
            return Close::Dialog;
        }
        if self.work == Some(Work::Change) {
            self.close = true;
            return Close::Hold;
        }
        match shown {
            Shown::Leaving => Close::Retire,
            _ => Close::Window,
        }
    }

    /// Opening Settings shows the issue there and replaces a held close.
    fn visit(&mut self) {
        self.close = false;
        self.notice = None;
    }
}

impl Host {
    pub(super) fn settings(&self) -> Settings {
        self.profile.snapshot().values
    }

    pub(super) fn start_profile(
        &mut self,
        io: DesktopProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.profile.io = Some(io);
        self.profile_job(Job::Startup, window, cx);
    }

    fn profile_job(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        let Some(io) = self.profile.io else { return };
        let unread = self.profile.unread();
        let Some(revision) = self.profile.begin(job.work()) else {
            return;
        };
        let task = cx.background_spawn(async move {
            match job {
                Job::Startup | Job::Reload => (io.read)().map_err(|_| unread),
                Job::Change(stored, values) => {
                    (io.change)(&stored, values).map_err(|e| ProfileIssue::change(&e))
                }
            }
        });
        cx.spawn_in(window, async move |host, cx| {
            let result = task.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let old = host.settings();
                let shown = host.settings_shown(cx);
                let Some(settled) = host.profile.finish(revision, result, shown) else {
                    return;
                };
                let settings = host.settings();
                let forced = settings.contrast.increased(SystemContrast::Unavailable);
                if let Some(materials) = &host.materials {
                    materials.set_force_opaque(settings.transparency.solid(false, forced), window);
                }
                let p = host.apply_appearance(window);
                if old.folders_first != settings.folders_first {
                    host.apply_folder_order(settings.folders_first, window, cx);
                }
                host.sync_settings(p, true, window, cx);
                cx.notify();
                if settled == Settled::Close {
                    host.close_window(window, cx);
                }
            });
        })
        .detach();
    }

    fn appearance(&self, p: Palette, window: &Window, cx: &Context<Self>) -> Appearance {
        Appearance {
            palette: p,
            caption: crate::chrome::panel_caption(self.caption),
            increased_contrast: p.theme.borders == crate::BorderPolicy::HighContrast,
            reduced_motion: cx.reduce_motion() || pell_platform::reduced_motion(),
            reduced_transparency: !self
                .materials
                .as_ref()
                .is_some_and(|m| m.capabilities().window_blur),
            touch: window.last_input_was_touch()
                || pell_platform::primary_pointer(window) == pell_platform::PrimaryPointer::Coarse,
        }
    }

    pub(super) fn sync_settings(
        &mut self,
        p: Palette,
        force: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let next = self.appearance(p, window, cx);
        let state = self.profile.snapshot();
        if let Some(dialog) = &mut self.profile.dialog {
            let old = dialog.appearance;
            if force
                || old.palette.theme != next.palette.theme
                || old.palette.scale_factor != next.palette.scale_factor
                || old.reduced_motion != next.reduced_motion
                || old.reduced_transparency != next.reduced_transparency
                || old.caption != next.caption
                || old.touch != next.touch
            {
                dialog.appearance = next;
                dialog
                    .panel
                    .update(cx, |panel, cx| panel.replace(state, next, cx));
            }
        }
    }

    pub(super) fn settings_open(&self) -> bool {
        self.profile.dialog.is_some()
    }

    fn settings_shown(&self, cx: &gpui::App) -> Shown {
        match &self.profile.dialog {
            Some(dialog) if dialog.panel.read(cx).closing() => Shown::Leaving,
            Some(_) => Shown::Open,
            None => Shown::Gone,
        }
    }

    /// A failed job that Settings was no longer open to show.
    pub(super) fn settings_notice(&self) -> Option<&'static str> {
        self.profile.notice.map(ProfileIssue::notice)
    }

    pub(super) fn clear_settings_notice(&mut self) {
        self.profile.notice = None;
    }

    // Menu composition runs after mounting the panel but before assigning
    // its rows. Only activation needs to check which menu owns focus.
    pub(super) fn settings_available(&self) -> bool {
        self.files.is_some()
            && !self.style_open()
            && !self.settings_open()
            && !self.sidebar_menu_open()
            && self.dialog.is_none()
            && self.file_lifecycle.decision().is_none()
            && self.file_lifecycle.review().is_none()
            && self.opening.is_none()
            && !self.table_holds_focus()
            && !self.sidebar_picking()
    }

    pub(super) fn settings_allowed(&self) -> bool {
        self.settings_available()
            && self.pending_commands().settings().is_some()
            && ((self.panel.is_none() && self.tabs.menu.is_none())
                || self.command_focus().is_some())
    }

    pub(super) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_allowed() || !window.is_window_active() {
            return;
        }
        self.profile.visit();
        let previous = if self.command_focus().is_some() {
            self.leave_settings_menu(window, cx)
        } else {
            window.focused(cx)
        };
        self.press = None;
        self.modal_press = None;
        self.cancel_key_hints(cx);
        self.cancel_drag(window, cx);
        self.end_sidebar_drag(cx);
        self.sessions.yield_focus();
        self.end_input(window, cx);
        self.retire_sidebar_input(window, cx);
        let p = self.apply_appearance(window);
        let appearance = self.appearance(p, window, cx);
        let state = self.profile.snapshot();
        let panel = cx.new(|cx| SettingsPanel::new(state, appearance, window, cx));
        cx.subscribe_in(&panel, window, Self::settings_event)
            .detach();
        self.profile.dialog = Some(Dialog {
            panel,
            previous,
            appearance,
        });
        self.focus_control(&self.focus, window, cx);
        cx.notify();
    }

    fn settings_event(
        &mut self,
        entity: &Entity<SettingsPanel>,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .profile
            .dialog
            .as_ref()
            .is_some_and(|d| d.panel == *entity)
        {
            return;
        }
        let job = match *event {
            Event::Dismiss => {
                self.retire_settings(window, cx);
                return;
            }
            Event::Reload { revision } => self.profile.reload(revision),
            Event::Propose { revision, values } => self
                .session_pause
                .admit(values)
                .and_then(|values| self.profile.proposal(revision, values)),
        };
        if let Some(job) = job {
            self.profile_job(job, window, cx);
        } else {
            // The panel already waits for an answer. Return the current state.
            let p = self.apply_appearance(window);
            self.sync_settings(p, true, window, cx);
        }
    }

    fn retire_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let previous = self.profile.dialog.take().and_then(|d| d.previous);
        self.modal_press = None;
        self.press = None;
        if let Some(handle) = previous {
            self.focus_control(&handle, window, cx);
        } else {
            self.focus_screen(window, cx);
        }
        cx.notify();
    }

    /// Distinguish a dismissed panel from a write that would hold the close.
    pub(super) fn dismiss_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        origin: pell_platform::CloseOrigin,
    ) -> Option<pell_platform::CloseProgress<pell_views::operations::CloseCheck>> {
        let shown = self.settings_shown(cx);
        match self.profile.close_for(shown, origin) {
            Close::Dialog => {
                if let Some(dialog) = &self.profile.dialog {
                    dialog
                        .panel
                        .update(cx, |panel, cx| panel.dismiss(window, cx));
                }
                Some(pell_platform::CloseProgress::Dismissed)
            }
            Close::Hold => Some(pell_platform::CloseProgress::Stopped),
            Close::Retire => {
                self.retire_settings(window, cx);
                None
            }
            Close::Window => None,
        }
    }

    pub(super) fn settings_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.files.is_some() && shortcut(&e.keystroke) {
            window.prevent_default();
            cx.stop_propagation();
            if !e.is_held {
                self.open_settings(window, cx);
            }
        }
    }

    /// The focused dialog is the only mounted command surface. Keep reader
    /// content behind it without registering a second editor or tab stops.
    pub(super) fn settings_layers(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, Stateful<Div>) {
        self.sync_settings(p, false, window, cx);
        let panel = self
            .profile
            .dialog
            .as_ref()
            .expect("open settings")
            .panel
            .clone();
        let layer = crate::application("settings-owner", p)
            .absolute()
            .inset_0()
            .track_focus(&self.focus)
            .child(panel.clone());
        let root = crate::content_layer("settings-backdrop", p);
        let pane = self.document_pane(window);
        let backdrop = if self.table_surface().is_some() {
            if p.theme
                .local_surface(pell_design::appearance::SurfaceRole::Dialog)
                .is_some()
                && let Some(materials) = &self.materials
            {
                self.local.enable(materials, cx);
            }
            let top = frame::notices_top(self.chrome(window).depth);
            let files = content::table::tools::FileAvailability {
                save: false,
                save_as: false,
            };
            root.pt(top).children(
                self.table_pane(p, top, None, files, window, cx)
                    .map(|(body, _)| body),
            )
        } else {
            match self.sessions.active() {
                Some(Screen::Example(presenter)) => {
                    let body = presenter
                        .source_input()
                        .map(|input| {
                            if p.theme
                                .local_surface(pell_design::appearance::SurfaceRole::Dialog)
                                .is_some()
                                && let Some(materials) = &self.materials
                            {
                                self.local.enable(materials, cx);
                            }
                            self.editor.paint_only(
                                input,
                                self.editor.insets,
                                None,
                                self.local.layer.clone(),
                            )
                        })
                        .unwrap_or_else(div);
                    content::mount(root, pane, body, None)
                }
                Some(Screen::Inspection(session)) => {
                    let view = session.present();
                    let listing = self.prepare_listing(session, &view, window);
                    let insets = content::listing_insets(self.chrome(window).depth, 0.);
                    content::mount(
                        root,
                        pane,
                        self.listing(p, listing, insets, window, cx),
                        None,
                    )
                }
                _ => root,
            }
        };
        panel.update(cx, |panel, _| panel.layer = self.local.layer.above());
        let backdrop = self
            .sidebar_layer(backdrop, p, window, cx)
            .child(div().absolute().inset_0().occlude())
            .role(gpui::Role::Group)
            .a11y_synthetic_children(|b| b.parent_node().set_hidden());
        (layer, backdrop)
    }
}

fn shortcut(key: &gpui::Keystroke) -> bool {
    let m = key.modifiers;
    let primary = if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    };
    primary && !m.alt && !m.shift && key.key == ","
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::preferences::{ThemeChoice, storage};

    #[test]
    fn only_primary_comma_opens_settings() {
        let mut key = gpui::Keystroke::parse(",").expect("comma");
        assert!(!shortcut(&key));
        key.modifiers.platform = cfg!(target_os = "macos");
        key.modifiers.control = !cfg!(target_os = "macos");
        assert!(shortcut(&key));
        key.modifiers.shift = true;
        assert!(!shortcut(&key));
        key.modifiers.shift = false;
        key.modifiers.alt = true;
        assert!(!shortcut(&key));
    }

    /// A disposable settings file. Reads and changes are the real ones.
    struct Disk(std::path::PathBuf);

    impl Disk {
        fn new(name: &str, text: &str) -> Self {
            let root = std::env::temp_dir()
                .canonicalize()
                .expect("temporary folder")
                .join(format!("pell-profile-{name}-{}", std::process::id()));
            std::fs::create_dir(&root).expect("test folder");
            let disk = Self(root);
            disk.write(text);
            disk
        }

        fn path(&self) -> std::path::PathBuf {
            self.0.join("settings.toml")
        }

        fn write(&self, text: &str) {
            std::fs::write(self.path(), text).expect("settings file");
        }

        fn text(&self) -> String {
            std::fs::read_to_string(self.path()).expect("settings file")
        }

        fn read(&self) -> StoredSettings {
            storage::read(&self.path()).expect("valid settings")
        }

        fn profile(&self) -> Profile {
            let mut profile = Profile::default();
            let revision = profile.begin(Work::Startup).expect("first job");
            let settled = profile.finish(revision, Ok(self.read()), Shown::Gone);
            assert_eq!(settled, Some(Settled::Stay));
            profile
        }

        /// Run a job the way the worker does and return its result undelivered.
        fn run(
            &self,
            profile: &mut Profile,
            job: Job,
        ) -> (u64, Result<StoredSettings, ProfileIssue>) {
            let unread = profile.unread();
            let revision = profile.begin(job.work()).expect("idle profile");
            let result = match job {
                Job::Startup | Job::Reload => storage::read(&self.path()).map_err(|_| unread),
                Job::Change(stored, values) => {
                    storage::change(&stored, values).map_err(|e| ProfileIssue::change(&e))
                }
            };
            (revision, result)
        }
    }

    impl Drop for Disk {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const DARK: &str = "version = 1\ntheme = \"dark\"\n";

    fn light() -> Settings {
        Settings {
            theme: ThemeChoice::Light,
            ..Settings::default()
        }
    }

    fn change(profile: &Profile) -> Job {
        profile
            .proposal(profile.revision, light())
            .expect("editable profile")
    }

    #[test]
    fn session_end_waits_only_for_a_settings_change() {
        for work in [Work::Startup, Work::Reload, Work::Change] {
            let mut profile = Profile::default();
            profile.visit();
            assert!(!profile.writing());
            let revision = profile.begin(work).expect("start");
            assert_eq!(profile.writing(), work == Work::Change);
            assert_eq!(profile.revision, revision);
            assert_eq!(profile.work, Some(work));
        }
    }

    #[test]
    fn quit_during_a_settings_write_never_adds_a_held_close() {
        use pell_platform::CloseOrigin;
        let disk = Disk::new("quit", DARK);
        let mut profile = disk.profile();
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        assert_eq!(
            profile.close_for(Shown::Leaving, CloseOrigin::Quit),
            Close::Hold
        );
        assert_eq!(
            profile.finish(revision, result, Shown::Gone),
            Some(Settled::Stay)
        );
    }

    #[test]
    fn a_close_held_by_a_change_resumes_once_after_it_succeeds() {
        let disk = Disk::new("close", DARK);
        let mut profile = disk.profile();
        assert_eq!(profile.request_close(Shown::Gone), Close::Window);
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        // The first request only closes Settings. Repeated ones, during its
        // exit and after it, are still one close.
        assert_eq!(profile.request_close(Shown::Open), Close::Dialog);
        assert!(!profile.close);
        for shown in [Shown::Leaving, Shown::Gone, Shown::Gone] {
            assert_eq!(profile.request_close(shown), Close::Hold);
        }
        // An older result neither releases the close nor ends the job.
        let stale = revision.wrapping_sub(1);
        assert_eq!(profile.finish(stale, Ok(disk.read()), Shown::Gone), None);
        assert!(profile.snapshot().pending && profile.close);

        assert_eq!(
            profile.finish(revision, result, Shown::Gone),
            Some(Settled::Close)
        );
        assert_eq!(profile.snapshot().values.theme, ThemeChoice::Light);
        assert!(profile.notice.is_none());
        // The resumed close is not held again, and the result cannot repeat it.
        assert_eq!(profile.request_close(Shown::Gone), Close::Window);
        assert_eq!(profile.finish(revision, Ok(disk.read()), Shown::Gone), None);

        // Nor does it leak into the next change.
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        assert_eq!(
            profile.finish(revision, result, Shown::Gone),
            Some(Settled::Stay)
        );
    }

    #[test]
    fn a_fading_dialog_neither_hides_a_failure_nor_swallows_a_close() {
        let disk = Disk::new("fading", DARK);
        // A close pressed during the exit survives a success that arrives
        // before the dialog is unmounted.
        let mut profile = disk.profile();
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        assert_eq!(profile.request_close(Shown::Leaving), Close::Hold);
        assert_eq!(
            profile.finish(revision, result, Shown::Leaving),
            Some(Settled::Close)
        );
        assert_eq!(profile.request_close(Shown::Leaving), Close::Retire);

        // Without a change there is nothing to wait for.
        let mut profile = disk.profile();
        assert_eq!(profile.request_close(Shown::Leaving), Close::Retire);
        assert!(!profile.close);

        // The dialog cannot show a failure that arrives while it fades.
        let revision = profile.begin(Work::Change).expect("idle profile");
        profile.finish(revision, Err(ProfileIssue::Save), Shown::Leaving);
        assert_eq!(profile.notice, Some(ProfileIssue::Save));
    }

    #[test]
    fn a_failed_change_keeps_the_window_and_leaves_a_notice_when_hidden() {
        let disk = Disk::new("failure", DARK);
        for issue in [
            ProfileIssue::Stale,
            ProfileIssue::Busy,
            ProfileIssue::Save,
            ProfileIssue::Protected,
        ] {
            for shown in [Shown::Open, Shown::Leaving, Shown::Gone] {
                let mut profile = disk.profile();
                let revision = profile.begin(Work::Change).expect("idle profile");
                assert_eq!(profile.request_close(Shown::Gone), Close::Hold);
                assert_eq!(
                    profile.finish(revision, Err(issue), shown),
                    Some(Settled::Stay)
                );
                assert_eq!(profile.notice, (shown != Shown::Open).then_some(issue));
                let state = profile.snapshot();
                assert_eq!(state.values.theme, ThemeChoice::Dark);
                assert_eq!(state.issue, Some(issue));
                assert!(!state.pending);
                // Nothing retries the write, and the next close is not held.
                assert!(profile.proposal(profile.revision, light()).is_none());
                assert_eq!(profile.request_close(Shown::Gone), Close::Window);

                // Settings takes the explanation over and still offers Reload.
                profile.visit();
                assert!(profile.notice.is_none());
                assert_eq!(profile.snapshot().issue, Some(issue));
                assert!(profile.reload(profile.revision).is_some());
            }
        }
    }

    #[test]
    fn reopening_settings_during_a_change_replaces_the_held_close() {
        let disk = Disk::new("reopen", DARK);
        let mut profile = disk.profile();
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        assert_eq!(profile.request_close(Shown::Gone), Close::Hold);
        profile.visit();
        assert!(profile.snapshot().pending);
        assert_eq!(
            profile.finish(revision, result, Shown::Open),
            Some(Settled::Stay)
        );

        // Leaving again during the next change holds a new close.
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        profile.visit();
        assert_eq!(profile.request_close(Shown::Gone), Close::Hold);
        assert_eq!(
            profile.finish(revision, result, Shown::Gone),
            Some(Settled::Close)
        );
    }

    #[test]
    fn reads_never_hold_a_close_and_only_a_requested_one_leaves_a_notice() {
        let disk = Disk::new("reads", DARK);
        let mut profile = Profile::default();
        let revision = profile.begin(Work::Startup).expect("first job");
        assert_eq!(profile.request_close(Shown::Gone), Close::Window);
        let unread = profile.unread();
        assert_eq!(unread, ProfileIssue::Startup);
        assert_eq!(
            profile.finish(revision, Err(unread), Shown::Gone),
            Some(Settled::Stay)
        );
        assert!(profile.notice.is_none());
        assert_eq!(profile.snapshot().values, Settings::default());

        let revision = profile.begin(Work::Reload).expect("reload");
        assert_eq!(profile.request_close(Shown::Gone), Close::Window);
        let unread = profile.unread();
        profile.finish(revision, Err(unread), Shown::Gone);
        assert_eq!(profile.notice, Some(ProfileIssue::Startup));

        profile.visit();
        let job = profile.reload(profile.revision).expect("reload");
        let (revision, result) = disk.run(&mut profile, job);
        profile.finish(revision, result, Shown::Open);
        assert_eq!(profile.snapshot().values.theme, ThemeChoice::Dark);
        assert_eq!(profile.snapshot().access, Access::Editable);
    }

    #[test]
    fn a_held_close_still_asks_about_a_dirty_document() {
        use pell_views::{
            operations::{Continuation, Decision, Transition},
            presentation::Presenter,
        };
        let disk = Disk::new("dirty", DARK);
        let mut profile = disk.profile();
        let mut document = Presenter::untitled();
        let input = document.source_capture().expect("editable draft");
        document
            .insert_source(&input, None, "unsaved")
            .expect("typed text");
        let job = change(&profile);
        let (revision, result) = disk.run(&mut profile, job);
        assert_eq!(profile.request_close(Shown::Gone), Close::Hold);
        assert_eq!(
            profile.finish(revision, result, Shown::Gone),
            Some(Settled::Close)
        );
        assert_eq!(profile.request_close(Shown::Gone), Close::Window);
        assert!(matches!(
            Decision::start(&mut document, Continuation::Close),
            Transition::Confirm(_)
        ));
    }

    #[test]
    fn recovery_keeps_the_last_good_values_until_a_reload_delivers() {
        let disk = Disk::new("recovery", "version = 1\ntheme = \"light\"\n");
        let mut profile = disk.profile();
        let system = Settings::default();
        let deliver = |profile: &mut Profile, job| {
            let (revision, result) = disk.run(profile, job);
            // A reread never unlocks editing or repeats the old message.
            let state = profile.snapshot();
            assert!(state.pending && state.access == Access::ReadOnly);
            assert_eq!(state.issue, None);
            assert!(profile.reload(revision).is_none());
            assert!(profile.proposal(revision, system).is_none());
            assert!(profile.begin(Work::Change).is_none());
            assert_eq!(
                profile.finish(revision, result, Shown::Open),
                Some(Settled::Stay)
            );
            // Actions painted before the result are out of date.
            assert!(profile.reload(revision).is_none());
            assert!(profile.proposal(revision, system).is_none());
        };
        // An editable profile has nothing to reload.
        assert!(profile.reload(profile.revision).is_none());

        disk.write(DARK);
        let job = profile
            .proposal(profile.revision, system)
            .expect("editable profile");
        deliver(&mut profile, job);
        assert_eq!(profile.snapshot().issue, Some(ProfileIssue::Stale));
        assert_eq!(disk.text(), DARK);

        disk.write("theme = [");
        let job = profile.reload(profile.revision).expect("reload");
        deliver(&mut profile, job);
        assert_eq!(profile.snapshot().issue, Some(ProfileIssue::Retained));
        assert_eq!(profile.snapshot().values.theme, ThemeChoice::Light);

        disk.write(&format!("{DARK}# preserve\n"));
        let job = profile.reload(profile.revision).expect("reload");
        deliver(&mut profile, job);
        let state = profile.snapshot();
        assert_eq!(state.issue, Some(ProfileIssue::Protected));
        assert_eq!(state.values.theme, ThemeChoice::Dark);
        assert_eq!(state.access, Access::ReadOnly);
        assert!(profile.proposal(profile.revision, system).is_none());

        // Repaired outside Pell. The protected file can be read again.
        disk.write("version = 1\ntheme = \"light\"\n");
        let job = profile.reload(profile.revision).expect("reload");
        deliver(&mut profile, job);
        let state = profile.snapshot();
        assert_eq!(state.issue, None);
        assert_eq!(state.values.theme, ThemeChoice::Light);
        assert_eq!(state.access, Access::Editable);
        let job = profile
            .proposal(profile.revision, system)
            .expect("fresh proposal");
        deliver(&mut profile, job);
        assert_eq!(disk.read().settings(), system);
    }
}
