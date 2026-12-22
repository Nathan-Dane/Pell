//! The Files sidebar beside the document. It docks where the editor keeps its
//! minimum width and otherwise opens as a sheet over the document. This owns
//! its visibility, focus and controls. The live lists stay with the tabs, and
//! New and Open run through the same file commands as the menus.
use super::{
    ButtonKind, ControlId, Host, Palette, button, controls,
    desktop::{
        self,
        tab_list::{Around, Section, Surface},
    },
    files, modal, surfaces,
};
use gpui::{
    AnyElement, Context, Div, FocusHandle, KeyDownEvent, KeyUpEvent, Pixels, Role, Size, Stateful,
    Toggled, Window, div, prelude::*, px, rgb,
};
use pell_design::{
    appearance::SurfaceRole,
    placement::{
        browser::{self, DEFAULT_WIDTH, PANEL_PADDING, PANEL_RADIUS, Placement},
        panels::Bounds,
    },
};
use pell_views::{operations::FileCommand, presentation::files::labels as text};

mod resize;

/// The Files control in the header.
pub(super) const FILES_BUTTON: ControlId = ("desktop", 0);
const COMMANDS: [FileCommand; 2] = [FileCommand::New, FileCommand::Open];
/// Sidebar controls count up from zero. Rows count down from the largest slot.
const FIRST_COMMAND: usize = Section::ALL.len();
/// The resizable edge comes last in the focus order.
const SPLITTER: usize = FIRST_COMMAND + COMMANDS.len();
const CONTROLS: usize = SPLITTER + 1;
/// New and Open keep their labels at the narrowest width.
const COMMAND_PADDING: f32 = 6.;
/// The narrowest place for file messages beside a sheet. The default width
/// leaves this much in the smallest window. A wider sheet lists them inside.
const NOTICE_LANE: f32 = 156.;

fn control_id(slot: usize) -> ControlId {
    ("sidebar", slot)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Hidden,
    Dock,
    Sheet,
}

/// Where focus goes when someone dismisses the sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Return {
    Files,
    Document,
}

/// Whether Files is showing. The dock is a lasting choice. A sheet is one
/// visit, so leaving it brings back a dock once the window is wide enough.
pub(super) struct Sidebar {
    open: bool,
    sheet: bool,
    fits: bool,
    /// The Files button opened it, rather than a menu.
    from_button: bool,
    /// The chosen width from the window's edge. A narrow window can show less.
    width: f32,
    drag: Option<resize::Drag>,
    /// A completed click on the edge, which a second one can follow.
    clicked: Option<resize::Click>,
    /// Changes with the mode, so a press cannot outlive the surface it began on.
    epoch: u64,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            open: false,
            sheet: false,
            fits: false,
            from_button: false,
            width: DEFAULT_WIDTH,
            drag: None,
            clicked: None,
            epoch: 0,
        }
    }
}

impl Sidebar {
    fn mode(&self) -> Mode {
        match (self.fits, self.open, self.sheet) {
            (true, true, _) => Mode::Dock,
            (false, _, true) => Mode::Sheet,
            _ => Mode::Hidden,
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Self)) -> bool {
        let before = self.mode();
        change(self);
        let changed = self.mode() != before;
        if changed {
            self.epoch += 1;
            self.end_drag();
        }
        changed
    }

    /// Follow the window's width. A dock in use becomes a sheet. An idle one
    /// folds away and returns with the space.
    fn settle(&mut self, fits: bool, focused: bool) -> bool {
        self.change(|sidebar| {
            if fits == sidebar.fits {
                return;
            }
            sidebar.fits = fits;
            if fits {
                sidebar.open |= sidebar.sheet;
                sidebar.sheet = false;
            } else {
                sidebar.sheet = sidebar.open && focused;
            }
        })
    }

    fn show(&mut self, from_button: bool) {
        self.from_button = from_button;
        self.change(|sidebar| {
            if sidebar.fits {
                sidebar.open = true;
            } else {
                sidebar.sheet = true;
            }
        });
    }

    fn close(&mut self) {
        self.change(|sidebar| {
            sidebar.open = false;
            sidebar.sheet = false;
        });
    }

    /// Close a sheet without giving up a dock that is waiting for space.
    pub(super) fn dismiss_sheet(&mut self) -> bool {
        self.change(|sidebar| sidebar.sheet = false)
    }

    /// Close the sheet on request and say where focus belongs. Opening a file
    /// or running a command goes to the document instead.
    fn dismiss(&mut self) -> Option<Return> {
        self.dismiss_sheet().then_some(if self.from_button {
            Return::Files
        } else {
            Return::Document
        })
    }

    pub(super) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Where Files goes in this window, whether or not it is showing. The panel,
    /// the document pane and the resizable edge all come from here.
    fn place(&self, client: Size<Pixels>, depth: Pixels) -> Placement {
        let client = (client.width.into(), client.height.into());
        browser::place(client, depth.into(), self.width)
    }

    /// The document's horizontal bounds in window coordinates.
    fn pane(&self, place: &Placement) -> Bounds {
        match self.mode() {
            Mode::Dock => place.pane,
            Mode::Hidden | Mode::Sheet => Bounds {
                start: 0.,
                end: place.pane.end,
            },
        }
    }
}

/// Whether file messages fit between a sheet and the window's edge.
fn notices_beside(place: &Placement) -> bool {
    place.pane.end - place.panel.right() >= NOTICE_LANE
}

impl Host {
    pub(super) fn sheet_open(&self) -> bool {
        self.sidebar.mode() == Mode::Sheet
    }

    /// Whether a menu, decision panel or sheet keeps input from the document.
    pub(super) fn modal_open(&self) -> bool {
        self.panel.is_some() || self.sheet_open()
    }

    pub(super) fn document_pane(&self, window: &Window) -> Bounds {
        self.sidebar.pane(&self.sidebar_place(window))
    }

    fn sidebar_place(&self, window: &Window) -> Placement {
        let depth = self.chrome(window).depth;
        self.sidebar.place(window.viewport_size(), depth)
    }

    /// Whether nothing above the sidebar owns input.
    fn sidebar_ready(&self) -> bool {
        self.files.is_some()
            && self.panel.is_none()
            && self.dialog.is_none()
            && !self.file_locked()
            && self.file_lifecycle.review().is_none()
    }

    pub(super) fn sidebar_current(&self, epoch: u64) -> bool {
        self.sidebar.epoch == epoch && self.sidebar_ready()
    }

    pub(super) fn sidebar_control_focused(&self, window: &Window) -> bool {
        (0..CONTROLS).any(|slot| {
            self.buttons
                .get(&control_id(slot))
                .is_some_and(|focus| focus.is_focused(window))
        })
    }

    pub(super) fn sidebar_owns(&self, focus: &FocusHandle, cx: &gpui::App) -> bool {
        self.sidebar_list_owns(focus, cx)
            || (0..CONTROLS).any(|slot| self.buttons.get(&control_id(slot)) == Some(focus))
    }

    pub(super) fn sidebar_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        window
            .focused(cx)
            .is_some_and(|focus| self.sidebar_owns(&focus, cx))
    }

    /// Match the sidebar to the window and its lists to the open documents
    /// before anything is placed.
    pub(super) fn settle_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Without a document Files stays hidden. Its form, width, filter and
        // place wait here until the next one arrives.
        if self.files.is_none() || self.window_empty() {
            return;
        }
        // A menu, decision or native picker replaces the sheet.
        let mut changed = !self.sidebar_ready() && self.sidebar.dismiss_sheet();
        if !self.sidebar_ready() {
            self.sidebar.end_drag();
        }
        self.sidebar
            .check_drag(window.viewport_size(), window.scale_factor());
        let fits = self.sidebar_place(window).docked;
        let focused = self.sidebar_focused(window, cx);
        changed |= self.sidebar.settle(fits, focused);
        if changed
            && self.modal_press.as_ref().is_some_and(|press| {
                use modal::Target::{Files, Sidebar};
                matches!(press.target(), Sidebar(..) | Files(_))
            })
        {
            self.modal_press = None;
        }
        if self.sidebar.mode() != Mode::Hidden {
            self.mount_tab_list(Surface::Sidebar, window, cx);
            self.follow_tab_list(Surface::Sidebar, window, cx);
        }
    }

    /// Show one of the lists from a menu.
    pub(super) fn open_section(
        &mut self,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_sidebar(Some(section), true, window, cx);
    }

    /// Show Files, on one of its lists when a menu names it. The filter, its
    /// text and every scroll position survive from the last visit.
    fn open_sidebar(
        &mut self,
        section: Option<Section>,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filter = self.mount_tab_list(Surface::Sidebar, window, cx);
        if let Some(section) = section {
            self.set_sidebar_section(section);
        }
        self.sidebar.show(section.is_none());
        if focus || self.sheet_open() {
            self.press = None;
            self.end_input(window, cx);
            self.tab_navigation = window.last_input_was_keyboard();
            self.focus_control(&filter, window, cx);
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, keyboard: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar_ready() {
            return;
        }
        self.modal_press = None;
        if self.sidebar.mode() == Mode::Hidden {
            // A pointer press opens the dock without taking focus. A sheet
            // always takes it, which cancels a mark that survived the press.
            self.open_sidebar(None, keyboard, window, cx);
            return;
        }
        let inside = self.sheet_open() || self.sidebar_focused(window, cx);
        self.sidebar.close();
        if inside {
            self.focus_files(window, cx);
        }
        cx.notify();
    }

    fn focus_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let files = self.button_focus(FILES_BUTTON, cx).clone();
        window.focus(&files, cx);
    }

    /// Escape or a press outside gives focus back to the button that opened
    /// the sheet. A sheet opened from a menu returns to the document.
    fn dismiss_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(to) = self.sidebar.dismiss() else {
            return;
        };
        self.modal_press = None;
        if to == Return::Files && self.sidebar_ready() {
            self.focus_files(window, cx);
        } else {
            self.focus_screen(window, cx);
        }
        cx.notify();
    }

    /// Leave a sheet for the document. A dock stays as it is.
    pub(super) fn leave_sheet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.dismiss_sheet() {
            self.modal_press = None;
            self.focus_screen(window, cx);
            cx.notify();
        }
    }

    fn sidebar_around(&mut self, cx: &Context<Self>) -> Around {
        // New and Open are disabled while a save is running.
        let count = if self.file_in_flight() {
            FIRST_COMMAND
        } else {
            SPLITTER
        };
        Around {
            controls: (0..count)
                .chain([SPLITTER])
                .map(|slot| self.button_focus(control_id(slot), cx).clone())
                .collect(),
            before: FIRST_COMMAND,
            modal: self.sheet_open(),
        }
    }

    fn sidebar_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.escape_sidebar_drag(event, window, cx) {
            return;
        }
        // Rows see this key later and can start their own press.
        files::retire_press(&mut self.modal_press, event);
        if self.key_hint_key(Surface::Sidebar, event, window, cx) {
            return;
        }
        let key = event.keystroke.key.as_str();
        if self.tab_filter_composing(Surface::Sidebar, event, window, cx) {
            // The window must not move focus either. Other keys still reach
            // the platform, which may turn them into text.
            if matches!(key, "tab" | "escape") {
                cx.stop_propagation();
            }
            return;
        }
        if self.splitter_key(event, window, cx) {
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if !event.is_held && !self.clear_sidebar_filter(window, cx) {
                if self.sheet_open() {
                    self.dismiss_sheet(window, cx);
                } else {
                    self.focus_screen(window, cx);
                }
            }
        } else if self.sheet_open()
            && !self.sidebar_focused(window, cx)
            && controls::is_traversal(&event.keystroke)
        {
            // Assistive technology can move focus outside the sheet.
            let filter = self.mount_tab_list(Surface::Sidebar, window, cx);
            self.tab_navigation = true;
            window.focus(&filter, cx);
            cx.notify();
        } else {
            let around = self.sidebar_around(cx);
            self.tab_list_key(Surface::Sidebar, &around, event, window, cx);
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn sidebar_key_up(&mut self, event: &KeyUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.tab_list_key_up(Surface::Sidebar, event, window, cx);
    }

    /// Give the Files button its toggle. A pointer press does not take focus,
    /// so typing continues in the text beside a dock. The platform may already
    /// have finished a composition by the time the press arrives.
    pub(super) fn files_toggle(
        &mut self,
        p: Palette,
        available: bool,
        passive: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let open = self.sidebar.mode() != Mode::Hidden;
        let kind = match (available || passive, open) {
            (false, _) => ButtonKind::Disabled,
            (true, true) => ButtonKind::Selected,
            (true, false) => ButtonKind::Quiet,
        };
        let face = button(
            self.tab_navigation,
            cx,
            p,
            "files-toggle",
            text::FILES,
            kind,
        )
        .flex_none();
        if passive {
            return desktop::passive_face(face);
        }
        if !available {
            return face;
        }
        let focus = self.button_focus(FILES_BUTTON, cx).clone();
        self.guarded_toggle(
            face.aria_expanded(open),
            modal::Target::Files(self.sidebar.epoch),
            &focus,
            cx,
            Self::toggle_sidebar,
        )
    }

    fn sidebar_control(
        &mut self,
        face: Stateful<Div>,
        slot: usize,
        live: bool,
        cx: &Context<Self>,
        activate: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        if !live {
            return desktop::passive_face(face);
        }
        let focus = self.button_focus(control_id(slot), cx).clone();
        let target = modal::Target::Sidebar(self.sidebar.epoch, slot);
        self.guarded_action(face, target, &focus, cx, activate)
    }

    fn sidebar_sections(
        &mut self,
        p: Palette,
        live: bool,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let current = self.sidebar_section();
        let mut controls = Vec::new();
        for (slot, section) in Section::ALL.into_iter().enumerate() {
            let selected = section == current;
            let kind = if selected {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            };
            let id = ("sidebar-section", slot);
            let face = button(self.tab_navigation, cx, p, id, section.label(), kind).px(px(3.));
            let toggled = if selected {
                Toggled::True
            } else {
                Toggled::False
            };
            controls.push(
                self.sidebar_control(face, slot, live, cx, move |host, _, cx| {
                    host.set_sidebar_section(section);
                    cx.notify();
                })
                .when(live, |el| el.aria_toggled(toggled))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(section.caption().into())),
                ),
            );
        }
        controls
    }

    fn sidebar_commands(
        &mut self,
        p: Palette,
        live: bool,
        cx: &Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let saving = self.file_in_flight();
        let (kind, ink) = if saving {
            (ButtonKind::Disabled, p.disabled)
        } else {
            (ButtonKind::Quiet, p.ink)
        };
        let mut controls = Vec::new();
        for (index, command) in COMMANDS.into_iter().enumerate() {
            let id = ("sidebar-command", index);
            let face = button(self.tab_navigation, cx, p, id, command.label(), kind)
                .flex_1()
                .px(px(COMMAND_PADDING));
            let face = if live && saving {
                face
            } else {
                self.sidebar_control(
                    face,
                    FIRST_COMMAND + index,
                    live,
                    cx,
                    move |host, window, cx| {
                        host.leave_sheet(window, cx);
                        host.start_command(command, window, cx);
                    },
                )
                .when(live, |el| {
                    el.aria_keyshortcuts(command.accessible_shortcuts())
                })
            };
            controls.push(
                face.child(div().flex_none().child(files::command_icon(command, ink)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .child(gpui::Text::new_inaccessible(command.label().into())),
                    ),
            );
        }
        controls
    }

    /// Place the sidebar above the document and header. Behind a menu or
    /// decision a dock keeps its place but takes no input.
    pub(super) fn sidebar_layer(
        &mut self,
        root: Stateful<Div>,
        p: Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mode = self.sidebar.mode();
        if mode == Mode::Hidden {
            return root;
        }
        let live = self.sidebar_ready();
        let place = self.sidebar_place(window);
        let beside = notices_beside(&place);
        let sections = self.sidebar_sections(p, live, cx);
        let commands = self.sidebar_commands(p, live, cx);
        let Some([filter, rows, status]) = self.tab_list_body(Surface::Sidebar, live, p, cx) else {
            return root;
        };
        let recipe = surfaces::recipe(p, SurfaceRole::Space);
        // A dock's messages are in the document pane.
        let warnings = (mode == Mode::Sheet && !beside)
            .then(|| self.sheet_warnings(place.panel.width - 2. * PANEL_PADDING, p, window))
            .flatten();
        let panel = surfaces::paint(div().id("files-sidebar"), recipe)
            .absolute()
            .left(px(place.panel.left))
            .top(px(place.panel.top))
            .w(px(place.panel.width))
            .h(px(place.panel.height))
            .rounded(px(PANEL_RADIUS))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(recipe.geometry.inset))
            .p(px(PANEL_PADDING))
            .text_color(rgb(p.ink))
            .text_size(px(pell_design::LABEL_SIZE))
            .child(filter)
            .child(
                div()
                    .id("sidebar-sections")
                    .when(live, |el| el.role(Role::Group).aria_label(text::FILE_LISTS))
                    .flex_none()
                    .flex()
                    // One row at every width, so resizing never moves the list.
                    .flex_nowrap()
                    .gap(px(controls::BUTTON_GAP))
                    .children(sections),
            )
            .child(
                // The rows fill a definite box, whatever the window's height.
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(div().absolute().inset_0().child(rows)),
            )
            .child(status)
            .children(warnings)
            .child(
                div()
                    .flex_none()
                    .flex()
                    .gap(px(controls::BUTTON_GAP))
                    .children(commands),
            );
        if !live {
            return root.child(panel);
        }
        let panel = panel.occlude().child(desktop::press_release(cx));
        let splitter = self.sidebar_splitter(&place, p, window, cx);
        if mode == Mode::Dock {
            let keys = |el: Stateful<Div>| {
                el.capture_key_down(cx.listener(Self::sidebar_key))
                    .capture_key_up(cx.listener(Self::sidebar_key_up))
            };
            let panel = panel.role(Role::Navigation).aria_label(text::FILES);
            let root = root
                .child(keys(panel))
                .children(self.sidebar_edge(splitter.map(keys)));
            return self.track_sidebar_drag(root, cx);
        }
        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|host, event, window, cx| {
                window.prevent_default();
                controls::clear_focus_cues(host, event, window, cx);
                host.dismiss_sheet(window, cx);
                cx.stop_propagation();
            }));
        // The edge reaches past the panel, which clips its children. This keeps
        // both, and the messages, inside the modal surface for screen readers.
        let sheet = div()
            .id("files-sheet")
            .absolute()
            .inset_0()
            .role(Role::Dialog)
            .aria_label(text::FILES)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .child(panel)
            .children(beside.then(|| self.sheet_notices(place.panel.right(), p, window)))
            .children(self.sidebar_edge(splitter));
        // The root hears every key here, including those on the edge.
        let root = root
            .capture_key_down(cx.listener(Self::sidebar_key))
            .capture_key_up(cx.listener(Self::sidebar_key_up))
            .child(backdrop)
            .child(sheet);
        self.track_sidebar_drag(root, cx)
    }

    /// File warnings inside a sheet too wide to leave room beside it. They take
    /// height from the list, never from the controls, and scroll if they must.
    fn sheet_warnings(&self, width: f32, p: Palette, window: &Window) -> Option<AnyElement> {
        let progress = self.background_file_feedback();
        // Scrolling clips here, so leave a pixel for each message's outline.
        let notices = self.listed_file_notices(p, width - 2., progress, window);
        (!notices.is_empty()).then(|| {
            div()
                .id("sheet-warnings")
                .min_h_0()
                // Many messages scroll before the filter above them gives way.
                .flex_shrink(1000.)
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .p(px(1.))
                .gap(px(pell_design::ISLAND_INSET))
                .children(notices)
                .into_any_element()
        })
    }

    /// File warnings stay readable beside the sheet that covers the document.
    fn sheet_notices(&self, start: f32, p: Palette, window: &Window) -> AnyElement {
        let lane = f32::from(window.viewport_size().width) - start;
        let depth = self.chrome(window).depth;
        let progress = self.background_file_feedback();
        div()
            .absolute()
            .top_0()
            .left(px(start))
            .w(px(lane))
            .h_full()
            .children(self.file_notices(p, lane, depth, progress, window, |_| {}))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::{
        presentation::{Affinity, Anchor, Presenter, Selection},
        window::{Screen, WindowSessions},
    };

    fn wide() -> Sidebar {
        let mut sidebar = Sidebar::default();
        sidebar.settle(true, false);
        sidebar
    }

    #[test]
    fn files_starts_closed_and_opens_in_the_form_that_fits() {
        assert_eq!(Sidebar::default().mode(), Mode::Hidden);
        for (fits, mode) in [(true, Mode::Dock), (false, Mode::Sheet)] {
            let mut sidebar = Sidebar::default();
            sidebar.settle(fits, false);
            assert_eq!(sidebar.mode(), Mode::Hidden);
            for _ in 0..20 {
                let epoch = sidebar.epoch();
                sidebar.show(true);
                assert_eq!(sidebar.mode(), mode);
                // Each opening retires presses from the one before it.
                assert!(sidebar.epoch() > epoch);
                sidebar.close();
                assert_eq!(sidebar.mode(), Mode::Hidden);
            }
        }
    }

    #[test]
    fn a_narrower_window_keeps_files_only_while_it_is_in_use() {
        let mut idle = wide();
        idle.show(true);
        assert!(idle.settle(false, false));
        assert_eq!(idle.mode(), Mode::Hidden);
        assert!(idle.settle(true, false));
        assert_eq!(idle.mode(), Mode::Dock);

        let mut used = wide();
        used.show(true);
        let epoch = used.epoch();
        assert!(used.settle(false, true));
        assert_eq!(used.mode(), Mode::Sheet);
        assert_ne!(used.epoch(), epoch);
        // Leaving the sheet keeps the dock for a wider window.
        assert!(used.dismiss_sheet());
        assert_eq!(used.mode(), Mode::Hidden);
        assert!(used.settle(true, false));
        assert_eq!(used.mode(), Mode::Dock);
        // Closing Files does not.
        used.close();
        used.settle(false, false);
        used.settle(true, false);
        assert_eq!(used.mode(), Mode::Hidden);
    }

    #[test]
    fn a_dock_returns_with_its_width_after_an_empty_window() {
        let mut sidebar = wide();
        sidebar.show(true);
        sidebar.width = 300.;
        // Closing the last tab dismisses only a sheet. Nothing settles until
        // the next document, by which time the window may be narrower.
        sidebar.dismiss_sheet();
        assert!(sidebar.settle(false, false));
        assert_eq!(sidebar.mode(), Mode::Hidden);
        sidebar.settle(true, false);
        assert_eq!((sidebar.mode(), sidebar.width), (Mode::Dock, 300.));
    }

    #[test]
    fn a_sheet_becomes_a_dock_once_and_redraws_retire_nothing() {
        let mut sidebar = Sidebar::default();
        sidebar.show(true);
        assert_eq!(sidebar.mode(), Mode::Sheet);
        let epoch = sidebar.epoch();
        for focused in [true, false] {
            assert!(!sidebar.settle(false, focused));
            assert_eq!(sidebar.epoch(), epoch);
        }
        assert!(sidebar.settle(true, true));
        assert_eq!((sidebar.mode(), sidebar.epoch()), (Mode::Dock, epoch + 1));
        assert!(!sidebar.settle(true, false));
        // Only a sheet can be dismissed as one.
        assert!(!sidebar.dismiss_sheet());
        assert_eq!((sidebar.mode(), sidebar.epoch()), (Mode::Dock, epoch + 1));
    }

    #[test]
    fn dismissing_a_sheet_returns_to_whatever_opened_it() {
        for (from_button, to) in [(true, Return::Files), (false, Return::Document)] {
            let mut sidebar = Sidebar::default();
            sidebar.show(from_button);
            assert_eq!(sidebar.dismiss(), Some(to));
            // A second Escape or press has nothing left to dismiss.
            assert_eq!(sidebar.dismiss(), None);

            // A dock in use keeps its invoker when it becomes a sheet.
            let mut sidebar = wide();
            sidebar.show(from_button);
            assert_eq!(sidebar.dismiss(), None);
            sidebar.settle(false, true);
            assert_eq!(sidebar.dismiss(), Some(to));
        }
        // The latest route decides.
        let mut sidebar = Sidebar::default();
        sidebar.show(true);
        sidebar.dismiss();
        sidebar.show(false);
        assert_eq!(sidebar.dismiss(), Some(Return::Document));
    }

    #[test]
    fn only_a_dock_moves_the_document_pane() {
        let full = |client| Bounds {
            start: 0.,
            end: client,
        };
        let mut sidebar = Sidebar::default();
        for (client, start) in [(734., None), (735., Some(274.)), (1080., Some(274.))] {
            let place = sidebar.place(gpui::size(px(client), px(720.)), px(0.));
            let fits = place.docked;
            assert_eq!(fits, start.is_some());
            sidebar.close();
            sidebar.settle(fits, false);
            assert_eq!(sidebar.pane(&place), full(client));
            sidebar.show(true);
            let expected = Bounds {
                start: start.unwrap_or_default(),
                end: client,
            };
            assert_eq!(sidebar.pane(&place), expected);
            if fits {
                assert_eq!(place.panel.right(), expected.start);
            }
        }
    }

    #[test]
    fn messages_move_into_a_sheet_that_leaves_no_room_beside_it() {
        use pell_design::placement::panels::MAX_WIDTH;
        for (client, saved, beside) in [
            (430., DEFAULT_WIDTH, true),
            (430., 275., false),
            (430., MAX_WIDTH, false),
            (575., MAX_WIDTH, false),
            (576., MAX_WIDTH, true),
            (734., MAX_WIDTH, true),
        ] {
            let sidebar = Sidebar {
                width: saved,
                ..Sidebar::default()
            };
            let place = sidebar.place(gpui::size(px(client), px(390.)), px(48.));
            assert!(!place.docked);
            assert_eq!(notices_beside(&place), beside, "{client} {saved}");
            // Either place gives a message more room than the smallest lane.
            let lane = if beside {
                client - place.panel.right()
            } else {
                place.panel.width - 2. * PANEL_PADDING
            };
            assert!(lane >= NOTICE_LANE);
        }
    }

    #[test]
    fn listing_a_document_through_toggles_and_resizes_leaves_it_unchanged() {
        let mut presenter = Presenter::untitled();
        let input = presenter.source_input().expect("input");
        presenter.replace_source(&input, "one\ntwo").expect("edit");
        let input = presenter.source_input().expect("edited input");
        let caret = Selection::caret(Anchor {
            byte: 1,
            affinity: Affinity::After,
        });
        presenter.select_source(&input, caret).expect("caret");
        let sessions = WindowSessions::new(Screen::Example(presenter));
        let state = |sessions: &WindowSessions| {
            let Some(Screen::Example(presenter)) = sessions.active() else {
                panic!("editor")
            };
            let input = presenter.source_input().expect("input");
            let capture = presenter.source_capture().expect("capture");
            (
                input.text.clone(),
                capture.selection(),
                sessions.active().is_some_and(Screen::dirty),
            )
        };
        let before = state(&sessions);
        let mut list = pell_views::presentation::shell::OpenTabs::default();
        let mut sidebar = Sidebar::default();
        for step in 0..20 {
            sidebar.settle(step % 3 != 0, step % 2 == 0);
            sidebar.show(true);
            let items = sessions.items().map(|(id, screen)| (id, screen.details()));
            list.replace(items, sessions.active_id().expect("active tab"));
            list.set_query(if step % 2 == 0 { "one" } else { "" });
            sidebar.close();
            assert_eq!(state(&sessions), before);
        }
    }
}
