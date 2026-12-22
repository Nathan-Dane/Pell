//! Desktop tabs own independent presenters, undo histories and viewports.
//! Only the mounted document receives native input. Saves follow their owner.
use super::{ButtonKind, Host, Palette, Screen, button, editor, frame, island, modal};
use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, Role, ScrollHandle, Stateful, Window, div, prelude::*,
    px,
};
use pell_views::{
    CloseStep, Workspace,
    operations::{
        Continuation, FileCommand, FileCompletion, FileDelivery, FileKind, FileLifecycle, FileMenu,
        OpenId, PickerCompletion,
    },
    presentation::{
        Affinity, Anchor, CloseRequest, Delivery, Selection,
        files::{FileDetails, OpenTarget, Opened, labels as text},
    },
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// Window state that belongs to one tab. The mounted tab's copy lives in `Host`.
#[derive(Default)]
struct NativeState {
    viewport: editor::SavedViewport,
    scroll: ScrollHandle,
    failure: Option<&'static str>,
    /// A comparison from a save that settled while this tab was parked.
    review: Option<FileLifecycle>,
}

impl NativeState {
    fn exchange(
        &mut self,
        scroll: &mut ScrollHandle,
        failure: &mut Option<&'static str>,
        viewport: impl FnOnce(&mut editor::SavedViewport),
    ) {
        std::mem::swap(&mut self.scroll, scroll);
        std::mem::swap(&mut self.failure, failure);
        viewport(&mut self.viewport);
    }
}

#[derive(Default)]
pub(super) struct Tabs {
    /// Native state of every inactive tab. `Workspace` alone owns their order.
    parked: HashMap<OpenId, NativeState>,
    recent: Vec<PathBuf>,
    epoch: u64,
    pub menu: Option<Menu>,
    pub pristine: bool,
}

/// Route a page to the tab that asked for it. Returns the tab that changed.
pub(super) fn deliver_page(
    workspace: &mut Workspace<Screen>,
    ticket: u64,
    response: Delivery,
) -> Option<OpenId> {
    let (id, reader) = workspace.iter_mut().find_map(|(id, screen)| match screen {
        Screen::Inspection(i) if i.page_id() == ticket => Some((id, i)),
        _ => None,
    })?;
    reader.deliver(response).then_some(id)
}

/// Settle a write with the tab that started it, mounted or not.
pub(super) fn deliver_file(
    workspace: &mut Workspace<Screen>,
    lifecycle: &mut FileLifecycle,
    owner: OpenId,
    delivery: FileDelivery,
) -> Option<FileCompletion> {
    let (_, screen) = workspace.iter_mut().find(|(id, _)| *id == owner)?;
    match screen {
        Screen::Example(p) => lifecycle.deliver_document(delivery, p),
        Screen::Inspection(i) => lifecycle.deliver_inspection(delivery, i),
    }
}

impl Tabs {
    /// The first tab whose save still needs a decision.
    pub fn pending_review(&self, workspace: &Workspace<Screen>) -> Option<OpenId> {
        workspace
            .items()
            .map(|(id, _)| id)
            .find(|id| self.holds_review(*id))
    }

    fn holds_review(&self, id: OpenId) -> bool {
        self.parked
            .get(&id)
            .is_some_and(|native| native.review.is_some())
    }

    /// Leave a failed save with its tab and free the window's lifecycle.
    fn park_failure(
        &mut self,
        owner: OpenId,
        lifecycle: &mut FileLifecycle,
    ) -> Option<&'static str> {
        let message = super::files::feedback(lifecycle.phase());
        let native = self
            .parked
            .get_mut(&owner)
            .expect("inactive tab keeps its native state");
        let settled = std::mem::take(lifecycle);
        if settled.review().is_some() {
            native.review = Some(settled);
        } else {
            native.failure = message;
        }
        message
    }

    pub fn reset_scroll(&self, id: OpenId) {
        if let Some(native) = self.parked.get(&id) {
            native.scroll.set_offset(Default::default());
        }
    }

    fn unpark(&mut self, id: OpenId) -> NativeState {
        self.parked
            .remove(&id)
            .expect("inactive tab keeps its native state")
    }

    fn remember(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(20);
    }
}

impl From<Opened> for Screen {
    fn from(opened: Opened) -> Self {
        match opened {
            Opened::Editable(p) => Self::Example(p),
            Opened::ReadOnly(i) => Self::Inspection(i),
        }
    }
}

impl Screen {
    fn details(&self) -> Option<FileDetails<'_>> {
        match self {
            Self::Example(p) => p.file_details(),
            Self::Inspection(i) => i.file_details(),
        }
    }
    fn path(&self) -> Option<PathBuf> {
        self.details()?.path().map(Path::to_owned)
    }
    pub(super) fn dirty(&self) -> bool {
        self.details().is_some_and(|d| d.identity.modified)
    }
    fn label(&self, origin: bool) -> String {
        let Some(details) = self.details() else {
            return text::TITLE.into();
        };
        let mut name = details.identity.name.clone();
        if origin && let Some(parent) = details.origin() {
            name.push_str(" · ");
            name.push_str(&parent);
        }
        if details.identity.modified {
            name.push_str(" •");
        }
        name
    }
}

impl Host {
    pub(super) fn tab_paths(&self) -> Vec<(OpenId, OpenTarget)> {
        self.sessions
            .items()
            .filter_map(|(id, screen)| Some((id, screen.details()?.open_target()?)))
            .collect()
    }

    pub(super) fn remember_current(&mut self) {
        if let Some(path) = self.sessions.active().path() {
            self.tabs.remember(&path)
        }
    }

    fn mounted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.epoch += 1;
        self.tabs.pristine = false;
        self.modal_press = None;
        self.press = None;
        self.note_focus = None;
        self.file_lifecycle.dismiss();
        self.file_notice = None;
        self.remember_current();
        match self.sessions.active() {
            Screen::Example(_) => self.focus_editor(window, cx),
            Screen::Inspection(_) => {
                window.focus(self.button_focus(super::inspection::LISTING, cx), cx)
            }
        }
        cx.notify();
    }

    pub(super) fn switch_tab(&mut self, id: OpenId, window: &mut Window, cx: &mut Context<Self>) {
        if self.sessions.position(id).is_none() || self.file_locked() || self.dialog.is_some() {
            return;
        }
        // One lifecycle cannot show a comparison while it tracks another save.
        if self.file_in_flight() && self.tabs.holds_review(id) {
            self.hold_file_work(cx);
            return;
        }
        self.operations.yield_focus();
        // Retire input against the outgoing document before it is parked.
        self.end_input(window, cx);
        let previous = self.sessions.active_id();
        let mut review = None;
        if id != previous && self.sessions.activate(id) {
            let mut native = self.tabs.unpark(id);
            review = native.review.take();
            let outgoing = self.exchange(native);
            self.tabs.parked.insert(previous, outgoing);
        }
        self.mounted(window, cx);
        if let Some(review) = review {
            self.restore_file_review(review, window, cx);
        }
    }

    /// Mount a tab's native state and return the state it displaced.
    fn exchange(&mut self, mut native: NativeState) -> NativeState {
        native.exchange(&mut self.scroll, &mut self.file_failure, |viewport| {
            self.editor.exchange(viewport)
        });
        native
    }

    pub(super) fn add_document(
        &mut self,
        opened: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_input(window, cx);
        let current = self.sessions.active();
        let replace = self.tabs.pristine
            && !current.dirty()
            && current.path().is_none()
            && self.sessions.count() == 1;
        let screen = Screen::from(opened);
        let outgoing = self.exchange(NativeState::default());
        if replace {
            self.sessions.replace_active(screen);
        } else {
            let previous = self.sessions.active_id();
            self.sessions.add(screen);
            self.tabs.parked.insert(previous, outgoing);
        }
        self.editor.reset_viewport();
        self.mounted(window, cx);
    }

    /// Add a finished read without moving focus, selection or the viewport.
    pub(super) fn add_background_document(&mut self, opened: Opened) {
        let screen = Screen::from(opened);
        if let Some(path) = screen.path() {
            self.tabs.remember(&path);
        }
        let id = self.sessions.add_background(screen);
        let mut native = NativeState::default();
        native.viewport.follow = true;
        self.tabs.parked.insert(id, native);
    }

    pub(super) fn settle_parked_save(&mut self, owner: OpenId, result: FileCompletion) {
        let details = self
            .sessions
            .items()
            .find(|(id, _)| *id == owner)
            .and_then(|(_, screen)| {
                let name = screen.details()?.identity.name.clone();
                Some((name, screen.path()))
            });
        match result {
            FileCompletion::Saved => {
                if let Some((_, Some(path))) = details {
                    self.tabs.remember(&path);
                }
            }
            FileCompletion::Failed => {
                let message = self.tabs.park_failure(owner, &mut self.file_lifecycle);
                if let (Some((name, _)), Some(message)) = (details, message) {
                    self.file_notice = Some(format!("{name} · {message}").into());
                }
            }
            // A leave decision keeps its tab mounted. Reads never park here.
            FileCompletion::Proceed(_)
            | FileCompletion::Opened(_)
            | FileCompletion::Activate(_) => {}
        }
        if self.panel.is_some() {
            // Return the open navigation menu to its idle lifecycle.
            self.file_lifecycle.open_menu();
        }
    }

    pub(super) fn finish_desktop_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The outgoing document must still be active when its input retires.
        self.end_input(window, cx);
        match self.sessions.finish_close() {
            CloseStep::Window => pell_platform::close(window),
            CloseStep::Review(id) => {
                self.switch_tab(id, window, cx);
                self.request_leave(Continuation::Close, None, window, cx);
            }
            CloseStep::Removed(_) => {
                // The successor is active. The displaced state was the closed tab's.
                let mut native = self.tabs.unpark(self.sessions.active_id());
                let review = native.review.take();
                drop(self.exchange(native));
                self.mounted(window, cx);
                if let Some(review) = review {
                    self.restore_file_review(review, window, cx);
                }
            }
            CloseStep::Stale => {
                self.focus_screen(window, cx);
                cx.notify();
            }
        }
    }

    pub(super) fn cancel_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.sessions.cancel_close() {
            self.switch_tab(id, window, cx);
        } else {
            self.focus_screen(window, cx);
        }
    }

    fn focus_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.sessions.active(), Screen::Example(_)) {
            self.focus_editor(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.operations.yield_focus();
        if self.hold_file_work(cx) {
            return;
        }
        self.sessions.begin_tab_close();
        self.end_input(window, cx);
        self.request_leave(Continuation::Close, None, window, cx);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    Start,
    Tabs,
    Recent,
    Drafts,
    Outline,
}
#[derive(Clone)]
enum Action {
    Page(Page),
    Command(FileCommand),
    Switch(OpenId),
    Close,
    Open(PathBuf),
    Heading(usize),
}
pub(super) struct Menu {
    page: Page,
    rows: Vec<(String, Action, FocusHandle)>,
    scroll: ScrollHandle,
}

impl Host {
    pub(super) fn desktop_current(&self, epoch: u64) -> bool {
        self.tabs.epoch == epoch
            && self.dialog.is_none()
            && !self.file_locked()
            && self.file_lifecycle.review().is_none()
            && (self.tabs.menu.is_some() || self.panel.is_none())
    }
    pub(super) fn hide_desktop_menu(&mut self) {
        if self.tabs.menu.take().is_some() {
            self.tabs.epoch += 1;
            self.modal_press = None;
        }
    }

    pub(super) fn start_open(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_in_flight() {
            self.hold_file_work(cx);
            self.cancel_panel(window, cx);
            return;
        }
        if self.panel.is_none() {
            self.begin_panel(
                FileMenu::leading(self.chrome(window).show_identity),
                window,
                cx,
            );
        }
        if let Some(files) = self.files
            && let Some(picker) = self
                .file_lifecycle
                .start_picker(FileKind::Open, self.sessions.active().file_source())
            && let Some(PickerCompletion::Job(job)) = self.file_lifecycle.picked(
                picker,
                self.sessions.active().file_source(),
                Ok::<_, ()>(Some(path)),
            )
        {
            if let Some(panel) = &self.panel {
                window.focus(&panel.focus, cx);
            }
            self.spawn_file(job, files, window, cx);
        } else {
            self.cancel_panel(window, cx);
        }
    }
    fn activate_desktop(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if let Action::Page(page) = action {
            self.show_desktop_menu(page, window, cx);
            return;
        }
        self.hide_desktop_menu();
        match action {
            Action::Command(cmd) => {
                let target = self
                    .sessions
                    .active()
                    .file_source()
                    .target(self.file_scope());
                self.run_file(target, cmd, window, cx);
                return;
            }
            Action::Open(path) => {
                self.start_open(path, window, cx);
                return;
            }
            Action::Page(_) => unreachable!(),
            _ => {}
        }
        self.panel = None;
        self.file_lifecycle.dismiss();
        match action {
            Action::Switch(id) => self.switch_tab(id, window, cx),
            Action::Close => self.close_tab(window, cx),
            Action::Heading(byte) => {
                self.operations.yield_focus();
                if let Screen::Example(p) = self.sessions.active_mut()
                    && let Some(input) = p.source_input()
                {
                    let _ = p.select_source(
                        &input,
                        Selection::caret(Anchor {
                            byte,
                            affinity: Affinity::After,
                        }),
                    );
                    self.editor.reveal();
                    self.focus_editor(window, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

impl Host {
    pub(super) fn show_desktop_menu(
        &mut self,
        page: Page,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.file_locked() || self.dialog.is_some() {
            return;
        }
        self.end_input(window, cx);
        self.press = None;
        self.modal_press = None;
        self.tabs.epoch += 1;
        if self.panel.is_none() {
            self.begin_panel(
                FileMenu::leading(self.chrome(window).show_identity),
                window,
                cx,
            );
        }
        let mut rows = Vec::new();
        let mut row = |name: String, a| rows.push((name, a, cx.focus_handle().tab_stop(true)));
        if page == Page::Start {
            for cmd in [FileCommand::New, FileCommand::Open] {
                row(cmd.label().into(), Action::Command(cmd));
            }
            if !self.chrome(window).show_identity
                && matches!(self.sessions.active(), Screen::Example(_))
            {
                if matches!(self.sessions.active(),Screen::Example(p) if p.can_save()) {
                    row(
                        text::SAVE_CURRENT.into(),
                        Action::Command(FileCommand::Save),
                    );
                }
                row(text::SAVE.into(), Action::Command(FileCommand::SaveAs));
            }
            row(text::RECOVER_DRAFTS.into(), Action::Page(Page::Drafts));
        } else {
            for (to, label) in [
                (Page::Tabs, text::OPEN_TABS),
                (Page::Recent, text::RECENT),
                (Page::Drafts, text::RECOVER_DRAFTS),
                (Page::Outline, text::OUTLINE),
            ] {
                row(label.into(), Action::Page(to));
            }
        }
        match page {
            Page::Recent | Page::Start => {
                let max = if page == Page::Start { 3 } else { 20 };
                for path in self.tabs.recent.iter().take(max) {
                    let name = CloseRequest::native_label(path.file_name().unwrap_or_default());
                    let parent = path
                        .parent()
                        .and_then(Path::file_name)
                        .map(CloseRequest::native_label)
                        .unwrap_or_default();
                    row(format!("{name} · {parent}"), Action::Open(path.clone()));
                }
                if page == Page::Start && self.tabs.recent.len() > 3 {
                    row(text::RECENT.into(), Action::Page(Page::Recent));
                }
            }
            Page::Tabs | Page::Drafts => {
                for (id, screen) in self.sessions.items() {
                    if page == Page::Tabs || screen.dirty() {
                        row(screen.label(true), Action::Switch(id));
                    }
                }
                if page == Page::Tabs {
                    row(text::CLOSE_TAB.into(), Action::Close);
                }
            }
            Page::Outline => {
                if let Screen::Example(p) = self.sessions.active()
                    && let Some(input) = p.source_input()
                {
                    for (byte, name) in pell_views::presentation::desktop::headings(&input.text) {
                        row(name.to_owned(), Action::Heading(byte));
                    }
                }
            }
        }
        self.tab_navigation = window.last_input_was_keyboard();
        window.focus(&rows[0].2, cx);
        self.tabs.menu = Some(Menu {
            page,
            rows,
            scroll: ScrollHandle::new(),
        });
        cx.notify();
    }

    pub(super) fn desktop_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.dialog.is_some() || self.panel.is_some() || self.file_locked() {
            return false;
        }
        let k = &event.keystroke;
        let m = k.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if primary && !m.alt && !m.shift && k.key == "w" {
            if !event.is_held {
                self.close_tab(window, cx);
            }
        } else if m.control && !m.alt && k.key == "tab" {
            let n = self.sessions.count();
            let delta = if m.shift { n - 1 } else { 1 };
            let next = (self.sessions.active_index() + delta) % n;
            if let Some((id, _)) = self.sessions.at(next) {
                self.switch_tab(id, window, cx);
            }
        } else {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        true
    }

    fn desktop_menu_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &self.tabs.menu else { return };
        let key = &event.keystroke;
        let n = menu.rows.len();
        let current = menu
            .rows
            .iter()
            .position(|r| r.2.is_focused(window))
            .unwrap_or_default();
        let at = match key.key.as_str() {
            "escape" => {
                if !event.is_held {
                    self.cancel_panel(window, cx);
                }
                None
            }
            "home" => Some(0),
            "end" => Some(n - 1),
            "up" => Some((current + n - 1) % n),
            "down" => Some((current + 1) % n),
            "tab" => Some((current + if key.modifiers.shift { n - 1 } else { 1 }) % n),
            _ => return,
        };
        if let Some(i) = at
            && let Some(menu) = &self.tabs.menu
        {
            self.tab_navigation = true;
            window.focus(&menu.rows[i].2, cx);
            menu.scroll.scroll_to_item(i);
            cx.notify();
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    pub(super) fn desktop_menu(
        &self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let menu = self.tabs.menu.as_ref().expect("mounted navigation");
        let epoch = self.tabs.epoch;
        let start = menu.page == Page::Start;
        let top = frame::TOP + frame::GROUP + 6.;
        let left = if start {
            self.chrome(window).new_left()
        } else {
            self.chrome(window).edge
        };
        let card=modal::menu_card(("desktop-menu",epoch),p)
            .absolute().left(left).top(px(top))
            .w(px(if start{252.}else{304.}).min(window.viewport_size().width-left-px(10.)))
            .max_h(window.viewport_size().height-px(top+14.))
            .track_scroll(&menu.scroll)
            .role(Role::Menu).aria_label(if start{text::START}else{text::FILES})
            .a11y_synthetic_children(|b|b.parent_node().set_modal())
            .children(menu.rows.iter().enumerate().map(|(i,(label,action,focus))|{
                let selected=matches!(action,Action::Switch(id) if *id==self.sessions.active_id())||matches!(action,Action::Page(page) if *page==menu.page);
                let kind=if selected{ButtonKind::Selected}else{ButtonKind::Quiet};
                let command = match action { Action::Command(cmd)=>Some(*cmd), _=>None };
                let row=button(self.tab_navigation,cx,p,("nav-row",i),text::FILES,kind)
                    .role(Role::MenuItem).aria_label(label.clone()).justify_start().flex_none().w_full()
                    .when_some(command, |el,cmd| {
                        el.aria_keyshortcuts(cmd.accessible_shortcuts()).child(super::files::command_icon(cmd,p.ink))
                    })
                    .child(div().truncate().flex_1().min_w_0().child(gpui::Text::new_inaccessible(label.clone().into())))
                    .when_some(command, |el,cmd| {
                        el.child(div().flex_none().text_size(px(12.)).text_color(gpui::rgb(p.quiet)).child(gpui::Text::new_inaccessible(cmd.shortcut_labels()[0].into())))
                    });
                let action=action.clone();
                self.guarded_action(row,modal::Target::Desktop(epoch,i),focus,cx,move |h,w,cx|h.activate_desktop(action.clone(),w,cx))
            }));
        let empty = if !start && menu.rows.len() == 4 {
            match menu.page {
                Page::Drafts => Some(text::NO_DRAFTS),
                Page::Outline => Some(text::NO_HEADINGS),
                Page::Recent => Some(text::NO_RECENT),
                _ => None,
            }
        } else {
            None
        };
        let card = card.when_some(empty, |el, s| {
            el.child(div().p_2().text_color(gpui::rgb(p.disabled)).child(s))
        });
        root.capture_key_down(cx.listener(Host::desktop_menu_key))
            .child(div().absolute().inset_0().occlude().on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|h, _, w, cx| {
                    h.cancel_panel(w, cx);
                    cx.stop_propagation();
                }),
            ))
            .child(card.occlude())
    }

    pub(super) fn desktop_header(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let chrome = self.chrome(window);
        let width = window.viewport_size().width;
        let start = chrome.new_left() + chrome.button + px(2. * pell_design::ISLAND_INSET + 4.);
        let end = if chrome.show_identity {
            width - chrome.trailing - chrome.file_island_width() - px(6.)
        } else {
            width - chrome.edge
        };
        let epoch = self.tabs.epoch;
        let count = self.sessions.count();
        let active = self.sessions.active_index();
        let disabled = self.file_locked() || self.panel.is_some();
        let tabs: Vec<_> = self
            .sessions
            .items()
            .map(|(id, screen)| (id, screen.label(false)))
            .collect();
        let mut control = |id: usize, label: String, action: Action, selected: bool| {
            let focus = self.button_focus(("desktop", id), cx).clone();
            let kind = if disabled {
                ButtonKind::Disabled
            } else if selected {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            };
            let el = button(
                self.tab_navigation,
                cx,
                p,
                gpui::SharedString::from(format!("desktop-{epoch}-{id}")),
                text::FILES,
                kind,
            )
            .aria_label(label)
            .flex_none()
            .px(px(4.));
            if disabled {
                return el;
            }
            self.guarded_action(
                el,
                modal::Target::Desktop(epoch, id),
                &focus,
                cx,
                move |h, w, cx| h.activate_desktop(action.clone(), w, cx),
            )
        };
        let files = control(0, text::FILES.into(), Action::Page(Page::Tabs), false)
            .w(chrome.button)
            .child(super::files::folder_icon(p.ink));
        let folder_width =
            chrome.button.max(px(pell_design::CONTROL_HEIGHT)) + px(2. * pell_design::ISLAND_INSET);
        let left = start + folder_width + px(6.);
        let available = f32::from(end - left).max(0.);
        let mut header = div()
            .flex_nowrap()
            .absolute()
            .top(px(frame::TOP))
            .left(start)
            .flex()
            .gap(px(6.))
            .child(island(p).child(files));
        let mut used = start + folder_width;
        let mut gap = None;
        if count > 1 && available >= 38. {
            let mut strip = island(p).flex_nowrap();
            let all = available >= count as f32 * 106. + 46.;
            let mut consumed = 8.;
            if all || available >= 126. {
                let w = if all {
                    ((available - 46.) / count as f32 - 2.).min(168.)
                } else {
                    (available - 80.).min(168.)
                };
                for (i, (id, label)) in tabs.into_iter().enumerate() {
                    if !all && i != active {
                        continue;
                    }
                    strip = strip.child(
                        control(3 + i, label.clone(), Action::Switch(id), i == active)
                            .w(px(w))
                            .child(
                                div()
                                    .truncate()
                                    .min_w_0()
                                    .child(gpui::Text::new_inaccessible(label.into())),
                            ),
                    );
                    consumed += w + 2.;
                    if i == active {
                        strip = strip.child(
                            control(1, text::CLOSE_TAB.into(), Action::Close, false)
                                .w(px(32.))
                                .child("×"),
                        );
                        consumed += 34.;
                    }
                }
            }
            if !all {
                strip = strip.child(
                    control(2, text::MORE_TABS.into(), Action::Page(Page::Tabs), false)
                        .w(px(32.))
                        .child("⌄"),
                );
                consumed += 34.;
            }
            let x = centered_strip(width, left, end, px(consumed));
            gap = Some((used, x));
            used = x + px(consumed);
            header = header.child(strip.ml(x - left));
        }
        let native_edge = match self.caption {
            pell_platform::Caption::Overlay { right, .. } => width - right,
            _ => width,
        };
        self.islands.workspace = Some(super::chrome::WorkspaceIslands {
            files: (chrome.new_left(), used),
            gap,
            tabs: chrome
                .show_identity
                .then_some((end + px(6.), width - chrome.trailing)),
            native_edge,
            results_cover_caption: false,
        });
        root.child(header)
    }
}

fn centered_strip(
    width: gpui::Pixels,
    left: gpui::Pixels,
    right: gpui::Pixels,
    strip: gpui::Pixels,
) -> gpui::Pixels {
    ((width - strip) * 0.5).min(right - strip).max(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strip_centers_and_clears_the_file_button() {
        assert_eq!(
            centered_strip(px(1400.), px(108.), px(1200.), px(380.)),
            px(510.)
        );
        assert_eq!(
            centered_strip(px(430.), px(90.), px(266.), px(170.)),
            px(96.)
        );
    }

    fn untitled() -> Screen {
        Screen::Example(pell_views::presentation::Presenter::untitled())
    }

    #[test]
    fn native_state_follows_its_tab_and_retires_with_it() {
        // Stand in for the fields `Host` mounts, which need a window to build.
        fn mount(mounted: &mut NativeState, mut next: NativeState) -> NativeState {
            next.exchange(&mut mounted.scroll, &mut mounted.failure, |viewport| {
                std::mem::swap(viewport, &mut mounted.viewport)
            });
            next
        }
        let at = |y| gpui::point(px(0.), px(y));
        let mut workspace = Workspace::new(untitled());
        let mut tabs = Tabs::default();
        let mut mounted = NativeState::default();
        let first = workspace.active_id();
        mounted.viewport.offset = at(120.);
        mounted.scroll.set_offset(at(-40.));
        mounted.failure = Some("first");

        // A new tab starts clean and leaves the previous state parked.
        let second = workspace.add(untitled());
        let outgoing = mount(&mut mounted, NativeState::default());
        tabs.parked.insert(first, outgoing);
        assert_eq!(mounted.viewport.offset, at(0.));
        assert_eq!(mounted.scroll.offset(), at(0.));
        assert_eq!(mounted.failure, None);
        mounted.viewport.offset = at(7.);
        mounted.viewport.follow = true;
        mounted.scroll.set_offset(at(-9.));

        assert!(workspace.activate(first));
        let next = tabs.unpark(first);
        let outgoing = mount(&mut mounted, next);
        tabs.parked.insert(second, outgoing);
        assert_eq!(mounted.viewport.offset, at(120.));
        assert!(!mounted.viewport.follow);
        assert_eq!(mounted.scroll.offset(), at(-40.));
        assert_eq!(mounted.failure, Some("first"));

        // Closing the mounted tab restores its successor and keeps nothing else.
        workspace.begin_tab_close();
        assert!(matches!(workspace.finish_close(), CloseStep::Removed(id) if id == first));
        assert_eq!(workspace.active_id(), second);
        let next = tabs.unpark(second);
        drop(mount(&mut mounted, next));
        assert_eq!(mounted.viewport.offset, at(7.));
        assert!(mounted.viewport.follow);
        assert_eq!(mounted.scroll.offset(), at(-9.));
        assert_eq!(mounted.failure, None);
        assert!(tabs.parked.is_empty());
    }

    #[test]
    fn parked_save_conflict_stays_with_its_tab_until_reviewed() {
        use pell_views::operations::FilePhase;
        use pell_views::presentation::files::{CheckedFiles, DiskVersion, Files};

        let files = Files {
            inspect: |_| unreachable!(),
            save_new: |_, _| unreachable!(),
            checked: Some(CheckedFiles {
                same_object: |_, _| Ok(false),
                same_destination: |a, b| Ok(a == b),
                probe: |_| Ok(DiskVersion::new("outside".into(), ())),
                create: |_, _| Err(std::io::ErrorKind::AlreadyExists.into()),
                replace: |_, _, _| unreachable!(),
            }),
        };
        let mut workspace = Workspace::new(untitled());
        let mut tabs = Tabs::default();
        let mut lifecycle = FileLifecycle::default();
        let owner = workspace.active_id();
        lifecycle.open_menu();
        let source = workspace.active().file_source();
        let picker = lifecycle
            .start_picker(FileKind::SaveAs, source)
            .expect("picker");
        let Some(PickerCompletion::Job(job)) =
            lifecycle.picked(picker, source, Ok::<_, ()>(Some("note".into())))
        else {
            panic!("save job");
        };

        // Switch away before the write settles.
        let current = workspace.add(untitled());
        tabs.parked.insert(owner, NativeState::default());
        assert_eq!(tabs.pending_review(&workspace), None);
        let result = deliver_file(&mut workspace, &mut lifecycle, owner, job.execute(files));
        assert!(matches!(result, Some(FileCompletion::Failed)));
        assert!(tabs.park_failure(owner, &mut lifecycle).is_some());

        // The current tab is free, while close can still find the decision.
        assert_eq!(workspace.active_id(), current);
        assert!(matches!(lifecycle.phase(), FilePhase::Idle));
        assert_eq!(tabs.pending_review(&workspace), Some(owner));
        assert!(workspace.activate(owner));
        let mut review = tabs.unpark(owner).review.expect("parked comparison");
        assert_eq!(review.review().expect("comparison").disk(), Some("outside"));
        assert!(
            review
                .confirm_replace(workspace.active().file_source())
                .is_some()
        );
    }

    #[test]
    fn closing_a_previous_tab_does_not_strand_the_reader() {
        use pell_views::presentation::{Inspection, SourcePage, SourceSpan};
        let mut reader = Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                editable: None,
                spans: vec![SourceSpan::Text("ready".into())],
                more: false,
            })
        });
        let ticket = reader.page_id();
        let reply = reader.take_read().expect("page").execute();
        let mut workspace = Workspace::new(untitled());
        let previous = workspace.add(untitled());
        let target = workspace.add(Screen::Inspection(reader));
        assert!(workspace.activate(previous));
        workspace.begin_tab_close();
        assert!(matches!(workspace.finish_close(), CloseStep::Removed(id) if id == previous));
        // Deliver to a parked reader, after its position changed.
        let (first, _) = workspace.at(0).expect("remaining tab");
        assert!(workspace.activate(first));
        let mut tabs = Tabs::default();
        let scroll = ScrollHandle::new();
        scroll.set_offset(gpui::point(px(0.), px(-30.)));
        tabs.parked.insert(
            target,
            NativeState {
                scroll: scroll.clone(),
                ..Default::default()
            },
        );
        assert_eq!(deliver_page(&mut workspace, ticket, reply), Some(target));
        tabs.reset_scroll(target);
        assert_eq!(scroll.offset(), Default::default());
        assert!(workspace.activate(target));
        let Screen::Inspection(reader) = workspace.active() else {
            panic!("reader")
        };
        assert_eq!(reader.present().spans, &[SourceSpan::Text("ready".into())]);
    }
}
