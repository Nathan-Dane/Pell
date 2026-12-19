//! Files scopes and the temporary menus for synthetic workspace documents.

use super::{
    Action, Destination, DocumentId, Key, PanelMode, Scene, Workspace, glyph::Glyph, library,
};
use crate::{ButtonKind, Host, controls, field::TextField, modal, surfaces};
use gpui::{
    Context, Div, Entity, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point,
    Role, ScrollHandle, Stateful, Window, canvas, div, point, prelude::*, px,
};
use library::{Command, Effect, OpenRequest, OpenResult, Section, Target, en};
use pell_views::presentation::field::Field;
use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

#[derive(Clone)]
pub(super) enum FilesCommand {
    Section(Section),
    Context(Target, Point<Pixels>, Option<Pixels>),
    Run(Target, Command),
    Dismiss,
    Close,
    Scenario(bool),
    Retry,
}

enum Work {
    Open(OpenRequest),
    Listing(Arc<()>, bool),
}

#[derive(Default)]
enum ListingState {
    #[default]
    Ready,
    Pending(Arc<()>),
    Failed,
}

enum PopupKind {
    Row(library::Menu),
    File(library::Menu),
}

pub(super) struct Popup {
    origin: Key,
    invoker_top: Option<Pixels>,
    anchor: Point<Pixels>,
    kind: PopupKind,
}

impl Popup {
    fn placement_anchor(&self, strip: Point<Pixels>) -> (Point<Pixels>, Option<Pixels>) {
        if self.origin == Key::Files && matches!(self.kind, PopupKind::File(_)) {
            (strip + point(px(0.), px(6.)), None)
        } else {
            let mut below = self.anchor;
            if self.invoker_top.is_some() {
                below.y = match self.origin {
                    Key::Tab(_) => (below.y + px(8.)).max(strip.y),
                    Key::Row(_) => below.y + px(6.),
                    _ => below.y,
                };
            }
            (below, self.invoker_top)
        }
    }
}

pub(super) struct FilesState {
    pub(super) library: library::Library,
    pub(super) section: Section,
    pub(super) popup: Option<Popup>,
    pub(super) field: Option<Entity<TextField>>,
    listing: ListingState,
    work: Option<Work>,
    deferred: Vec<OpenRequest>,
    scroll: ScrollHandle,
    reset_field: bool,
}

impl Default for FilesState {
    fn default() -> Self {
        Self {
            library: library::Library::default(),
            section: Section::OpenTabs,
            popup: None,
            field: None,
            listing: ListingState::Ready,
            work: None,
            deferred: Vec::new(),
            scroll: ScrollHandle::new(),
            reset_field: false,
        }
    }
}

impl FilesState {
    pub(super) fn reset_library(&mut self) {
        self.library = library::Library::default();
        self.section = Section::OpenTabs;
        self.popup = None;
        self.listing = ListingState::Ready;
        self.work = None;
        self.deferred.clear();
        self.reset_field = true;
    }

    pub(super) fn status(&self) -> Option<(&'static str, bool)> {
        match self.listing {
            ListingState::Ready => None,
            ListingState::Pending(_) => Some((en::FILES_LOADING, false)),
            ListingState::Failed => Some((en::FILES_FAILED, true)),
        }
    }

    fn load_listing(&mut self, fail: bool) {
        let token = Arc::new(());
        self.listing = ListingState::Pending(token.clone());
        self.work = Some(Work::Listing(token, fail));
    }

    fn complete_listing(&mut self, token: &Arc<()>, fail: bool) -> bool {
        if !matches!(&self.listing, ListingState::Pending(current) if Arc::ptr_eq(current, token)) {
            return false;
        }
        self.listing = if fail {
            ListingState::Failed
        } else {
            ListingState::Ready
        };
        true
    }
}

impl Workspace {
    pub(super) fn invalidate_file_targets(&mut self) {
        self.file_state
            .library
            .invalidate_targets(&self.documents.view());
    }

    pub(super) fn file_key_visible(&self, key: Key) -> bool {
        if self.overflow || self.files.mode == PanelMode::Closed {
            return true;
        }
        let (id, command) = match key {
            Key::Row(id) => (id, None),
            Key::Close(id) => (id, Some(Command::Close)),
            Key::FilePin(id) => (id, Some(Command::TogglePin)),
            Key::FileRetry(id) => (id, Some(Command::Open)),
            Key::FilesRetry => return matches!(self.file_state.listing, ListingState::Failed),
            _ => return true,
        };
        self.file_state
            .library
            .listing(&self.documents.view(), self.file_state.section)
            .files
            .iter()
            .any(|file| {
                file.row.id == id
                    && match command {
                        Some(Command::Close) => file.open,
                        Some(Command::Open) => {
                            matches!(file.status, Some(library::FileStatus::Failed { .. }))
                        }
                        _ => true,
                    }
            })
    }

    pub(super) fn files_sheet_keys(&self) -> Vec<Key> {
        let listing = self
            .file_state
            .library
            .listing(&self.documents.view(), self.file_state.section);
        [Key::Recovery, Key::DismissFiles, Key::FilesFilter]
            .into_iter()
            .chain(Section::ALL.map(Key::FilesSection))
            .chain(
                matches!(self.file_state.listing, ListingState::Failed).then_some(Key::FilesRetry),
            )
            .chain(listing.files.into_iter().flat_map(|file| {
                let id = file.row.id;
                [
                    Some(Key::Row(id)),
                    Some(Key::FilePin(id)),
                    file.open.then_some(Key::Close(id)),
                    matches!(file.status, Some(library::FileStatus::Failed { .. }))
                        .then_some(Key::FileRetry(id)),
                ]
                .into_iter()
                .flatten()
            }))
            .chain(
                self.documents
                    .view()
                    .rows()
                    .is_empty()
                    .then_some(Key::FilesReset),
            )
            .chain(self.sheet_footer_keys())
            .collect()
    }

    pub(super) fn file_popup_keys(&self) -> Vec<Key> {
        let Some(popup) = &self.file_state.popup else {
            return Vec::new();
        };
        match &popup.kind {
            PopupKind::Row(menu) => menu
                .items
                .iter()
                .filter_map(|item| match item {
                    library::MenuItem::Action { command, .. } => Some(Key::Context(*command)),
                    library::MenuItem::Rule => None,
                })
                .collect(),
            PopupKind::File(_) => vec![Key::FileClose],
        }
    }

    pub(super) fn change_files(&mut self, action: FilesCommand, origin: Key) -> bool {
        match action {
            FilesCommand::Section(section) => {
                self.file_state.section = section;
                self.file_state.library.retarget();
                self.file_state.library.retain_focus();
                self.files.scroll.set_offset(point(px(0.), px(0.)));
                self.pending = Some(Destination::Control(origin));
            }
            FilesCommand::Context(target, anchor, invoker_top) => {
                let (Key::Tab(id) | Key::Row(id)) = origin else {
                    return false;
                };
                if self.overflow || !self.file_key_visible(origin) {
                    return false;
                }
                let view = self.documents.view();
                let Some(row) = self.file_state.library.current_row(&view, &target) else {
                    return false;
                };
                if row.id != id {
                    return false;
                }
                let Some(menu) = self.file_state.library.menu(&view, id) else {
                    return false;
                };
                self.file_state.library.retain_focus();
                self.file_state.popup = Some(Popup {
                    origin,
                    invoker_top,
                    anchor,
                    kind: PopupKind::Row(menu),
                });
                self.file_state.scroll.set_offset(point(px(0.), px(0.)));
                self.pending = Some(Destination::Control(Key::Context(Command::Open)));
            }
            FilesCommand::Dismiss => {
                let Some(popup) = self.file_state.popup.take() else {
                    return false;
                };
                self.pending = Some(if popup.origin == Key::Files {
                    Destination::AfterFiles
                } else {
                    Destination::Control(popup.origin)
                });
            }
            FilesCommand::Close => {
                let Some(Popup {
                    kind: PopupKind::File(menu),
                    ..
                }) = &self.file_state.popup
                else {
                    return false;
                };
                return self.change_files(
                    FilesCommand::Run(menu.target.clone(), Command::Close),
                    origin,
                );
            }
            FilesCommand::Run(target, command) => {
                let popup = self.file_state.popup.take();
                let invoker = popup.as_ref().map_or(origin, |popup| popup.origin);
                let effect =
                    self.file_state
                        .library
                        .apply(&self.documents.view(), &target, command);
                if effect.is_none() && popup.is_none() {
                    return false;
                }
                self.pending = Some(Destination::Control(invoker));
                match effect {
                    Some(Effect::Load(request)) => self.file_state.work = Some(Work::Open(request)),
                    Some(Effect::Open { .. }) => {
                        unreachable!("only a load completion opens a sample")
                    }
                    Some(Effect::Activate { id, decision }) => {
                        if self.files.mode == PanelMode::Sheet {
                            self.files_open = false;
                            self.pending = Some(Destination::AfterFiles);
                        }
                        if let Some(decision) = decision {
                            if !self.documents.activate(decision) {
                                return false;
                            }
                            self.invalidate_file_targets();
                        }
                        if self.files_open || !matches!(invoker, Key::Row(_)) {
                            self.pending =
                                Some(Destination::Document(super::Focus::Row(id), invoker));
                        }
                    }
                    Some(Effect::Close(decision)) => {
                        self.pending = None;
                        return self.change(Action::Decide(decision), invoker);
                    }
                    Some(Effect::FileOptions { id }) => {
                        let view = self.documents.view();
                        let is_open = view.rows().iter().any(|row| row.id == id);
                        if is_open {
                            if let Some(switch) = view.switch(id)
                                && !self.documents.activate(switch)
                            {
                                return false;
                            }
                        } else if !self.documents.open_sample(id, true) {
                            return false;
                        }
                        self.invalidate_file_targets();
                        let view = self.documents.view();
                        if view.active() != Some(id) {
                            return false;
                        }
                        let Some(menu) = self.file_state.library.menu(&view, id) else {
                            return false;
                        };
                        let invoker = if self.files.mode == PanelMode::Sheet {
                            self.files_open = false;
                            Key::Files
                        } else {
                            invoker
                        };
                        let (anchor, invoker_top) = popup
                            .map_or((point(px(10.), px(100.)), None), |popup| {
                                (popup.anchor, popup.invoker_top)
                            });
                        self.file_state.popup = Some(Popup {
                            origin: invoker,
                            invoker_top,
                            anchor,
                            kind: PopupKind::File(menu),
                        });
                        self.file_state.scroll.set_offset(point(px(0.), px(0.)));
                        self.pending = Some(Destination::Control(Key::FileClose));
                    }
                    Some(Effect::PinChanged { .. }) | None => {}
                }
            }
            FilesCommand::Scenario(fail) => {
                self.sample_commands = false;
                self.files_open = true;
                self.search.active_side = super::panels::Side::Leading;
                self.search.suspend_files_sheet = false;
                self.file_state.library.retain_focus();
                self.file_state.library.retarget();
                self.file_state.load_listing(fail);
                self.pending = Some(Destination::Files);
            }
            FilesCommand::Retry => {
                if !matches!(self.file_state.listing, ListingState::Failed) {
                    return false;
                }
                self.file_state.load_listing(false);
                self.pending = Some(Destination::Files);
            }
        }
        true
    }

    pub(super) fn complete_file_open(&mut self, request: &OpenRequest, result: OpenResult) -> bool {
        let Some(Effect::Open { row, activate }) =
            self.file_state
                .library
                .complete_open(&self.documents.view(), request, result)
        else {
            return false;
        };
        if !self.documents.open_sample(row.id, activate) {
            return false;
        }
        self.invalidate_file_targets();
        if activate {
            if self.files.mode == PanelMode::Sheet {
                self.files_open = false;
                self.pending = Some(Destination::AfterFiles);
            } else if self.file_key_visible(Key::Row(row.id)) {
                self.pending = Some(Destination::Document(
                    super::Focus::Row(row.id),
                    Key::Row(row.id),
                ));
            } else {
                self.pending = Some(Destination::Files);
            }
        }
        true
    }

    fn file_open_blocked(&self) -> bool {
        self.recovery_open
            || self.file_state.popup.is_some()
            || self.documents.view().close_confirmation().is_some()
    }

    fn deliver_file_open(&mut self, request: OpenRequest) -> bool {
        if self.file_open_blocked() {
            self.file_state.deferred.push(request);
            return false;
        }
        self.complete_file_open(&request, OpenResult::Ready)
    }

    pub(super) fn resume_file_opens(&mut self) {
        if self.file_open_blocked() {
            return;
        }
        for request in std::mem::take(&mut self.file_state.deferred) {
            self.complete_file_open(&request, OpenResult::Ready);
        }
    }

    pub(super) fn scroll_file_popup(&self, key: Key) {
        let Some(popup) = &self.file_state.popup else {
            return;
        };
        let index = match &popup.kind {
            PopupKind::Row(menu) => menu.items.iter().position(|item| {
                matches!(item, library::MenuItem::Action { command, .. } if Key::Context(*command) == key)
            }).map(|index| 2 + index),
            PopupKind::File(_) => Some(3),
        };
        if let Some(index) = index {
            self.file_state.scroll.scroll_to_item(index);
        }
    }

    pub(super) fn schedule_files_work(&mut self, window: &Window, cx: &Context<Host>) {
        let Some(work) = self.file_state.work.take() else {
            return;
        };
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            let delay = match &work {
                Work::Open(_) => 250,
                Work::Listing(_, _) => 1500,
            };
            executor.timer(Duration::from_millis(delay)).await;
            let _ = host.update_in(cx, |host, window, cx| {
                let Some(scene) = host.workspace.as_mut() else {
                    return;
                };
                match work {
                    Work::Open(request) => {
                        if !scene.deliver_file_open(request) {
                            return;
                        }
                        scene.sync_row_focus(cx);
                        scene.bind_finder(false, window, cx);
                        scene.sync_files_field(window, cx);
                    }
                    Work::Listing(token, fail) => {
                        if !scene.file_state.complete_listing(&token, fail) {
                            return;
                        }
                    }
                }
                scene.epoch += 1;
                scene.interrupt_drag(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn sync_files_field(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        let reset = std::mem::take(&mut self.file_state.reset_field);
        if (!self.files_open || reset)
            && let Some(field) = self.file_state.field.take()
        {
            field.update(cx, |field, cx| field.retire(window, cx));
            self.focus.remove(&Key::FilesFilter);
        }
        if !self.files_open || self.file_state.field.is_some() {
            return;
        }
        let Ok(model) = Field::new(self.file_state.library.filter(), 256) else {
            return;
        };
        let entity = cx.new(|cx| TextField::new(model, window, cx));
        cx.subscribe_in(&entity, window, |host, emitter, event, window, cx| {
            use crate::field::Event;
            if !host.showing_workspace() {
                return;
            }
            let Some(scene) = host.workspace.as_mut() else {
                return;
            };
            let epoch = scene.epoch;
            if scene.file_state.field.as_ref() != Some(emitter)
                || !scene.accepts(epoch, Key::FilesFilter)
            {
                return;
            }
            match event {
                Event::Change(value) if emitter.read(cx).submittable() == Some(value.as_str()) => {
                    scene.file_state.library.set_filter(value);
                    scene.files.scroll.set_offset(point(px(0.), px(0.)));
                    scene.epoch += 1;
                    scene.clear_press();
                    cx.notify();
                }
                Event::Escape => {
                    host.workspace_action(epoch, Key::FilesFilter, Action::DismissFiles, window, cx)
                }
                _ => {}
            }
        })
        .detach();
        self.focus
            .insert(Key::FilesFilter, entity.read(cx).focus().clone());
        self.file_state.field = Some(entity);
    }
}

impl Host {
    fn file_menu_arrow(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scene) = self
            .workspace
            .as_ref()
            .filter(|scene| scene.file_state.popup.is_some())
        else {
            return;
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let keys = scene.file_popup_keys();
        let key = match event.keystroke.key.as_str() {
            "up" => super::cycle_focus(&keys, scene.focused_key(window), true),
            "down" => super::cycle_focus(&keys, scene.focused_key(window), false),
            "home" => keys[0],
            "end" => keys[keys.len() - 1],
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        self.tab_navigation = true;
        scene.scroll_file_popup(key);
        window.focus(&scene.focus[&key], cx);
        cx.notify();
    }
}

fn context_glyph(key: Key) -> Glyph {
    match key {
        Key::Context(Command::Open) => Glyph::Folder,
        Key::Context(Command::TogglePin) => Glyph::Ribbon,
        Key::Context(Command::FileOptions) => Glyph::Note,
        _ => Glyph::Close,
    }
}

fn menu_text_height(
    window: &Window,
    text: &str,
    width: Pixels,
    line_height: Pixels,
    size: f32,
    weight: FontWeight,
) -> Pixels {
    let mut run = window.text_style().to_run(text.len());
    run.font.weight = weight;
    window
        .text_system()
        .shape_text(text.to_owned().into(), px(size), &[run], Some(width), None)
        .map_or(line_height, |lines| {
            lines.iter().map(|line| line.size(line_height).height).sum()
        })
}

fn menu_top(
    below: Pixels,
    invoker_top: Option<Pixels>,
    top: Pixels,
    bottom: Pixels,
    height: Pixels,
) -> Pixels {
    let last_top = (bottom - height).max(top);
    if below <= last_top {
        below.max(top)
    } else if let Some(above) = invoker_top
        .map(|row_top| row_top - px(4.) - height)
        .filter(|above| *above >= top)
    {
        above
    } else {
        last_top
    }
}

impl Scene<'_, '_> {
    pub(super) fn context_label(
        &self,
        label: Stateful<Div>,
        key: Key,
        id: DocumentId,
    ) -> Stateful<Div> {
        if self.passive || self.scene.overflow || !self.scene.accepts(self.scene.epoch, key) {
            return label;
        }
        let Some(menu) = self
            .scene
            .file_state
            .library
            .menu(&self.scene.documents.view(), id)
        else {
            return label;
        };
        let epoch = self.scene.epoch;
        let pointer_target = menu.target.clone();
        let focus = self.scene.focus[&key].clone();
        let anchor = Rc::new(Cell::new((point(px(10.), px(100.)), px(100.))));
        let layout_anchor = anchor.clone();
        let pointer_anchor = anchor.clone();
        label
            .aria_keyshortcuts(if matches!(key, Key::Tab(_)) {
                "ContextMenu Shift+F10 Alt+ArrowLeft Alt+ArrowRight Delete"
            } else {
                "ContextMenu Shift+F10"
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        layout_anchor.set((
                            bounds.origin + point(px(0.), bounds.size.height),
                            bounds.top(),
                        ))
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_mouse_down(
                MouseButton::Right,
                self.cx
                    .listener(move |host, event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        controls::clear_focus_cues(host, event, window, cx);
                        let (bottom, top) = pointer_anchor.get();
                        host.workspace_action(
                            epoch,
                            key,
                            Action::Files(FilesCommand::Context(
                                pointer_target.clone(),
                                point(event.position.x, bottom.y),
                                Some(top),
                            )),
                            window,
                            cx,
                        );
                    }),
            )
            .on_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, cx| {
                        let m = event.keystroke.modifiers;
                        let context_key = match event.keystroke.key.as_str() {
                            "contextmenu" | "menu" | "apps" => !m.modified(),
                            "f10" => m.shift && !m.alt && !m.control && !m.platform,
                            _ => false,
                        };
                        if !context_key || !focus.is_focused(window) {
                            return;
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held {
                            host.tab_navigation = true;
                            let (bottom, top) = anchor.get();
                            host.workspace_action(
                                epoch,
                                key,
                                Action::Files(FilesCommand::Context(
                                    menu.target.clone(),
                                    bottom,
                                    Some(top),
                                )),
                                window,
                                cx,
                            );
                        }
                    }),
            )
    }

    pub(super) fn file_popup(
        &self,
        root: Stateful<Div>,
        top: Pixels,
        strip_anchor: Point<Pixels>,
        window: &Window,
    ) -> Stateful<Div> {
        let Some(popup) = self
            .scene
            .file_state
            .popup
            .as_ref()
            .filter(|_| !self.passive)
        else {
            return root;
        };
        let style = self.menu_style;
        let viewport = window.viewport_size();
        let edge = px(10.);
        let width = px(if matches!(popup.kind, PopupKind::Row(_)) {
            220.
        } else {
            248.
        })
        .min((viewport.width - 2. * edge).max(px(0.)));
        let (menu, file) = match &popup.kind {
            PopupKind::Row(menu) => (menu, false),
            PopupKind::File(menu) => (menu, true),
        };
        let view = self.scene.documents.view();
        let document = self
            .scene
            .file_state
            .library
            .current_row(&view, &menu.target);
        let recovered = document.is_some_and(|row| row.recovery().is_some());
        let origin = document
            .filter(|row| {
                recovered || file || self.scene.file_state.library.has_duplicate(&view, *row)
            })
            .map(|row| {
                if recovered {
                    row.details()
                } else {
                    row.parent.to_owned()
                }
            });
        let state = document.filter(|_| file && !recovered).map(|row| {
            if row.modified {
                en::MODIFIED
            } else {
                en::OPEN_STATE
            }
        });
        let inset = px(
            surfaces::recipe(self.p, pell_design::appearance::SurfaceRole::Menu)
                .geometry
                .inset,
        );
        let label_width = (width - 2. * inset - px(16.)).max(px(1.));
        let title = if file {
            menu.filename.to_owned()
        } else {
            let (stem, extension) = super::strip::filename_parts(menu.filename);
            modal::filename::fit_middle(stem, extension, f32::from(label_width), |text| {
                modal::filename::measure_at(window, text, 12., true)
            })
        };
        let title_height = if file {
            menu_text_height(
                window,
                &title,
                label_width,
                px(16.),
                12.,
                FontWeight::SEMIBOLD,
            )
        } else {
            px(16.)
        };
        let metadata = [
            origin,
            (file && !recovered).then(|| en::SAMPLE_ORIGIN.to_owned()),
            state.map(str::to_owned),
        ];
        let metadata_height = metadata
            .iter()
            .flatten()
            .map(|line| {
                menu_text_height(window, line, label_width, px(16.), 12., FontWeight::NORMAL)
            })
            .sum::<Pixels>();
        let action_height = |label, glyph| {
            let width =
                (label_width - glyph - px(pell_design::appearance::MENU_ROW_PADDING)).max(px(1.));
            style.row_height.max(
                menu_text_height(
                    window,
                    label,
                    width,
                    px(controls::MENU_LINE_HEIGHT),
                    pell_design::LABEL_SIZE,
                    FontWeight::NORMAL,
                ) + px(8.),
            )
        };
        let rule = px(pell_design::appearance::MENU_GROUP_GAP);
        let actions = if file {
            rule + action_height(en::CLOSE, px(10.))
        } else {
            menu.items
                .iter()
                .map(|item| match item {
                    library::MenuItem::Action { label, command } => {
                        action_height(label, px(context_glyph(Key::Context(*command)).size()))
                    }
                    library::MenuItem::Rule => rule,
                })
                .sum()
        };
        let required = 2. * inset
            + px(8.)
            + title_height
            + metadata_height
            + if metadata_height > px(0.) {
                px(4.)
            } else {
                px(0.)
            }
            + actions
            + px(2.);
        let (anchor, invoker_top) = popup.placement_anchor(strip_anchor);
        // The row popup can flip into the space alongside the header. The
        // document popup stays under the strip after a sheet goes away.
        let top = if file { top + edge } else { edge };
        let bottom = viewport.height - edge;
        let clearance = required.min((bottom - top).max(px(0.)));
        let x = anchor
            .x
            .max(edge)
            .min((viewport.width - edge - width).max(edge));
        let y = menu_top(anchor.y, invoker_top, top, bottom, clearance);
        let row = |key, label: &'static str, command| {
            self.action(
                controls::styled_menu_row(
                    self.keyboard,
                    self.cx,
                    style,
                    label,
                    label,
                    ButtonKind::Quiet,
                    &self.scene.focus[&key],
                )
                .role(Role::MenuItem)
                .child(context_glyph(key).element())
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .child(gpui::Text::new_inaccessible(label.into())),
                ),
                key,
                Action::Files(command),
            )
        };
        let card = modal::menu_card("workspace-file-menu", self.p)
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .max_h(clearance)
            .when(required > clearance, |card| {
                card.track_scroll(&self.scene.file_state.scroll)
            })
            .occlude()
            .role(Role::Dialog)
            .capture_key_down(self.cx.listener(|host, event: &KeyDownEvent, window, cx| {
                host.file_menu_arrow(event, window, cx);
            }))
            .aria_label(if file {
                en::file_menu_name(&menu.accessible_name)
            } else {
                menu.accessible_name.clone()
            })
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui::rgb(self.p.quiet))
                    .when(file, |title| title.whitespace_normal())
                    .when(!file, |title| title.whitespace_nowrap())
                    .child(title),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(8.))
                    .when(metadata_height > px(0.), |header| header.pb(px(4.)))
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .whitespace_normal()
                    .text_color(gpui::rgb(self.p.quiet))
                    .children(metadata.into_iter().flatten().map(|line| div().child(line))),
            );
        let card = if file {
            card.child(modal::menu_rule(self.p)).child(row(
                Key::FileClose,
                en::CLOSE,
                FilesCommand::Close,
            ))
        } else {
            card.children(menu.items.iter().map(|item| {
                match item {
                    library::MenuItem::Action { label, command } => row(
                        Key::Context(*command),
                        label,
                        FilesCommand::Run(menu.target.clone(), *command),
                    )
                    .into_any_element(),
                    library::MenuItem::Rule => modal::menu_rule(self.p).into_any_element(),
                }
            }))
        };
        let dismiss = Action::Files(FilesCommand::Dismiss);
        self.with_escape(
            root.child(self.popup_backdrop(px(0.), Key::ContextDismiss, dismiss.clone()))
                .child(card),
            Key::ContextDismiss,
            dismiss,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Collection, Sample};
    use super::*;
    use DocumentId::{HarborNotes, IslandNotes, Survey};

    fn intent(scene: &Workspace, id: DocumentId, command: Command) -> Action {
        let target = scene
            .file_state
            .library
            .menu(&scene.documents.view(), id)
            .expect("sample row")
            .target;
        Action::Files(FilesCommand::Run(target, command))
    }

    fn queued_open(scene: &mut Workspace, id: DocumentId) -> OpenRequest {
        assert!(scene.change(intent(scene, id, Command::Open), Key::Row(id)));
        let Some(Work::Open(request)) = scene.file_state.work.take() else {
            panic!("expected pending sample open");
        };
        request
    }

    #[test]
    fn late_open_inserts_once_without_replacing_navigation_focus() {
        let mut scene = Workspace::with_focus(Default::default());
        let first = queued_open(&mut scene, IslandNotes);
        let second = queued_open(&mut scene, Survey);

        assert!(scene.complete_file_open(&second, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(Survey));
        let close = intent(&scene, HarborNotes, Command::Close);
        assert!(scene.change(close, Key::Tab(HarborNotes)));
        scene.pending = None;

        assert!(scene.complete_file_open(&first, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(Survey));
        assert!(scene.pending.is_none());
        assert!(!scene.complete_file_open(&first, OpenResult::Ready));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == IslandNotes && !row.modified)
        );
    }

    #[test]
    fn pending_file_open_cannot_take_focus_from_a_copy_restored_during_recovery() {
        use pell_views::patterns::{Action as RecoveryAction, DraftId, Example, Sample};

        let mut scene = Workspace::with_focus(Default::default());
        let request = queued_open(&mut scene, IslandNotes);
        scene.begin_recovery();
        assert!(!scene.deliver_file_open(request.clone()));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        let mut example = Example::new(Sample::Recovery);
        let restore = example
            .view()
            .expect("Recovery choices")
            .choices
            .into_iter()
            .find(|choice| choice.decision.id() == RecoveryAction::RestoreCopy(DraftId::Harbor))
            .expect("Harbor restore choice")
            .decision;
        let Some(super::super::Focus::Row(copy)) = scene.restore_draft(0, &mut example, &restore)
        else {
            panic!("restored copy");
        };
        scene.end_recovery(Some(copy));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == IslandNotes)
        );
        assert_eq!(scene.documents.view().active(), Some(copy));
        assert!(
            matches!(scene.pending, Some(Destination::Document(super::super::Focus::Row(id), Key::Tab(tab))) if id == copy && tab == copy)
        );
        assert!(!scene.deliver_file_open(request));
    }

    #[test]
    fn opening_context_is_quiet_and_file_options_switches_before_the_dirty_guard() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.documents = Collection::new(Sample::Many);
        scene.files_open = true;
        scene.files.mode = PanelMode::Sheet;
        let view = scene.documents.view();
        let target = scene
            .file_state
            .library
            .menu(&view, IslandNotes)
            .expect("dirty duplicate")
            .target;
        let origin = Key::Row(IslandNotes);
        assert!(scene.change(
            Action::Files(FilesCommand::Context(
                target,
                point(px(0.), px(0.)),
                Some(px(0.))
            )),
            origin
        ));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        assert!(!scene.accepts(scene.epoch, Key::DismissFiles));
        assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
        assert!(matches!(scene.pending, Some(Destination::Control(key)) if key == origin));

        assert!(scene.change(intent(&scene, IslandNotes, Command::FileOptions), origin));
        assert_eq!(scene.documents.view().active(), Some(IslandNotes));
        assert!(!scene.files_open);
        assert_eq!(scene.file_popup_keys(), [Key::FileClose]);
        let popup = scene.file_state.popup.as_ref().expect("File options popup");
        let strip = point(px(88.), px(48.));
        let (anchor, invoker_top) = popup.placement_anchor(strip);
        assert_eq!(anchor, point(px(88.), px(54.)));
        assert_eq!(invoker_top, None);
        assert_eq!(
            menu_top(anchor.y, invoker_top, px(10.), px(410.), px(140.)),
            px(54.)
        );
        assert!(scene.change(Action::Files(FilesCommand::Close), Key::FileClose));
        assert_eq!(
            scene
                .documents
                .view()
                .close_confirmation()
                .expect("dirty guard")
                .row
                .id,
            IslandNotes
        );
    }

    fn harbor_context(scene: &mut Workspace) {
        let target = scene
            .file_state
            .library
            .menu(&scene.documents.view(), HarborNotes)
            .expect("Harbor row")
            .target;
        assert!(scene.change(
            Action::Files(FilesCommand::Context(
                target,
                point(px(0.), px(130.)),
                Some(px(96.))
            )),
            Key::Row(HarborNotes),
        ));
    }

    fn popup_target(scene: &Workspace) -> Target {
        let popup = scene.file_state.popup.as_ref().expect("open popup");
        match &popup.kind {
            PopupKind::Row(menu) | PopupKind::File(menu) => menu.target.clone(),
        }
    }

    #[test]
    fn delayed_open_waits_for_row_menu_pin_or_dismiss_and_keeps_its_invoker() {
        for pin in [false, true] {
            let mut scene = Workspace::with_focus(Default::default());
            scene.files_open = true;
            scene.files.mode = PanelMode::Dock;
            let pending = queued_open(&mut scene, IslandNotes);
            harbor_context(&mut scene);
            let captured = popup_target(&scene);

            assert!(!scene.deliver_file_open(pending));
            scene.resume_file_opens();
            assert_eq!(scene.documents.view().rows().len(), 1);
            assert!(
                scene
                    .file_state
                    .library
                    .current_row(&scene.documents.view(), &captured)
                    .is_some()
            );
            if pin {
                assert!(scene.change(
                    Action::Files(FilesCommand::Run(captured, Command::TogglePin)),
                    Key::Context(Command::TogglePin)
                ));
                assert!(scene.file_state.library.pinned(HarborNotes));
            } else {
                assert!(scene.change(Action::Files(FilesCommand::Dismiss), Key::ContextDismiss));
            }
            scene.resume_file_opens();
            assert!(scene.file_state.popup.is_none());
            assert!(matches!(
                scene.pending,
                Some(Destination::Control(Key::Row(HarborNotes)))
            ));
            assert_eq!(scene.documents.view().active(), Some(HarborNotes));
            assert!(
                scene
                    .documents
                    .view()
                    .rows()
                    .iter()
                    .any(|row| row.id == IslandNotes)
            );
        }
    }

    #[test]
    fn delayed_open_waits_through_file_options_and_its_dirty_close() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.files_open = true;
        scene.files.mode = PanelMode::Dock;
        scene
            .documents
            .update_harbor_modified("Changed Harbor sample");
        let pending = queued_open(&mut scene, IslandNotes);
        harbor_context(&mut scene);
        assert!(scene.change(
            Action::Files(FilesCommand::Run(
                popup_target(&scene),
                Command::FileOptions
            )),
            Key::Context(Command::FileOptions),
        ));
        assert!(!scene.deliver_file_open(pending));
        scene.resume_file_opens();
        let harbor = scene
            .file_state
            .library
            .current_row(&scene.documents.view(), &popup_target(&scene))
            .expect("current File metadata");
        assert!(harbor.modified);
        assert_eq!(harbor.id, HarborNotes);
        assert!(scene.change(Action::Files(FilesCommand::Close), Key::FileClose));
        scene.resume_file_opens();
        assert_eq!(scene.documents.view().rows().len(), 1);
        let cancel = scene
            .documents
            .view()
            .close_confirmation()
            .expect("guarded Harbor close")
            .cancel;
        assert!(scene.change(Action::Decide(cancel), Key::Cancel));
        scene.resume_file_opens();
        assert!(matches!(
            scene.pending,
            Some(Destination::Document(
                super::super::Focus::Row(HarborNotes),
                Key::Row(HarborNotes)
            ))
        ));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        assert!(
            scene
                .documents
                .view()
                .rows()
                .iter()
                .any(|row| row.id == IslandNotes)
        );
    }

    #[test]
    fn keyboard_menu_leaves_clearance_below_or_above_the_invoking_row() {
        let top = px(10.);
        let bottom = px(390.);
        let height = px(142.);
        assert_eq!(
            menu_top(px(134.), Some(px(96.)), top, bottom, height),
            px(134.)
        );
        assert_eq!(
            menu_top(px(336.), Some(px(296.)), top, bottom, height),
            px(150.)
        );
    }

    #[test]
    fn roomy_menus_clear_the_tab_strip_and_files_rows() {
        let scene = Workspace::with_focus(Default::default());
        let view = scene.documents.view();
        let tile = |origin, bottom, top, file| {
            let menu = scene
                .file_state
                .library
                .menu(&view, HarborNotes)
                .expect("sample menu");
            Popup {
                origin,
                anchor: point(px(16.), bottom),
                invoker_top: Some(top),
                kind: if file {
                    PopupKind::File(menu)
                } else {
                    PopupKind::Row(menu)
                },
            }
        };
        let physical = |value: f32| px(value * 96. / 110.);
        let strip = point(px(88.), physical(61.));
        let tab = tile(Key::Tab(HarborNotes), physical(52.5), physical(17.), false);
        let (below, top) = tab.placement_anchor(strip);
        let y = menu_top(below.y, top, px(10.), physical(610.), physical(200.));
        assert!(y >= physical(61.));

        for file in [false, true] {
            let row = tile(Key::Row(HarborNotes), physical(288.), physical(251.), file);
            let (below, top) = row.placement_anchor(strip);
            let y = menu_top(below.y, top, px(10.), physical(610.), physical(160.));
            assert!(y >= physical(294.));
        }
    }

    #[test]
    fn minimum_window_row_menu_fits_above_its_row_alongside_the_header() {
        // Logical sizes for the minimum capture at 110 DPI.
        let physical = |value: f32| px(value * 96. / 110.);
        let y = menu_top(
            physical(290.) + px(6.),
            Some(physical(251.)),
            px(10.),
            physical(470.),
            physical(200.),
        );
        assert!(y > physical(45.) && y < physical(48.));
        assert!(y + physical(200.) < physical(251.));
    }

    #[test]
    fn listing_retry_preserves_scope_query_rows_and_active_identity() {
        let mut scene = Workspace::with_focus(Default::default());
        scene.file_state.section = Section::Available;
        scene.file_state.library.set_filter("Island station");
        let filtered_ids = |scene: &Workspace| {
            scene
                .file_state
                .library
                .listing(&scene.documents.view(), scene.file_state.section)
                .files
                .into_iter()
                .map(|file| file.row.id)
                .collect::<Vec<_>>()
        };
        let before = filtered_ids(&scene);
        assert!(scene.change(
            Action::Files(FilesCommand::Scenario(true)),
            Key::FilesScenario(true)
        ));
        let Some(Work::Listing(failure, true)) = scene.file_state.work.take() else {
            panic!("expected failed scenario request");
        };
        assert_eq!(scene.file_state.status(), Some((en::FILES_LOADING, false)));
        assert!(scene.file_state.complete_listing(&failure, true));
        assert_eq!(scene.file_state.status(), Some((en::FILES_FAILED, true)));
        assert_eq!(filtered_ids(&scene), before);

        assert!(scene.change(Action::Files(FilesCommand::Retry), Key::FilesRetry));
        let Some(Work::Listing(retry, false)) = scene.file_state.work.take() else {
            panic!("expected retry request");
        };
        assert!(!scene.file_state.complete_listing(&failure, true));
        assert_eq!(scene.file_state.status(), Some((en::FILES_LOADING, false)));
        assert!(scene.file_state.complete_listing(&retry, false));
        assert_eq!(scene.file_state.status(), None);
        assert_eq!(scene.file_state.library.filter(), "Island station");
        assert_eq!(scene.file_state.section, Section::Available);
        assert_eq!(filtered_ids(&scene), before);
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
    }

    #[test]
    fn menu_callback_is_retired_by_navigation_even_when_its_load_is_still_pending() {
        let mut scene = Workspace::with_focus(Default::default());
        let open = queued_open(&mut scene, IslandNotes);
        let old_pin = intent(&scene, IslandNotes, Command::TogglePin);
        assert!(scene.change(Action::OpenFiles, Key::Files));
        assert!(!scene.change(old_pin, Key::FilePin(IslandNotes)));
        scene.pending = None;
        assert!(scene.complete_file_open(&open, OpenResult::Ready));
        assert_eq!(scene.documents.view().active(), Some(HarborNotes));
        assert!(scene.pending.is_none());
    }
}
