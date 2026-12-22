//! Desktop tabs own independent presenters, undo histories and viewports.
//! Only the mounted document can receive native input or publish a save.
use super::{ButtonKind, Host, Palette, Screen, button, editor, frame, island, modal};
use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, Role, ScrollHandle, Stateful, Window, div, prelude::*,
    px,
};
use pell_views::{
    operations::{Continuation, FileCommand, FileKind, FileMenu, OpenId, PickerCompletion},
    presentation::{
        Affinity, Anchor, CloseRequest, Delivery, Selection,
        files::{FileDetails, OpenTarget, Opened, labels as text},
    },
};
use std::path::{Path, PathBuf};

struct Parked {
    id: OpenId,
    screen: Screen,
    viewport: editor::SavedViewport,
    scroll: ScrollHandle,
    failure: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct Tabs {
    pub active: usize,
    /// Identity of the mounted screen. Parked tabs carry their own.
    id: OpenId,
    others: Vec<Parked>,
    recent: Vec<PathBuf>,
    epoch: u64,
    pub menu: Option<Menu>,
    closing_one: bool,
    return_tab: Option<usize>,
    pending: Vec<usize>,
    pub pristine: bool,
}

impl Tabs {
    pub fn deliver_page(&mut self, ticket: u64, response: Delivery) {
        if let Some(tab) = self
            .others
            .iter_mut()
            .find(|t| matches!(&t.screen,Screen::Inspection(i) if i.page_id()==ticket))
            && let Screen::Inspection(i) = &mut tab.screen
            && i.deliver(response)
        {
            tab.scroll.set_offset(Default::default());
        }
    }

    pub fn active_id(&self) -> OpenId {
        self.id
    }

    /// The mounted content was replaced in place, so work addressed to the
    /// previous document must no longer resolve.
    pub fn renew_id(&mut self) {
        self.id = OpenId::new();
    }

    fn id_at(&self, slot: usize) -> OpenId {
        if slot == self.active {
            self.id
        } else {
            self.others[self.parked_index(slot)].id
        }
    }

    /// Positions are valid only until the next tab change.
    pub fn position(&self, id: OpenId) -> Option<usize> {
        (0..=self.others.len()).find(|&slot| self.id_at(slot) == id)
    }

    fn parked_index(&self, slot: usize) -> usize {
        slot - usize::from(slot > self.active)
    }

    fn unpark(&mut self, slot: usize) -> Parked {
        self.others.remove(self.parked_index(slot))
    }

    /// Park the previously mounted tab at its old position and select `slot`.
    fn park_previous(&mut self, slot: usize, tab: Parked) {
        let from = self.active;
        self.others.insert(from - usize::from(from > slot), tab);
        self.active = slot;
    }

    fn remember(&mut self, path: &Path) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(20);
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
    fn dirty(&self) -> bool {
        self.details().is_some_and(|d| d.identity.modified)
    }
}

impl Host {
    fn tab_screen(&self, slot: usize) -> &Screen {
        if slot == self.tabs.active {
            &self.screen
        } else {
            &self.tabs.others[self.tabs.parked_index(slot)].screen
        }
    }

    pub(super) fn tab_paths(&self) -> Vec<(OpenId, OpenTarget)> {
        (0..=self.tabs.others.len())
            .filter_map(|i| {
                Some((
                    self.tabs.id_at(i),
                    self.tab_screen(i).details()?.open_target()?,
                ))
            })
            .collect()
    }

    pub(super) fn remember_current(&mut self) {
        if let Some(path) = self.screen.path() {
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
        self.remember_current();
        match self.screen {
            Screen::Example(_) => self.focus_editor(window, cx),
            Screen::Inspection(_) => {
                window.focus(self.button_focus(super::inspection::LISTING, cx), cx)
            }
        }
        cx.notify();
    }

    pub(super) fn switch_tab(&mut self, slot: usize, window: &mut Window, cx: &mut Context<Self>) {
        if slot > self.tabs.others.len() || self.file_in_flight() || self.dialog.is_some() {
            return;
        }
        self.end_input(window, cx);
        if slot != self.tabs.active {
            let mut tab = self.tabs.unpark(slot);
            self.exchange(&mut tab);
            self.tabs.park_previous(slot, tab);
        }
        self.mounted(window, cx);
    }

    fn exchange(&mut self, tab: &mut Parked) {
        std::mem::swap(&mut self.tabs.id, &mut tab.id);
        std::mem::swap(&mut self.screen, &mut tab.screen);
        std::mem::swap(&mut self.scroll, &mut tab.scroll);
        std::mem::swap(&mut self.file_failure, &mut tab.failure);
        self.editor.exchange(&mut tab.viewport);
    }

    pub(super) fn add_document(
        &mut self,
        opened: Opened,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.end_input(window, cx);
        let replace = self.tabs.pristine
            && !self.screen.dirty()
            && self.screen.path().is_none()
            && self.tabs.others.is_empty();
        let mut tab = Parked {
            id: OpenId::new(),
            screen: match opened {
                Opened::Editable(p) => Screen::Example(p),
                Opened::ReadOnly(i) => Screen::Inspection(i),
            },
            viewport: Default::default(),
            scroll: ScrollHandle::new(),
            failure: None,
        };
        self.exchange(&mut tab);
        if !replace {
            self.tabs.others.insert(self.tabs.active, tab);
            self.tabs.active = self.tabs.others.len();
        }
        self.editor.reset_viewport();
        self.mounted(window, cx);
    }

    pub(super) fn begin_window_close(&mut self) {
        self.tabs.closing_one = false;
        self.tabs.return_tab = Some(self.tabs.active);
        self.tabs.pending = (0..=self.tabs.others.len())
            .rev()
            .filter(|&i| i != self.tabs.active && self.tab_screen(i).dirty())
            .collect();
    }

    pub(super) fn finish_desktop_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.tabs.closing_one) && !self.tabs.others.is_empty() {
            let next = self.tabs.active.min(self.tabs.others.len() - 1);
            self.end_input(window, cx);
            let mut next_tab = self.tabs.others.remove(next);
            self.exchange(&mut next_tab);
            self.tabs.active = next;
            self.mounted(window, cx);
        } else if let Some(slot) = self.tabs.pending.pop() {
            self.switch_tab(slot, window, cx);
            self.request_leave(Continuation::Close, None, window, cx);
        } else {
            pell_platform::close(window);
        }
    }

    pub(super) fn cancel_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.pending.clear();
        self.tabs.closing_one = false;
        if let Some(slot) = self.tabs.return_tab.take() {
            self.switch_tab(slot, window, cx);
        } else if matches!(self.screen, Screen::Example(_)) {
            self.focus_editor(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.closing_one = true;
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
    Switch(usize),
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
            && !self.file_in_flight()
            && self.file_lifecycle.review().is_none()
            && (self.tabs.menu.is_some() || self.panel.is_none())
    }
    pub(super) fn hide_desktop_menu(&mut self) {
        if self.tabs.menu.take().is_some() {
            self.tabs.epoch += 1;
            self.modal_press = None;
        }
    }
    fn tab_label(&self, slot: usize, origin: bool) -> String {
        let Some(details) = self.tab_screen(slot).details() else {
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

    pub(super) fn start_open(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                .start_picker(FileKind::Open, self.screen.file_source())
            && let Some(PickerCompletion::Job(job)) = self.file_lifecycle.picked(
                picker,
                self.screen.file_source(),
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
                let target = self.screen.file_source().target(self.file_scope());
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
            Action::Switch(i) => self.switch_tab(i, window, cx),
            Action::Close => self.close_tab(window, cx),
            Action::Heading(byte) => {
                if let Screen::Example(p) = &mut self.screen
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
        if self.file_in_flight() || self.dialog.is_some() {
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
            if !self.chrome(window).show_identity && matches!(&self.screen, Screen::Example(_)) {
                if matches!(&self.screen,Screen::Example(p) if p.can_save()) {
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
                for slot in 0..=self.tabs.others.len() {
                    if page == Page::Tabs || self.tab_screen(slot).dirty() {
                        row(self.tab_label(slot, true), Action::Switch(slot));
                    }
                }
                if page == Page::Tabs {
                    row(text::CLOSE_TAB.into(), Action::Close);
                }
            }
            Page::Outline => {
                if let Screen::Example(p) = &self.screen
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
        if self.dialog.is_some() || self.panel.is_some() || self.file_in_flight() {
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
            let n = self.tabs.others.len() + 1;
            let delta = if m.shift { n - 1 } else { 1 };
            self.switch_tab((self.tabs.active + delta) % n, window, cx);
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
                let selected=matches!(action,Action::Switch(slot) if *slot==self.tabs.active)||matches!(action,Action::Page(page) if *page==menu.page);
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
        let count = self.tabs.others.len() + 1;
        let active = self.tabs.active;
        let disabled = self.file_in_flight() || self.panel.is_some();
        let labels: Vec<_> = (0..count).map(|i| self.tab_label(i, false)).collect();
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
                for (i, label) in labels.into_iter().enumerate() {
                    if !all && i != active {
                        continue;
                    }
                    strip = strip.child(
                        control(3 + i, label.clone(), Action::Switch(i), i == active)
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

    #[test]
    fn open_identity_follows_tabs_and_retires_with_the_document() {
        let mut tabs = Tabs::default();
        let first = tabs.active_id();
        let [second, third] = [OpenId::new(), OpenId::new()];
        for id in [second, third] {
            tabs.others.push(Parked {
                id,
                screen: Screen::Example(pell_views::presentation::Presenter::untitled()),
                scroll: ScrollHandle::new(),
                viewport: Default::default(),
                failure: None,
            });
        }
        // Mirror the identity half of the host exchange, which needs a window.
        let switch = |tabs: &mut Tabs, slot| {
            let mut tab = tabs.unpark(slot);
            std::mem::swap(&mut tabs.id, &mut tab.id);
            tabs.park_previous(slot, tab);
        };
        for slot in [2, 0, 1] {
            switch(&mut tabs, slot);
            assert_eq!(tabs.active_id(), [first, second, third][slot]);
            for (at, id) in [first, second, third].into_iter().enumerate() {
                assert_eq!(tabs.position(id), Some(at));
            }
        }

        // Removing an earlier tab moves the target. Its identity still resolves.
        tabs.unpark(0);
        tabs.active = 0;
        assert_eq!(tabs.position(first), None);
        assert_eq!(tabs.position(second), Some(0));
        assert_eq!(tabs.position(third), Some(1));

        // Replacing content at the same position must not inherit its identity.
        tabs.renew_id();
        assert_eq!(tabs.position(second), None);
        assert_eq!(tabs.position(tabs.active_id()), Some(0));
        assert_eq!(tabs.position(third), Some(1));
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
        let parked = |screen| Parked {
            id: OpenId::new(),
            screen,
            scroll: ScrollHandle::new(),
            viewport: Default::default(),
            failure: None,
        };
        let mut tabs = Tabs::default();
        tabs.others.push(parked(Screen::Example(
            pell_views::presentation::Presenter::untitled(),
        )));
        tabs.others.push(parked(Screen::Inspection(reader)));
        tabs.others.remove(0);
        tabs.deliver_page(ticket, reply);
        let Screen::Inspection(reader) = &tabs.others[0].screen else {
            panic!("reader")
        };
        assert_eq!(reader.present().spans, &[SourceSpan::Text("ready".into())]);
    }
}
