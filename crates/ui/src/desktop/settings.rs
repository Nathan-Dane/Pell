//! Window ownership of desktop preferences, independent of the dialog lifetime.
use crate::{
    ButtonKind, Host, Palette, Screen, button, content, controls, frame, icon, island, modal,
    settings::{Appearance, Event, SettingsPanel, Snapshot},
};
use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, KeyDownEvent, Stateful, Window, div, prelude::*,
    px,
};
use pell_views::preferences::{
    Access, Settings, SystemContrast, labels,
    storage::{self, ChangeError, ReadError, StoredSettings},
};

/// Blocking desktop operations. Only the background executor calls these.
#[derive(Clone, Copy)]
pub struct DesktopProfile {
    pub read: fn() -> Result<StoredSettings, ReadError>,
    pub change: fn(&StoredSettings, Settings) -> Result<StoredSettings, ChangeError>,
}

#[derive(Default)]
pub(super) struct Profile {
    io: Option<DesktopProfile>,
    stored: Option<StoredSettings>,
    revision: u64,
    pending: bool,
    failure: Option<&'static str>,
    dialog: Option<Dialog>,
}

struct Dialog {
    panel: Entity<SettingsPanel>,
    previous: Option<FocusHandle>,
    appearance: Appearance,
}

enum Job {
    Read,
    Change(StoredSettings, Settings),
}

impl Profile {
    fn snapshot(&self) -> Snapshot {
        let editable = self.stored.as_ref().is_some_and(|s| s.refusal().is_none())
            && !self.pending
            && self.failure.is_none();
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
            failure: self.failure,
            pending: self.pending,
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

    fn finish(&mut self, revision: u64, result: Result<StoredSettings, &'static str>) -> bool {
        if !self.pending || revision != self.revision {
            return false;
        }
        self.pending = false;
        self.revision += 1;
        match result {
            Ok(stored) => {
                self.stored = Some(stored);
                self.failure = None;
            }
            Err(message) => self.failure = Some(message),
        }
        true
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
        self.profile_job(Job::Read, window, cx);
    }

    fn profile_job(&mut self, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        let Some(io) = self.profile.io else { return };
        if self.profile.pending {
            return;
        }
        self.profile.pending = true;
        self.profile.failure = None;
        let revision = self.profile.revision;
        let task = cx.background_spawn(async move {
            match job {
                Job::Read => (io.read)().map_err(|_| labels::READ_FAILED),
                Job::Change(stored, values) => {
                    (io.change)(&stored, values).map_err(|e| storage::failure_label(&e))
                }
            }
        });
        cx.spawn_in(window, async move |host, cx| {
            let result = task.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let old = host.settings();
                if !host.profile.finish(revision, result) {
                    return;
                }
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
            });
        })
        .detach();
    }

    fn appearance(&self, p: Palette, window: &Window, cx: &Context<Self>) -> Appearance {
        Appearance {
            palette: p,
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

    pub(super) fn settings_allowed(&self) -> bool {
        self.files.is_some()
            && !self.style_open()
            && !self.menu_open()
            && self.tabs.menu.is_none()
            && self.dialog.is_none()
            && !self.file_in_flight()
            && self.file_lifecycle.decision().is_none()
            && self.file_lifecycle.review().is_none()
            && self.opening.is_none()
            && !self.sessions.opening()
            && !self.table_holds_focus()
            && !self.sidebar_picking()
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settings_allowed() || !window.is_window_active() {
            return;
        }
        let previous = window.focused(cx);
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
        match *event {
            Event::Dismiss => {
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
            Event::Reload { revision }
                if revision == self.profile.revision && self.profile.failure.is_some() =>
            {
                self.profile_job(Job::Read, window, cx);
            }
            Event::Propose { revision, values } => {
                if let Some(job) = self.profile.proposal(revision, values) {
                    self.profile_job(job, window, cx);
                } else {
                    let p = self.apply_appearance(window);
                    self.sync_settings(p, true, window, cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn dismiss_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(dialog) = &self.profile.dialog {
            dialog
                .panel
                .update(cx, |panel, cx| panel.dismiss(window, cx));
            return true;
        }
        self.profile.pending && self.profile.stored.is_some()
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

    pub(super) fn settings_button(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.files.is_none() || self.dialog.is_some() || self.file_lifecycle.review().is_some() {
            return root;
        }
        let chrome = self.chrome(window);
        let width = window.viewport_size().width;
        let left = self.islands.reserve_settings(chrome, width, self.caption);
        let active = self.settings_allowed();
        let kind = if active {
            ButtonKind::Quiet
        } else {
            ButtonKind::Disabled
        };
        let id = ("open-settings", 0);
        let label = labels::SETTINGS;
        let face =
            button(false, cx, p, id, label, kind).aria_keyshortcuts(if cfg!(target_os = "macos") {
                "Meta+,"
            } else {
                "Control+,"
            });
        let mut face = icon::decorate(icon::Icon::Settings, face, p, label, active)
            .min_w(chrome.button)
            .w(chrome.button);
        if active {
            let focus = self.button_focus(id, cx).clone();
            let epoch = self.tabs.epoch();
            let host = cx.weak_entity();
            face = controls::keyboard_cue(face, self.tab_navigation, p, kind, &focus)
                .on_a11y_action(gpui::accesskit::Action::Click, move |_, window, cx| {
                    let _ = host.update(cx, |host, cx| {
                        if host.tabs.epoch() == epoch {
                            host.open_settings(window, cx)
                        }
                    });
                });
            face = self.guarded_toggle(
                face,
                modal::Target::Settings(epoch),
                &focus,
                cx,
                |host, _, window, cx| host.open_settings(window, cx),
            );
        }
        root.child(
            island(p)
                .absolute()
                .top(px(frame::TOP))
                .left(left)
                .child(face),
        )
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
            .child(panel);
        let root = crate::content_layer("settings-backdrop", p);
        let pane = self.document_pane(window);
        let backdrop = if self.table_surface().is_some() {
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
                        .map(|input| self.editor.paint_only(input, self.editor.insets, None))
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
    use pell_views::preferences::ThemeChoice;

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

    #[test]
    fn changes_require_the_current_editable_snapshot_and_explicit_reload() -> std::io::Result<()> {
        let root = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-window-profile-{}", std::process::id()));
        std::fs::create_dir(&root)?;
        let path = root.join("settings.toml");
        std::fs::write(&path, "version = 1\ntheme = \"dark\"\n")?;
        let read = || storage::read(&path).expect("profile");
        let mut profile = Profile {
            pending: true,
            ..Default::default()
        };
        let values = Settings::default();
        assert!(profile.proposal(0, values).is_none());
        assert!(profile.finish(0, Ok(read())));
        for failure in [labels::STALE, labels::BUSY] {
            let rev = profile.revision;
            assert!(matches!(
                profile.proposal(rev, values),
                Some(Job::Change(..))
            ));
            profile.pending = true;
            assert!(profile.proposal(rev, values).is_none());
            assert!(!profile.finish(rev - 1, Ok(read())));
            assert!(profile.finish(rev, Err(failure)));
            assert_eq!(profile.snapshot().values.theme, ThemeChoice::Dark);
            assert_eq!(profile.snapshot().failure, Some(failure));
            assert!(profile.proposal(profile.revision, values).is_none());
            profile.pending = true;
            assert!(profile.finish(profile.revision, Ok(read())));
            assert!(profile.proposal(rev, values).is_none());
        }
        std::fs::write(&path, "version = 1\ntheme = \"dark\"\n# preserve\n")?;
        profile.pending = true;
        assert!(profile.finish(profile.revision, Ok(read())));
        assert_eq!(profile.snapshot().values.theme, ThemeChoice::Dark);
        assert!(profile.proposal(profile.revision, values).is_none());
        std::fs::remove_dir_all(root)
    }
}
