//! The folder tree and the search above it, bound to the window's browser. The
//! browser owns every row, its focus and its filter. This draws them, passes on
//! keys and presses, and runs the browser's work away from the input thread.
use super::{BACK, BUTTON_BORDER, CHOOSE, SEARCH_TEXT, popup::Kind, within};
use crate::{
    Host, Palette, button,
    controls::ButtonKind,
    field::{Event, TextField},
    files::glyph::Glyph,
    icon::Hint,
    modal, surfaces, viewport,
};
use gpui::{
    AnyElement, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Role, ScrollStrategy,
    Stateful, Task, UniformListScrollHandle, Window, accesskit, div, point, prelude::*, px, rgb,
    uniform_list,
};
use pell_design::placement::browser::{self, Area, Contents, ROW_PITCH, ROW_RADIUS, RowKind};
use pell_views::{
    presentation::{
        field::Field,
        files::labels as text,
        sidebar::{BrowseError, EntryKind, FolderState, Move, Row, Target as Entry},
    },
    window::browser::Reply,
};
use std::{ops::Range, time::Duration};

const SEARCH_BYTES: usize = 256;
const LABEL_LINE: f32 = 16.;
const ICON: f32 = 16.;
const FOLDER_WEIGHT: FontWeight = FontWeight::MEDIUM;
/// How long a scroll rests before the tree settles on a whole row.
const SETTLE: Duration = Duration::from_millis(120);
/// Rows a crowded sheet keeps above its file messages.
const LEAST_ROWS: f32 = 2.;
const TREE: &str = "folder-tree";
const ROW: &str = "folder-row";

/// The search field and the tree's focus and scroll position. They stay while
/// Files is hidden, so it returns to the same place.
pub(super) struct View {
    pub search: Entity<TextField>,
    /// The tree is one stop. The browser knows which of its rows has focus.
    pub tree: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The whole rows that fit in the last frame.
    fits: Option<usize>,
    settling: Option<Task<()>>,
}

/// Where a scrolled list should rest, given its viewport and content heights.
/// GPUI rounds rows to device pixels, so this measures the rows it laid out.
fn rest(scrolled: f32, viewport: f32, content: f32, rows: usize) -> Option<f32> {
    let pitch = content / rows as f32;
    if !pitch.is_finite() || pitch <= 0. {
        return None;
    }
    let scale = pitch / ROW_PITCH;
    let fits = (viewport / pitch + 0.01) as usize;
    let rest = browser::snap(scrolled / scale, fits, rows) * scale;
    ((rest - scrolled).abs() > 0.01).then_some(rest)
}

fn browse_error(error: BrowseError) -> &'static str {
    match error {
        BrowseError::Missing => text::FOLDER_MISSING,
        BrowseError::Denied => text::FOLDER_DENIED,
        BrowseError::Offline => text::FOLDER_OFFLINE,
        BrowseError::Replaced => text::FOLDER_REPLACED,
        BrowseError::NotFolder => text::NOT_FOLDER,
        BrowseError::Unsupported => text::FOLDER_UNSUPPORTED,
        BrowseError::Failed => text::FOLDER_FAILED,
    }
}

/// What an empty tree says. Nothing while matches are still on their way.
fn empty_message(
    state: Option<FolderState>,
    opening: bool,
    filtering: bool,
    pending: bool,
) -> Option<&'static str> {
    use FolderState::{Failed, Loading, Ready, Stopped, Unlisted};
    match state {
        _ if opening => Some(text::LOADING_FOLDER),
        None => None,
        Some(Failed(error)) => Some(browse_error(error)),
        Some(Loading | Unlisted) => Some(text::LOADING_FOLDER),
        Some(Stopped) => Some(text::FOLDER_FAILED),
        Some(Ready) if pending => None,
        Some(Ready) if filtering => Some(text::NO_MATCHES),
        Some(Ready) => Some(text::EMPTY_FOLDER),
    }
}

/// What a screen reader adds after a row's name, and its tooltip below it.
fn row_detail(row: &Row<'_>) -> Option<&'static str> {
    match (row.kind, row.state) {
        (_, Some(FolderState::Failed(error))) => Some(browse_error(error)),
        (_, Some(FolderState::Loading)) => Some(text::LOADING_FOLDER),
        (EntryKind::Link, _) => Some(text::FOLDER_LINK),
        (EntryKind::Unavailable, _) => Some(text::ENTRY_UNAVAILABLE),
        _ => None,
    }
}

fn row_glyph(kind: EntryKind, label: &str) -> Glyph {
    match kind {
        EntryKind::Folder => Glyph::Folder,
        EntryKind::File => Glyph::for_file(label),
        EntryKind::Link => Glyph::Link,
        EntryKind::Unavailable => Glyph::Warning,
    }
}

fn tree_move(key: &str) -> Option<Move> {
    Some(match key {
        "up" => Move::Previous,
        "down" => Move::Next,
        "home" => Move::First,
        "end" => Move::Last,
        "right" => Move::Into,
        "left" => Move::Out,
        _ => return None,
    })
}

impl Host {
    /// Start the search and tree once and return the search's focus.
    pub(super) fn mount_browser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        if let Some(view) = &self.sidebar.view {
            return view.search.read(cx).focus().clone();
        }
        let model = Field::new("", SEARCH_BYTES).expect("empty search");
        let search = cx.new(|cx| TextField::new(model, window, cx).with_text_size(px(SEARCH_TEXT)));
        cx.subscribe_in(&search, window, Self::search_event)
            .detach();
        let focus = search.read(cx).focus().clone();
        self.sidebar.view = Some(View {
            search,
            tree: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            fits: None,
            settling: None,
        });
        focus
    }

    pub(super) fn tree_focus(&self) -> Option<FocusHandle> {
        self.sidebar.view.as_ref().map(|view| view.tree.clone())
    }

    /// Whether the tree stands in the sidebar, rather than the way to a folder.
    pub(super) fn has_tree(&self) -> bool {
        let browser = self.sessions.browser();
        browser.is_opening() || browser.location().is_some()
    }

    fn scroll_tree(&self, row: usize) {
        if let Some(view) = &self.sidebar.view {
            view.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    // Search

    fn search_event(
        &mut self,
        _: &Entity<TextField>,
        event: &Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Enter has nothing to open yet, and the sidebar handles Escape first.
        let Event::Change(value) = event else {
            return;
        };
        let browser = self.sessions.browser_mut();
        // A new location already emptied its own filter and chose its place.
        if browser.filter() == value {
            return;
        }
        browser.set_filter(value);
        // Typing a name claims focus from a file that is still opening.
        self.sessions.yield_focus();
        self.scroll_tree(0);
        self.run_browser(window, cx);
        cx.notify();
    }

    /// Whether an input method still owns the keys in the search.
    pub(super) fn search_composing(&self, window: &Window, cx: &gpui::App) -> bool {
        self.sidebar.view.as_ref().is_some_and(|view| {
            let search = view.search.read(cx);
            search.focus().is_focused(window) && search.composing()
        })
    }

    /// Empty the search. Return false when there was nothing to clear.
    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(view) = &self.sidebar.view else {
            return false;
        };
        let filled = !view.search.read(cx).blank();
        if filled {
            view.search
                .update(cx, |search, cx| search.clear(window, cx));
        }
        filled
    }

    pub(super) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.mount_browser(window, cx);
        self.focus_control(&search, window, cx);
    }

    /// Another location starts without a filter. Text that an input method
    /// still holds cannot be cleared, so it filters the new location instead.
    fn follow_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.sidebar.view.as_ref().map(|view| view.search.clone()) else {
            return;
        };
        let browser = self.sessions.browser_mut();
        if search.read(cx).value() == browser.filter() {
            return;
        }
        search.update(cx, |search, cx| search.clear(window, cx));
        browser.set_filter(search.read(cx).value());
    }

    // Background work

    /// Follow any change to the browser: match the search, start the work that
    /// is waiting and draw again.
    pub(super) fn browsed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.follow_filter(window, cx);
        self.run_browser(window, cx);
        cx.notify();
    }

    /// Run every job the browser allows now. Each reply makes room for more.
    fn run_browser(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(work) = self.sessions.browser_mut().next_work() {
            let job = cx.background_spawn(async move { work.run() });
            cx.spawn_in(window, async move |host, cx| {
                let mut reply = Some(job.await);
                let _ = host.update_in(cx, |host, window, cx| {
                    if let Some(reply) = reply.take() {
                        host.deliver_browse(reply, window, cx);
                    }
                });
                // The window has closed. A reply can be large or hold a folder
                // open, so let go of it on a worker too.
                if let Some(reply) = reply {
                    cx.background_spawn(async move { drop(reply) }).detach();
                }
            })
            .detach();
        }
    }

    fn deliver_browse(&mut self, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.sessions.browser_mut();
        let (opening, before) = (browser.is_opening(), browser.state());
        if browser.deliver(reply) {
            let settled = opening && !browser.is_opening();
            if settled {
                self.sidebar.notice = browser.choice_error().map(browse_error);
                if self.sidebar.notice.is_none() {
                    self.scroll_tree(0);
                }
            } else if let Some(FolderState::Failed(error)) = browser.state()
                && before != browser.state()
                && browser.count() > 0
            {
                // Earlier rows still fill the place where the tree would say so.
                self.sidebar.notice = Some(browse_error(error));
            }
            self.follow_filter(window, cx);
            cx.notify();
        }
        self.run_browser(window, cx);
    }

    /// A message about the browsed folder, while Files shows.
    pub(crate) fn folder_notice(&self) -> Option<&'static str> {
        (self.sidebar.visible() && !self.window_empty())
            .then_some(self.sidebar.notice)
            .flatten()
    }

    // Locations

    /// Choose a folder in the system's picker. The current one stays until the
    /// new one has opened.
    pub(super) fn browse_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.sidebar.picking, true) {
            return;
        }
        self.sidebar.notice = None;
        let choice = self.sessions.browser_mut().begin_choice();
        let picker = pell_platform::pick_folder(cx);
        cx.spawn_in(window, async move |host, cx| {
            let picked = picker.await;
            let _ = host.update_in(cx, |host, window, cx| {
                host.sidebar.picking = false;
                if picked.is_err() {
                    host.sidebar.notice = Some(text::PICKER_FAILED);
                }
                let folder = picked.unwrap_or_default();
                let chosen = host.sessions.browser_mut().finish_choice(choice, folder);
                if chosen
                    && host.sidebar_focused(window, cx)
                    && let Some(tree) = host.tree_focus()
                {
                    window.focus(&tree, cx);
                }
                host.browsed(window, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn enter_folder(
        &mut self,
        entry: &Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sessions.browser_mut().enter(entry) {
            self.sidebar.notice = None;
            self.scroll_tree(0);
        }
        self.browsed(window, cx);
    }

    pub(super) fn previous_location(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.sessions.browser_mut();
        if browser.back() {
            let row = browser.focused_row().unwrap_or_default();
            let last = !browser.can_go_back();
            self.sidebar.notice = None;
            self.scroll_tree(row);
            // The button leaves with the last earlier location.
            if last
                && self.sidebar_control_focused(BACK, window)
                && let Some(tree) = self.tree_focus()
            {
                window.focus(&tree, cx);
            }
        }
        self.browsed(window, cx);
    }

    // Rows

    fn toggle_folder(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.sessions.browser_mut();
        if browser.focus(entry) {
            browser.toggle(entry);
        }
        self.browsed(window, cx);
    }

    fn move_in_tree(&mut self, step: Move, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(row) = self.sessions.browser_mut().move_focus(step) {
            self.scroll_tree(row);
        }
        self.tab_navigation = true;
        self.browsed(window, cx);
    }

    /// The focused row, if it is a folder.
    fn focused_folder(&self) -> Option<Entry> {
        let browser = self.sessions.browser();
        let row = browser.row(browser.focused_row()?)?;
        (row.kind == EntryKind::Folder).then_some(row.target)
    }

    /// Down enters the tree from the search. In the tree, arrows, Home and End
    /// move, Enter and Space open or close a folder, and Shift+F10 shows its
    /// options. Other keys stay with the focused control.
    pub(super) fn tree_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &self.sidebar.view else {
            return false;
        };
        let key = &event.keystroke;
        let inside = view.tree.is_focused(window);
        let m = key.modifiers;
        if m.control || m.alt || m.platform {
            return false;
        }
        if inside && key.key == "f10" && m.shift {
            if !event.is_held
                && let Some(entry) = self.focused_folder()
            {
                self.show_folder_options(&entry, window, cx);
            }
            return true;
        }
        if m.shift {
            return false;
        }
        if key.key == "down" && view.search.read(cx).focus().is_focused(window) {
            if self.sessions.browser().count() > 0 {
                let tree = view.tree.clone();
                window.focus(&tree, cx);
                match self.sessions.browser().focused_row() {
                    Some(row) => {
                        self.tab_navigation = true;
                        self.scroll_tree(row);
                        cx.notify();
                    }
                    None => self.move_in_tree(Move::First, window, cx),
                }
            }
            return true;
        }
        if !inside {
            return false;
        }
        if let Some(step) = tree_move(&key.key) {
            self.move_in_tree(step, window, cx);
        } else if matches!(key.key.as_str(), "enter" | "space") {
            // A held key opens or closes the folder once.
            if !event.is_held
                && let Some(entry) = self.focused_folder()
            {
                self.toggle_folder(&entry, window, cx);
            }
        } else {
            return false;
        }
        true
    }

    /// Open a folder's options beside its row. A keyboard request can come
    /// while the row is out of view, so the menu stays level with the tree.
    fn show_folder_options(&mut self, entry: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let browser = self.sessions.browser_mut();
        if !browser.focus(entry) {
            return;
        }
        let Some(index) = browser.focused_row() else {
            return;
        };
        let Some(row) = browser.row(index) else {
            return;
        };
        let (name, depth) = (row.label.to_owned(), usize::from(row.depth));
        let tree = self.sidebar_contents(window, cx).tree;
        let Some(view) = &self.sidebar.view else {
            return;
        };
        let scrolled = -f32::from(view.scroll.0.borrow().base_handle.offset().y);
        let last = (tree.bottom() - ROW_PITCH).max(tree.top);
        let top = (tree.top + index as f32 * ROW_PITCH - scrolled).clamp(tree.top, last);
        let context = browser::row(tree.width, depth, RowKind::Folder).context;
        let anchor = Area {
            left: tree.left + context.left,
            top: top + context.top,
            ..context
        };
        self.scroll_tree(index);
        self.open_popup(Kind::Folder(*entry, name), anchor, window, cx);
    }

    // Scrolling

    /// Settle on a whole row once a scroll has stopped.
    fn settle_scroll(&mut self, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(SETTLE);
        let task = cx.spawn(async move |host, cx| {
            timer.await;
            let _ = host.update(cx, |host, cx| host.rest_tree(cx));
        });
        if let Some(view) = &mut self.sidebar.view {
            view.settling = Some(task);
        }
    }

    fn rest_tree(&self, cx: &mut Context<Self>) {
        let Some(view) = &self.sidebar.view else {
            return;
        };
        let state = view.scroll.0.borrow();
        let Some(size) = state.last_item_size else {
            return;
        };
        let scrolled = -f32::from(state.base_handle.offset().y);
        let rows = self.sessions.browser().count();
        if let Some(rest) = rest(
            scrolled,
            size.item.height.into(),
            size.contents.height.into(),
            rows,
        ) {
            state.base_handle.set_offset(point(px(0.), px(-rest)));
            cx.notify();
        }
    }

    /// Keep the focused row in view when the number of rows that fit changes.
    /// Run this before the rows are placed.
    pub(super) fn fit_tree(&mut self, fits: usize, window: &Window) {
        let Some(view) = &mut self.sidebar.view else {
            return;
        };
        let changed = view.fits.replace(fits).is_some_and(|before| before != fits);
        if changed
            && view.tree.is_focused(window)
            && let Some(row) = self.sessions.browser().focused_row()
        {
            view.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    // Drawing

    /// The rows in a viewport a whole number of them high, or the way to a
    /// folder before there is one.
    pub(super) fn tree_body(
        &mut self,
        contents: &Contents,
        live: bool,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let area = contents.tree;
        if !self.has_tree() {
            return self
                .choose_folder_row(area.width, live, p, cx)
                .into_any_element();
        }
        let browser = self.sessions.browser();
        let count = browser.count();
        let filtering = browser.is_filtering();
        let message = (count == 0)
            .then(|| {
                let pending = browser.is_filter_pending();
                empty_message(browser.state(), browser.is_opening(), filtering, pending)
            })
            .flatten();
        let label = browser
            .location()
            .map_or_else(|| text::FILES.to_owned(), |location| location.label);
        // Rows announce themselves. Only messages and match counts are news.
        let news = match message {
            Some(message) => message.to_owned(),
            None if filtering && !browser.is_filter_pending() => text::listed_items(count),
            None => String::new(),
        };
        let Some(view) = &self.sidebar.view else {
            return div().into_any_element();
        };
        let width = area.width;
        let rows = uniform_list(
            "folder-rows",
            count,
            cx.processor(move |host, range: Range<usize>, window, cx| {
                host.tree_rows(range, width, live, p, window, cx)
            }),
        )
        .track_scroll(&view.scroll)
        .size_full();
        let secondary = p.theme.files_secondary().rgb;
        let stroke = p.theme.focus_ring().stroke;
        let cue = self.tab_navigation && live && view.tree.is_focused(window);
        let message = message.map(|message| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .h(px(ROW_PITCH - 2.))
                .px(px(9.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(secondary))
                .child(
                    div()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(message.into())),
                )
                .when(cue, |el| {
                    el.child(surfaces::menu_focus_cue(&view.tree, ROW_RADIUS, stroke, 0.))
                })
        });
        // No bar at rest. It shows while the pointer is over the rows.
        let position = div()
            .absolute()
            .inset_0()
            .opacity(0.)
            .group_hover(TREE, |bar| bar.opacity(1.))
            .child(viewport::list_cue(p, &view.scroll));
        div()
            .id(TREE)
            .relative()
            .w_full()
            .h(px(area.height))
            .min_h(px(area.height.min(LEAST_ROWS * ROW_PITCH)))
            // File messages in a wide sheet take their room from the rows.
            .flex_shrink(1000.)
            .when(live, |el| {
                el.group(TREE)
                    .track_focus(&view.tree)
                    .role(Role::Tree)
                    .aria_label(label)
                    .on_scroll(cx.listener(|host, _, _, cx| host.settle_scroll(cx)))
            })
            .child(rows)
            .children(message)
            .child(position)
            .when(live, |el| {
                el.child(
                    div()
                        .id("folder-news")
                        .absolute()
                        .size_0()
                        .role(Role::Status)
                        .aria_label(news)
                        .a11y_synthetic_children(|b| {
                            b.parent_node().set_live(accesskit::Live::Polite)
                        }),
                )
            })
            .into_any_element()
    }

    /// The first step before a folder is chosen, shaped like a row.
    fn choose_folder_row(
        &mut self,
        width: f32,
        live: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let place = browser::row(width, 0, RowKind::Folder);
        let id = "choose-folder";
        let face = button(
            self.tab_navigation,
            cx,
            p,
            id,
            text::BROWSE_FOLDERS,
            ButtonKind::Quiet,
        )
        .relative()
        .flex_none()
        .p_0()
        .w(px(place.face.width))
        .h(px(place.face.height));
        // Children start inside the border that a button reserves for focus.
        let inset = (BUTTON_BORDER, BUTTON_BORDER);
        let secondary = p.theme.files_secondary().rgb;
        self.sidebar_control(face, CHOOSE, live, cx, Self::browse_folders)
            .child(within(div(), place.icon, inset).child(Glyph::Folder.element(ICON, secondary)))
            .child(
                within(div(), place.label, inset)
                    .truncate()
                    .line_height(px(LABEL_LINE))
                    .child(gpui::Text::new_inaccessible(text::BROWSE_FOLDERS.into())),
            )
    }

    /// Build only the rows the list asks for.
    fn tree_rows(
        &self,
        range: Range<usize>,
        width: f32,
        live: bool,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(view) = &self.sidebar.view else {
            return Vec::new();
        };
        let inside = live && view.tree.is_focused(window);
        self.sessions
            .browser()
            .rows(range)
            .map(|row| {
                let focused = inside && row.focused;
                div()
                    .relative()
                    .w_full()
                    .h(px(ROW_PITCH))
                    .child(self.tree_row(&row, width, live, focused, p, cx))
                    .into_any_element()
            })
            .collect()
    }

    /// One entry. Only a folder reacts to the pointer. A file, link or
    /// unavailable item can be read, and nothing here opens it.
    fn tree_row(
        &self,
        row: &Row<'_>,
        width: f32,
        live: bool,
        focused: bool,
        p: Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let folder = row.kind == EntryKind::Folder;
        let kind = if folder {
            RowKind::Folder
        } else {
            RowKind::File
        };
        let place = browser::row(width, row.depth.into(), kind);
        let origin = (place.face.left, place.face.top);
        let id = row.target.key().id();
        let detail = row_detail(row);
        let troubled =
            row.kind == EntryKind::Unavailable || matches!(row.state, Some(FolderState::Failed(_)));
        let secondary = p.theme.files_secondary().rgb;
        let (ink, mark) = if troubled {
            let warning = p.theme.warning().rgb;
            (warning, warning)
        } else {
            (p.ink, secondary)
        };
        let label = row.label.to_owned();
        let quiet = p.theme.control(ButtonKind::Quiet);
        let reacts = live && folder;
        let epoch = self.sidebar.epoch;
        let entry = row.target;

        let disclosure = place.disclosure.map(|area| {
            let glyph = if row.expanded == Some(true) {
                Glyph::Open
            } else {
                Glyph::Closed
            };
            within(div(), area, origin)
                .flex()
                .items_center()
                .child(glyph.element(area.width, mark))
        });
        let name = within(div(), place.label, origin)
            .truncate()
            .line_height(px(LABEL_LINE))
            .text_color(rgb(ink))
            .when(folder, |el| el.font_weight(FOLDER_WEIGHT))
            .child(gpui::Text::new_inaccessible(label.clone().into()));
        let target = within(div().id("folder-target"), place.target, origin)
            .rounded(px(ROW_RADIUS))
            .when(live, |el| {
                let hint =
                    detail.map_or_else(|| label.clone(), |detail| format!("{label}\n{detail}"));
                el.tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone().into())).into())
            })
            .when_some(
                self.sidebar
                    .view
                    .as_ref()
                    .filter(|_| focused && self.tab_navigation),
                |el, view| {
                    let stroke = p.theme.focus_ring().stroke;
                    el.child(surfaces::menu_focus_cue(&view.tree, ROW_RADIUS, stroke, 0.))
                },
            );
        let target = if reacts {
            let pressed = quiet.pressed;
            let target = target
                .cursor_pointer()
                .active(move |style| style.bg(surfaces::color(pressed)));
            let press = modal::Target::Folder(epoch, entry.key());
            self.guarded_row(target, press, cx, move |host, window, cx| {
                host.toggle_folder(&entry, window, cx);
            })
        } else {
            target
        };
        let options = reacts.then(|| {
            let shown = focused && self.tab_navigation || self.sidebar.shows_options(&entry);
            let hover = quiet.hover;
            let button = within(div().id("folder-options"), place.context, origin)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ROW_RADIUS))
                .cursor_pointer()
                .opacity(if shown { 1. } else { 0. })
                .group_hover(ROW, |style| style.opacity(1.))
                .hover(move |style| style.opacity(1.).bg(surfaces::color(hover)))
                .tooltip(move |_, cx| cx.new(|_| Hint(p, text::FOLDER_OPTIONS.into())).into())
                .child(Glyph::Options.element(ICON, secondary));
            let press = modal::Target::FolderOptions(epoch, entry.key());
            self.guarded_row(button, press, cx, move |host, window, cx| {
                host.show_folder_options(&entry, window, cx);
            })
        });

        let face = within(div().id((ROW, id)), place.face, (0., 0.))
            .rounded(px(ROW_RADIUS))
            .text_size(px(pell_design::LABEL_SIZE))
            .when(reacts, |el| {
                let hover = quiet.hover;
                el.group(ROW)
                    .hover(move |style| style.bg(surfaces::color(hover)))
            })
            .child(target)
            .children(disclosure)
            .child(
                within(div(), place.icon, origin)
                    .child(row_glyph(row.kind, row.label).element(ICON, mark)),
            )
            .child(name)
            .children(options);
        if !live {
            return face;
        }
        let face = face
            .role(Role::TreeItem)
            .aria_label(label)
            .aria_level(usize::from(row.depth) + 1)
            .aria_position_in_set(row.place)
            .aria_size_of_set(row.siblings)
            .when_some(detail, |el, detail| el.aria_description(detail))
            .when_some(row.expanded, |el, expanded| el.aria_expanded(expanded))
            .when(focused, |el| el.aria_active_descendant());
        let face = self.row_action(
            face,
            accesskit::Action::Focus,
            cx,
            move |host, window, cx| {
                if host.sessions.browser_mut().focus(&entry)
                    && let Some(tree) = host.tree_focus()
                {
                    window.focus(&tree, cx);
                    cx.notify();
                }
            },
        );
        if !folder {
            return face;
        }
        let disclose = if row.expanded == Some(true) {
            accesskit::Action::Collapse
        } else {
            accesskit::Action::Expand
        };
        let toggle = move |host: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            host.toggle_folder(&entry, window, cx);
        };
        let face = self.row_action(face, accesskit::Action::Click, cx, toggle);
        let face = self.row_action(face, disclose, cx, toggle);
        self.row_action(
            face,
            accesskit::Action::ShowContextMenu,
            cx,
            move |host, window, cx| host.show_folder_options(&entry, window, cx),
        )
    }

    /// Offer an action to assistive technology while the row's sidebar lasts.
    fn row_action(
        &self,
        row: Stateful<Div>,
        action: accesskit::Action,
        cx: &Context<Self>,
        act: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let epoch = self.sidebar.epoch;
        let host = cx.weak_entity();
        row.on_a11y_action(action, move |_, window, cx| {
            let _ = host.update(cx, |host, cx| {
                if host.sidebar_current(epoch) {
                    act(host, window, cx);
                }
            });
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::window::browser::Browser;
    use std::{
        fs,
        path::{Path, PathBuf},
    };

    #[test]
    fn a_scroll_rests_on_a_whole_row_at_any_scale() {
        for scale in [1., 1.1, 1.25, 1.5, 2.] {
            // GPUI lays out rows a whole number of device pixels high.
            let pitch = (ROW_PITCH * scale - 0.5_f32).ceil() / scale;
            let (rows, fits) = (40, 9);
            let viewport = fits as f32 * ROW_PITCH;
            let content = pitch * rows as f32;
            let near = |at: f32, row: f32| {
                let rest = rest(at, viewport, content, rows).unwrap_or(at);
                assert!((rest - row * pitch).abs() < 0.02, "{scale} {at} {rest}");
            };
            near(0., 0.);
            near(pitch * 3.4, 3.);
            near(pitch * 3.6, 4.);
            near(pitch * 7., 7.);
        }
        // The end keeps the last row in view.
        let content = ROW_PITCH * 40.;
        let end = ROW_PITCH * 31.;
        assert_eq!(rest(end, ROW_PITCH * 9., content, 40), None);
        assert_eq!(rest(end - 3., ROW_PITCH * 9., content, 40), Some(end));
        // Nothing to rest on.
        assert_eq!(rest(0., 100., 0., 0), None);
        assert_eq!(rest(5., 100., 0., 4), None);
    }

    #[test]
    fn an_empty_tree_says_why_and_never_calls_a_failure_empty() {
        use FolderState::{Failed, Loading, Ready, Unlisted};
        let say = |state| empty_message(state, false, false, false);
        assert_eq!(say(None), None);
        assert_eq!(say(Some(Ready)), Some(text::EMPTY_FOLDER));
        for state in [Unlisted, Loading] {
            assert_eq!(say(Some(state)), Some(text::LOADING_FOLDER));
        }
        for error in [
            BrowseError::Missing,
            BrowseError::Denied,
            BrowseError::Offline,
            BrowseError::Replaced,
            BrowseError::NotFolder,
            BrowseError::Unsupported,
            BrowseError::Failed,
        ] {
            let message = browse_error(error);
            for filtering in [false, true] {
                let shown = empty_message(Some(Failed(error)), false, filtering, filtering);
                assert_eq!(shown, Some(message));
            }
            assert!(![text::EMPTY_FOLDER, text::NO_MATCHES].contains(&message));
        }
        // Matches that are still on their way are not missing.
        assert_eq!(empty_message(Some(Ready), false, true, true), None);
        let none = empty_message(Some(Ready), false, true, false);
        assert_eq!(none, Some(text::NO_MATCHES));
        // The first folder is opening.
        let opening = empty_message(None, true, false, false);
        assert_eq!(opening, Some(text::LOADING_FOLDER));
    }

    /// A folder on disk, removed at the end of a test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str, files: &[&str]) -> Self {
            let temporary = std::env::temp_dir()
                .canonicalize()
                .expect("temporary folder");
            let root = temporary.join(format!("pell-tree-{name}-{}", std::process::id()));
            for file in files {
                let path = root.join(file);
                fs::create_dir_all(path.parent().expect("parent")).expect("folder");
                fs::write(path, "").expect("file");
            }
            Self(root)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn finish(browser: &mut Browser) {
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
    }

    fn browse(root: &Path) -> Browser {
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(root.to_owned())));
        finish(&mut browser);
        browser
    }

    fn labels(browser: &Browser) -> Vec<String> {
        let rows = browser.rows(0..browser.count());
        rows.map(|row| row.label.to_owned()).collect()
    }

    #[test]
    fn tree_keys_walk_a_real_folder_in_name_order() {
        let folder = Folder::new("keys", &["Transport/Route.json", "Trail.js", "a.md"]);
        let mut browser = browse(&folder.0);
        let closed = labels(&browser);
        let row = closed
            .iter()
            .position(|label| label == "Transport")
            .expect("folder row");
        assert_eq!(closed.len(), 3);

        browser.move_focus(tree_move("home").expect("home"));
        for _ in 0..row {
            browser.move_focus(tree_move("down").expect("down"));
        }
        assert_eq!(browser.focused_row(), Some(row));
        // Right opens the folder, then steps into it. Left reverses both.
        browser.move_focus(tree_move("right").expect("right"));
        finish(&mut browser);
        assert_eq!(browser.count(), 4);
        browser.move_focus(tree_move("right").expect("right"));
        let child = browser.row(row + 1).expect("child");
        assert!(child.focused);
        assert_eq!((child.label, child.depth), ("Route.json", 1));
        assert_eq!(row_glyph(child.kind, child.label), Glyph::Data);
        for _ in 0..2 {
            browser.move_focus(tree_move("left").expect("left"));
        }
        assert_eq!(labels(&browser), closed);
        for key in ["enter", "space", "tab", "a", "pagedown"] {
            assert_eq!(tree_move(key), None);
        }
    }

    #[test]
    fn a_folder_that_vanished_keeps_its_row_and_explains_itself() {
        let folder = Folder::new("gone", &["Reading/Alps.md"]);
        let mut browser = browse(&folder.0);
        let entry = browser.row(0).expect("folder").target;
        assert_eq!(row_detail(&browser.row(0).expect("folder")), None);
        fs::remove_dir_all(folder.0.join("Reading")).expect("remove");
        assert!(browser.toggle(&entry));
        finish(&mut browser);
        let row = browser.row(0).expect("failed folder");
        assert!(matches!(row.state, Some(FolderState::Failed(_))));
        assert!(row_detail(&row).is_some());
    }
}
