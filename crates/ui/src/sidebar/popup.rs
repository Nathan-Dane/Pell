//! The menus that open from the sidebar's own controls: sorting and browsing,
//! and a folder's options. They list only what works now.
use super::{CONTROLS, FIRST_ITEM, Mode, SORT, Sidebar, control_id};
use crate::{
    Host, Palette, controls,
    desktop::close_request,
    icon::{Icon, lead},
    modal,
    new_note::file_shortcut,
};
use gpui::{
    Context, Div, FontWeight, KeyDownEvent, Pixels, Role, ScrollHandle, SharedString, Size,
    Stateful, TextRun, Toggled, Window, WindowTextSystem, div, point, prelude::*, px, rgb,
};
use pell_design::{
    CONTROL_HEIGHT,
    appearance::MENU_INSET,
    placement::browser::{self, Area},
};
use pell_views::{
    presentation::{
        files::labels as text,
        sidebar::{EntryKind, Target as Entry},
    },
    tool::Tool,
    window::browser::Browser,
};

/// The most items any of these menus has.
pub(super) const MAX_ITEMS: usize = 3;
const CAPTION_SIZE: f32 = 12.;
const CAPTION_LINE: f32 = CAPTION_SIZE * 1.42;
/// Left of a caption, and right of it.
const CAPTION_INDENT: f32 = 9.;
const RULE_INDENT: f32 = 6.;
/// The part of a row's width that a rule crosses.
const RULE_WIDTH: f32 = 0.94;

pub(super) enum Kind {
    /// Sort and browse. Leaving or entering the full sidebar closes it.
    Sort {
        full: bool,
    },
    Folder(Entry, String),
}

pub(super) struct Popup {
    pub kind: Kind,
    /// The control it opened from, in the window it was measured in.
    anchor: Area,
    client: Size<Pixels>,
    /// A caption too tall for the window. Every menu starts at its first line.
    caption: ScrollHandle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Browse,
    Full,
    Restore,
    Name,
    Enter,
}

impl Item {
    fn label(self) -> &'static str {
        match self {
            Self::Name => text::SORT_NAME,
            Self::Browse => Tool::BrowseFolders.label(),
            Self::Full => Tool::FullSidebar.label(),
            Self::Restore => Tool::RestoreSidebar.label(),
            Self::Enter => Tool::BrowseFolder.label(),
        }
    }

    fn icon(self) -> Icon {
        match self {
            // The chosen order, not a command.
            Self::Name => Icon::Check,
            Self::Browse => Tool::BrowseFolders.icon(),
            Self::Full => Tool::FullSidebar.icon(),
            Self::Restore => Tool::RestoreSidebar.icon(),
            Self::Enter => Tool::BrowseFolder.icon(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Caption,
    Rule,
    Item(Item),
}

/// A folder's options, below its name.
const FOLDER: &[Part] = &[Part::Caption, Part::Item(Item::Enter)];

impl Kind {
    fn parts(&self) -> &'static [Part] {
        match self {
            Self::Sort { full: false } => &[
                Part::Item(Item::Browse),
                Part::Item(Item::Full),
                Part::Rule,
                Part::Caption,
                Part::Item(Item::Name),
            ],
            Self::Sort { full: true } => &[
                Part::Item(Item::Browse),
                Part::Item(Item::Restore),
                Part::Rule,
                Part::Caption,
                Part::Item(Item::Name),
            ],
            Self::Folder(..) => FOLDER,
        }
    }

    fn items(&self) -> impl Iterator<Item = Item> + use<> {
        self.parts().iter().filter_map(|part| match part {
            Part::Item(item) => Some(*item),
            Part::Caption | Part::Rule => None,
        })
    }

    fn caption(&self) -> &str {
        match self {
            Self::Sort { .. } => text::SORT_BY,
            Self::Folder(_, name) => name,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Sort { .. } => text::SORT,
            Self::Folder(..) => text::FOLDER_OPTIONS,
        }
    }

    /// Whether the folder this menu acts on has left the tree. Opening the menu
    /// focused its row, and that focus moves on only when the row is gone.
    pub(super) fn is_gone(&self, browser: &Browser) -> bool {
        let Self::Folder(entry, _) = self else {
            return false;
        };
        let row = browser.focused_row().and_then(|row| browser.row(row));
        row.is_none_or(|row| row.kind != EntryKind::Folder || row.target.key() != entry.key())
    }
}

impl Part {
    /// The least space above and below. Neighbors share the larger of the two
    /// that meet, and the card's padding stays outside them.
    fn space(self) -> (f32, f32) {
        match self {
            Self::Caption => (4., 5.),
            Self::Rule => (3., 3.),
            Self::Item(_) => (0., 0.),
        }
    }
}

/// These menus have taller rows than others, except where touch needs more.
fn row_height(shared: f32) -> f32 {
    shared.max(CONTROL_HEIGHT)
}

fn caption_width(menu: f32) -> f32 {
    (menu - 2. * (MENU_INSET + CAPTION_INDENT)).max(0.)
}

/// The lines a caption wraps to. This shapes the text as painting does, with the
/// same fonts, so a word too long for a line breaks at the same letter.
fn caption_lines(
    text: &WindowTextSystem,
    caption: SharedString,
    run: TextRun,
    width: f32,
) -> usize {
    text.shape_text(caption, px(CAPTION_SIZE), &[run], Some(px(width)), None)
        .map_or(1, |lines| {
            lines
                .iter()
                .map(|line| line.wrap_boundaries().len() + 1)
                .sum()
        })
}

/// The height of a caption with this many lines. Further lines have the height
/// they are painted with, which is a whole number of device pixels.
fn caption_height(lines: usize, painted: f32) -> f32 {
    CAPTION_LINE + lines.saturating_sub(1) as f32 * painted
}

/// The whole lines in this height. Rounding can leave it just short of one.
fn whole_lines(height: f32, painted: f32) -> f32 {
    (height / painted + 0.01).floor()
}

/// Shorten a caption that would push the menu past this height to the whole
/// lines that fit. It scrolls on its own, so the items below stay in view.
fn fit_caption(parts: &[Part], row: f32, caption: f32, painted: f32, max_height: f32) -> f32 {
    let room = max_height - height(parts, row, 0.);
    if caption <= room.max(CAPTION_LINE) {
        return caption;
    }
    whole_lines(room, painted).max(1.) * painted
}

/// How far down a page key moves a caption that shows this much of itself and
/// can move by `limit`. It stops at whole lines, also after the pointer stopped
/// between two, and pages share a line. Other keys, and a caption that fits, are
/// left alone.
fn page_caption(key: &str, top: f32, shown: f32, limit: f32, painted: f32) -> Option<f32> {
    if limit < painted / 2. {
        return None;
    }
    // GPUI can round the text up by a device pixel, and it rounds the limit, so
    // the pointer can go a little past the last line. Pages count from that line.
    let end = ((limit / painted).round() * painted).min(limit);
    let top = top.min(end);
    let page = (whole_lines(shown, painted) - 1.).max(1.);
    let line = match key {
        "pagedown" => whole_lines(top, painted) + page,
        // The first line shown whole becomes the last.
        "pageup" => (top / painted - 0.01).ceil() - page,
        _ => return None,
    };
    Some((line * painted).clamp(0., end))
}

/// Each part of a menu this wide, from the menu's own corner.
fn layout(parts: &[Part], row: f32, caption: f32, width: f32) -> Vec<Area> {
    let inner = (width - 2. * MENU_INSET).max(0.);
    let mut bottom = MENU_INSET;
    let mut below = 0_f32;
    parts
        .iter()
        .map(|part| {
            let (above, after) = part.space();
            let (indent, width, height) = match part {
                Part::Caption => (CAPTION_INDENT, caption_width(width), caption),
                Part::Rule => (RULE_INDENT, inner * RULE_WIDTH, 1.),
                Part::Item(_) => (0., inner, row),
            };
            let area = Area {
                left: MENU_INSET + indent,
                top: bottom + below.max(above),
                width,
                height,
            };
            bottom = area.top + height;
            below = after;
            area
        })
        .collect()
}

/// A menu's full height. Every menu ends with an item, and its width does not
/// change the height.
fn height(parts: &[Part], row: f32, caption: f32) -> f32 {
    let last = layout(parts, row, caption, 0.).pop();
    last.map_or(0., |area| area.top + area.height) + MENU_INSET
}

/// Whether a key would act on the window or a document behind the menu.
fn reaches_window(event: &KeyDownEvent) -> bool {
    event.keystroke.key == "tab"
        || file_shortcut(event).is_some()
        || close_request(event, false).is_some()
}

/// The item a key moves to. It stays in the menu and wraps at each end.
fn step(at: usize, count: usize, key: &str, shift: bool) -> Option<usize> {
    Some(match key {
        "home" => 0,
        "end" => count - 1,
        "up" => (at + count - 1) % count,
        "tab" if shift => (at + count - 1) % count,
        "down" | "tab" => (at + 1) % count,
        _ => return None,
    })
}

impl Sidebar {
    /// Drop the menu when another surface takes the focus.
    pub(crate) fn retire_popup(&mut self) {
        self.popup = None;
    }

    /// Whether this folder's options are open, which keeps their button shown.
    pub(super) fn shows_options(&self, entry: &Entry) -> bool {
        matches!(&self.popup, Some(Popup { kind: Kind::Folder(shown, _), .. })
            if shown.key() == entry.key())
    }

    pub(super) fn sorting(&self) -> bool {
        matches!(
            &self.popup,
            Some(Popup {
                kind: Kind::Sort { .. },
                ..
            })
        )
    }
}

impl Popup {
    fn new(kind: Kind, anchor: Area, client: Size<Pixels>) -> Self {
        Self {
            kind,
            anchor,
            client,
            caption: ScrollHandle::new(),
        }
    }

    /// Turn a page of the caption. Any page key it takes shows the focus, also at
    /// either end, because a pointer may have opened the menu.
    fn turn_page(
        &self,
        key: &str,
        shown: Pixels,
        limit: Pixels,
        painted: Pixels,
        tab_navigation: &mut bool,
    ) -> bool {
        let top = -f32::from(self.caption.offset().y);
        let next = page_caption(key, top, shown.into(), limit.into(), painted.into());
        let Some(next) = next else {
            return false;
        };
        self.caption.set_offset(point(px(0.), px(-next)));
        *tab_navigation = true;
        true
    }

    #[cfg(test)]
    pub(super) fn at_origin() -> Self {
        let anchor = Area {
            left: 0.,
            top: 0.,
            width: 28.,
            height: 30.,
        };
        Self::new(Kind::Sort { full: false }, anchor, Size::default())
    }
}

impl Host {
    pub(super) fn open_popup(
        &mut self,
        kind: Kind,
        anchor: Area,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.sidebar_ready() || self.sidebar.mode() == Mode::Hidden {
            return;
        }
        // The menu covers the edge, so nothing may still be dragging it.
        self.end_sidebar_drag(cx);
        self.press = None;
        self.end_input(window, cx);
        self.modal_press = None;
        self.sidebar.popup = Some(Popup::new(kind, anchor, window.viewport_size()));
        self.tab_navigation = window.last_input_was_keyboard();
        let first = self.button_focus(control_id(FIRST_ITEM), cx).clone();
        self.focus_control(&first, window, cx);
        cx.notify();
    }

    /// Close the menu and return to the control it opened from.
    pub(super) fn close_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Kind> {
        let popup = self.sidebar.popup.take()?;
        self.modal_press = None;
        let focus = match popup.kind {
            Kind::Sort { .. } => Some(self.button_focus(control_id(SORT), cx).clone()),
            Kind::Folder(..) => self.tree_focus(),
        };
        if let Some(focus) = focus {
            window.focus(&focus, cx);
        }
        cx.notify();
        Some(popup.kind)
    }

    /// A menu ends with the space it was placed in, with the folder it acts on
    /// or when another surface takes over. Until then it keeps the focus and
    /// stays below its button. Run this before anything is placed.
    pub(super) fn settle_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = &self.sidebar.popup else {
            return;
        };
        if !self.sidebar_ready() {
            self.sidebar.popup = None;
            return;
        }
        if popup.client != window.viewport_size() || popup.kind.is_gone(self.sessions.browser()) {
            self.close_popup(window, cx);
            return;
        }
        let count = popup.kind.items().count();
        let sorting = self.sidebar.sorting();
        // Assistive technology can move focus behind the menu.
        if !(0..count).any(|item| self.sidebar_control_focused(FIRST_ITEM + item, window)) {
            let first = self.button_focus(control_id(FIRST_ITEM), cx).clone();
            window.focus(&first, cx);
        }
        // A folder that finished opening can add or remove the location row.
        let sort = self.sidebar_contents(window, cx).sort.target;
        if let Some(popup) = self.sidebar.popup.as_mut().filter(|_| sorting) {
            popup.anchor = sort;
        }
    }

    /// Keep window and document shortcuts from acting behind an open menu,
    /// wherever the focus is. Return false without one.
    pub(crate) fn hold_popup_key(
        &self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.sidebar.popup.is_none() {
            return false;
        }
        if reaches_window(event) {
            window.prevent_default();
            cx.stop_propagation();
        }
        true
    }

    pub(super) fn popup_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(popup) = &self.sidebar.popup else {
            return false;
        };
        let key = &event.keystroke;
        let m = key.modifiers;
        if m.control || m.alt || m.platform {
            return reaches_window(event);
        }
        if key.key == "escape" {
            if !event.is_held {
                self.close_popup(window, cx);
            }
            return true;
        }
        // The item keeps the focus and stays in view while the name moves.
        let shown = popup.caption.bounds().size.height;
        let limit = popup.caption.max_offset().y;
        let painted = window.pixel_snap(px(CAPTION_LINE));
        if !m.shift && popup.turn_page(&key.key, shown, limit, painted, &mut self.tab_navigation) {
            cx.notify();
            return true;
        }
        let count = popup.kind.items().count();
        let at = (FIRST_ITEM..CONTROLS)
            .position(|slot| self.sidebar_control_focused(slot, window))
            .unwrap_or_default();
        let Some(next) = step(at, count, &key.key, m.shift) else {
            return false;
        };
        let focus = self.button_focus(control_id(FIRST_ITEM + next), cx).clone();
        self.tab_navigation = true;
        window.focus(&focus, cx);
        cx.notify();
        true
    }

    fn choose_item(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.close_popup(window, cx);
        match (item, kind) {
            (Item::Browse, Some(_)) => self.browse_folders(window, cx),
            (Item::Full | Item::Restore, Some(_)) => {
                self.sidebar.toggle_full();
                cx.notify();
            }
            (Item::Enter, Some(Kind::Folder(entry, _))) => self.enter_folder(&entry, window, cx),
            // Rows are always in this order, so choosing it only confirms it.
            (Item::Name, _) | (_, None) | (Item::Enter, Some(Kind::Sort { .. })) => {}
        }
    }

    /// The open menu over a layer that closes it, in front of the sidebar.
    pub(super) fn popup_layer(
        &mut self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let popup = self.sidebar.popup.as_ref()?;
        let mut menu = controls::MenuStyle::new(p, pell_platform::primary_pointer(window));
        let row = row_height(menu.row_height.into());
        menu.row_height = px(row);
        let client = window.viewport_size();
        let client = (client.width.into(), client.height.into());
        let parts = popup.kind.parts();
        let caption = SharedString::from(popup.kind.caption().to_owned());
        // Neither the width nor the limit depends on the height.
        let space = browser::popup(client, popup.anchor, 0.);
        let mut run = window.text_style().to_run(caption.len());
        run.font.weight = FontWeight::SEMIBOLD;
        // Layout rounds the caption's width and line height to device pixels.
        let wrap = window.pixel_snap(px(caption_width(space.width)));
        let lines = caption_lines(window.text_system(), caption.clone(), run, wrap.into());
        let painted = window.pixel_snap(px(CAPTION_LINE)).into();
        let tall = caption_height(lines, painted);
        let tall = fit_caption(parts, row, tall, painted, space.max_height);
        let place = browser::popup(client, popup.anchor, height(parts, row, tall));
        let label = popup.kind.label();
        let scroll = popup.caption.clone();
        let mut slot = FIRST_ITEM;
        let mut content = Vec::new();
        let mut bottom = MENU_INSET;
        for (part, area) in parts.iter().zip(layout(parts, row, tall, place.width)) {
            let gap = px(area.top - bottom);
            bottom = area.top + area.height;
            let indent = px(area.left - MENU_INSET);
            content.push(match part {
                Part::Rule => modal::menu_rule(p)
                    .mt(gap)
                    .mb_0()
                    .ml(indent)
                    .mr_0()
                    .w(px(area.width))
                    .into_any_element(),
                Part::Caption => div()
                    .id("files-popup-caption")
                    .flex_none()
                    .mt(gap)
                    .ml(indent)
                    .w(px(area.width))
                    .h(px(area.height))
                    .overflow_y_scroll()
                    .track_scroll(&scroll)
                    .whitespace_normal()
                    .text_size(px(CAPTION_SIZE))
                    .line_height(px(CAPTION_LINE))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.theme.files_secondary().rgb))
                    .child(gpui::text!(id = "files-popup-name", caption.clone()))
                    .into_any_element(),
                Part::Item(item) => {
                    let row = self.popup_item(*item, slot, menu, cx).mt(gap);
                    slot += 1;
                    row.into_any_element()
                }
            });
        }
        let card = modal::menu_card("files-popup", p)
            .absolute()
            .left(px(place.left))
            .top(px(place.top))
            .w(px(place.width))
            .max_h(px(place.max_height))
            .occlude()
            .role(Role::Menu)
            .aria_label(label)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .children(content);
        Some(
            div()
                .id("files-popup-layer")
                .absolute()
                .inset_0()
                .occlude()
                .on_any_mouse_down(cx.listener(|host, event, window, cx| {
                    window.prevent_default();
                    controls::clear_focus_cues(host, event, window, cx);
                    host.close_popup(window, cx);
                    cx.stop_propagation();
                }))
                .child(card.on_any_mouse_down(|_, _, cx| cx.stop_propagation())),
        )
    }

    fn popup_item(
        &mut self,
        item: Item,
        slot: usize,
        menu: controls::MenuStyle,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = menu.palette;
        let focus = self.button_focus(control_id(slot), cx).clone();
        let kind = controls::ButtonKind::Quiet;
        let id = item.label();
        let row = controls::styled_menu_row(self.tab_navigation, cx, menu, id, id, kind, &focus)
            .justify_start()
            .map(|row| match item {
                Item::Name => row.role(Role::MenuItemRadio).aria_toggled(Toggled::True),
                Item::Browse | Item::Full | Item::Restore | Item::Enter => row.role(Role::MenuItem),
            })
            .child(lead(item.icon(), p.ink))
            .child(gpui::Text::new_inaccessible(item.label().into()));
        let target = modal::Target::Sidebar(self.sidebar.epoch, slot);
        self.guarded_action(row, target, &focus, cx, move |host, window, cx| {
            host.choose_item(item, window, cx);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{NoopTextSystem, TextSystem};
    use pell_design::appearance::{COARSE_MENU_ROW_HEIGHT, MENU_ROW_HEIGHT};
    use std::sync::Arc;

    #[test]
    fn sorting_offers_the_picker_the_other_size_and_the_order() {
        for (full, size, label, icon) in [
            (false, Item::Full, "Full sidebar", Icon::SidebarFull),
            (true, Item::Restore, "Restore sidebar", Icon::SidebarRestore),
        ] {
            let menu = Kind::Sort { full };
            // The rule and caption come between the actions and the order.
            assert_eq!(
                menu.parts(),
                [
                    Part::Item(Item::Browse),
                    Part::Item(size),
                    Part::Rule,
                    Part::Caption,
                    Part::Item(Item::Name),
                ]
            );
            assert_eq!(menu.items().count(), MAX_ITEMS);
            assert_eq!((size.label(), size.icon()), (label, icon));
        }
    }

    fn near(actual: f32, expected: f32) {
        assert!((actual - expected).abs() < 0.02, "{actual} != {expected}");
    }

    fn check(parts: &[Part], row: f32, width: f32, expected: &[[f32; 4]], total: f32) {
        let areas = layout(parts, row, CAPTION_LINE, width);
        assert_eq!(areas.len(), expected.len());
        for (area, [left, top, width, height]) in areas.into_iter().zip(expected) {
            near(area.left, *left);
            near(area.top, *top);
            near(area.width, *width);
            near(area.height, *height);
        }
        near(height(parts, row, CAPTION_LINE), total);
    }

    #[test]
    fn a_rule_and_the_caption_below_it_share_their_space() {
        let fine = row_height(MENU_ROW_HEIGHT);
        let coarse = row_height(COARSE_MENU_ROW_HEIGHT);
        assert_eq!((fine, coarse), (32., 36.));
        for full in [false, true] {
            let menu = Kind::Sort { full };
            let expected = [
                [5., 5., 284., 32.],
                [5., 37., 284., 32.],
                [11., 72., 266.96, 1.],
                [14., 77., 266., 17.04],
                [5., 99.04, 284., 32.],
            ];
            check(menu.parts(), fine, 294., &expected, 136.04);
            let expected = [
                [5., 5., 284., 36.],
                [5., 41., 284., 36.],
                [11., 80., 266.96, 1.],
                [14., 85., 266., 17.04],
                [5., 107.04, 284., 36.],
            ];
            check(menu.parts(), coarse, 294., &expected, 148.04);
            // A narrower menu keeps its insets, and the rule its share.
            let expected = [
                [5., 5., 190., 32.],
                [5., 37., 190., 32.],
                [11., 72., 178.6, 1.],
                [14., 77., 172., 17.04],
                [5., 99.04, 190., 32.],
            ];
            check(menu.parts(), fine, 200., &expected, 136.04);
        }
    }

    #[test]
    fn a_folder_menu_keeps_its_caption_below_the_padding() {
        let expected = [[14., 9., 266., 17.04], [5., 31.04, 284., 32.]];
        check(FOLDER, 32., 294., &expected, 68.04);
        let expected = [[14., 9., 266., 17.04], [5., 31.04, 284., 36.]];
        check(FOLDER, 36., 294., &expected, 72.04);
    }

    #[test]
    fn a_long_folder_name_wraps_between_words_and_inside_one() {
        let fonts = Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new())));
        let text = WindowTextSystem::new(fonts);
        // Every letter here is 7.2 px wide, and an emoji twice that.
        let lines = |name: &str, width| {
            let run = gpui::TextStyle::default().to_run(name.len());
            caption_lines(&text, name.to_owned().into(), run, width)
        };
        let width = caption_width(294.);
        assert_eq!(width, 266.);
        for (name, expected) in [
            (text::SORT_BY.to_owned(), 1),
            ("a".repeat(36), 1),
            ("a".repeat(37), 2),
            ("a".repeat(100), 3),
            (format!("{} {}", "a".repeat(30), "b".repeat(30)), 2),
            ("\u{1f4c1}".repeat(40), 3),
        ] {
            assert_eq!(lines(&name, width), expected, "{name}");
        }
        assert_eq!(lines(&"a".repeat(36), caption_width(200.)), 2);
    }

    #[test]
    fn a_wrapped_caption_moves_only_what_is_below_it() {
        // At 100%, 125%, 150% and 200%.
        for scale in [1_f32, 1.25, 1.5, 2.] {
            let painted = (CAPTION_LINE * scale).round() / scale;
            assert_eq!(caption_height(1, painted), CAPTION_LINE);
            for lines in 1..=6 {
                let caption = caption_height(lines, painted);
                // The box and its text round to the same device pixels.
                let text = lines as f32 * painted * scale;
                near((caption * scale).round(), text);
                let [name, item] = layout(FOLDER, 32., caption, 294.)[..] else {
                    panic!("a caption and one item");
                };
                near(name.top, 9.);
                near(name.height, caption);
                near(item.top, 9. + caption + 5.);
                near(height(FOLDER, 32., caption), 68.04 + caption - CAPTION_LINE);
            }
        }
    }

    /// A caption line as painted at each supported scale.
    fn painted_lines() -> [f32; 5] {
        [1_f32, 1.25, 1.5, 1.75, 2.].map(|scale| (CAPTION_LINE * scale).round() / scale)
    }

    #[test]
    fn an_oversized_caption_shows_whole_lines_and_leaves_its_items_in_view() {
        let anchor = Area {
            left: 238.,
            top: 300.,
            width: 26.,
            height: 30.,
        };
        for (row, painted) in [32., 36.]
            .into_iter()
            .flat_map(|row| painted_lines().map(|painted| (row, painted)))
        {
            let space = browser::popup((430., 390.), anchor, 0.);
            let fit = |lines| {
                let caption = caption_height(lines, painted);
                fit_caption(FOLDER, row, caption, painted, space.max_height)
            };
            // A caption that fits keeps its height.
            assert_eq!(fit(1), CAPTION_LINE);
            assert_eq!(fit(3), caption_height(3, painted));
            let caption = fit(60);
            let lines = caption / painted;
            near(lines, lines.round());
            let tall = height(FOLDER, row, caption);
            assert!(tall <= space.max_height + 0.01);
            assert!(tall + painted > space.max_height, "one more line fits");
            let place = browser::popup((430., 390.), anchor, tall);
            assert_eq!(
                (place.width, place.max_height),
                (space.width, space.max_height)
            );
            near(place.top + tall, 382.);
            let item = layout(FOLDER, row, caption, place.width)[1];
            near(item.top + item.height + MENU_INSET, tall);
        }
        // Without any room it keeps one line, and the whole menu scrolls.
        assert_eq!(fit_caption(FOLDER, 32., 500., 17., 20.), 17.);
    }

    #[test]
    fn page_keys_stop_at_whole_lines_and_repeat_one() {
        let space = browser::popup((430., 390.), Popup::at_origin().anchor, 0.);
        for (lines, painted) in [18, 19, 60]
            .into_iter()
            .flat_map(|lines| painted_lines().map(|painted| (lines, painted)))
        {
            let caption = caption_height(lines, painted);
            let shown = fit_caption(FOLDER, 32., caption, painted, space.max_height);
            let limit = lines as f32 * painted - shown;
            let page = (shown / painted).round() - 1.;
            let turn = |key, top| page_caption(key, top, shown, limit, painted);
            let mut top = 0.;
            // One more press than it takes stays at the end.
            for press in 1..=lines {
                top = turn("pagedown", top).expect("a page down");
                near(top, (press as f32 * page * painted).min(limit));
            }
            near(top, limit);
            for press in 1..=lines {
                top = turn("pageup", top).expect("a page up");
                near(top, (limit - press as f32 * page * painted).max(0.));
            }
            assert_eq!(top, 0.);
            // The pointer can stop between two lines. The next page is aligned
            // again and repeats a line that was whole.
            let between = 1.5 * painted;
            near(
                turn("pagedown", between).expect("a page down"),
                ((1. + page) * painted).min(limit),
            );
            assert_eq!(turn("pageup", between), Some(0.));
            // The items keep every other key.
            for key in [
                "up", "down", "home", "end", "tab", "enter", "space", "escape",
            ] {
                assert_eq!(turn(key, 0.), None, "{key}");
            }
        }
    }

    #[test]
    fn pages_end_at_the_last_line_when_the_limit_is_rounded() {
        let space = browser::popup((430., 390.), Popup::at_origin().anchor, 0.);
        for scale in [1_f32, 1.25, 1.5, 1.75, 2.] {
            let painted = (CAPTION_LINE * scale).round() / scale;
            for lines in [17, 60] {
                let caption = caption_height(lines, painted);
                let shown = fit_caption(FOLDER, 32., caption, painted, space.max_height);
                let last = lines as f32 * painted - shown;
                let page = shown - painted;
                // The text can be a device pixel taller than its lines, and the
                // limit has two decimals.
                for extra in [0., 1.] {
                    let limit = ((last + extra / scale) * 100.).round() / 100.;
                    let turn = |key, top| {
                        page_caption(key, top, shown, limit, painted).expect("a page key")
                    };
                    let mut top = 0.;
                    for _ in 0..lines {
                        top = turn("pagedown", top);
                        assert!(top <= limit);
                    }
                    near(top, last);
                    // The pointer stops at the limit itself. The first line there
                    // becomes the last one of the page before.
                    near(turn("pagedown", limit), last);
                    near(turn("pageup", limit), (last - page).max(0.));
                    assert_eq!(turn("pageup", limit), turn("pageup", top));
                }
            }
        }
        // 17 lines at 150%, with 14 shown and 79 device pixels to scroll.
        let painted = 26. / 1.5;
        let end = page_caption("pagedown", 0., 14. * painted, 52.67, painted);
        near(end.expect("a page down") * 1.5, 78.);
    }

    #[test]
    fn a_page_key_shows_the_focus_after_a_pointer_opened_the_menu() {
        let menu = Popup::at_origin();
        let press = |key: &str, limit: f32| {
            let mut tab_navigation = false;
            let used = menu.turn_page(key, px(255.), px(limit), px(17.), &mut tab_navigation);
            assert_eq!(used, tab_navigation, "{key}");
            used
        };
        // At the start, on the way and at the end.
        for (key, offset) in [
            ("pageup", 0.),
            ("pagedown", -51.),
            ("pagedown", -51.),
            ("pageup", 0.),
        ] {
            assert!(press(key, 51.), "{key}");
            assert_eq!(menu.caption.offset().y, px(offset), "{key}");
        }
        // Neither another key nor a caption that fits takes it.
        assert!(!press("a", 51.));
        assert!(!press("pagedown", 0.));
        assert_eq!(menu.caption.offset().y, px(0.));
    }

    #[test]
    fn a_new_menu_starts_at_the_first_line_of_its_caption() {
        let read = Popup::at_origin();
        read.caption.set_offset(point(px(0.), px(-64.)));
        assert_eq!(Popup::at_origin().caption.offset().y, px(0.));
        assert_eq!(read.caption.offset().y, px(-64.));
    }

    #[test]
    fn menus_align_with_their_trigger_and_stay_in_the_window() {
        let sort = |left| Area {
            left,
            top: 75.,
            width: 28.,
            height: 30.,
        };
        for (client, full, trigger, left) in [
            ((740., 510.), false, 204., 204.),
            // In the full sidebar it ends with the button.
            ((740., 510.), true, 656., 390.),
            ((1080., 720.), true, 996., 730.),
            // The smallest window keeps a margin on the right.
            ((430., 390.), false, 204., 128.),
            ((430., 390.), true, 346., 80.),
        ] {
            let tall = height(Kind::Sort { full }.parts(), 32., CAPTION_LINE);
            let place = browser::popup(client, sort(trigger), tall);
            assert_eq!((place.left, place.top, place.width), (left, 111., 294.));
            assert!(tall <= place.max_height);
        }
        // Without room below, the whole menu moves up to the bottom margin.
        let low = Area {
            left: 238.,
            top: 420.,
            width: 26.,
            height: 30.,
        };
        for parts in [FOLDER, Kind::Sort { full: false }.parts()] {
            for row in [32., 36.] {
                let tall = height(parts, row, CAPTION_LINE);
                let place = browser::popup((740., 510.), low, tall);
                near(place.top + tall, 502.);
            }
        }
    }

    #[test]
    fn window_and_document_shortcuts_stop_at_the_menu() {
        let event = |key: &'static str, primary: bool| {
            let mut keystroke = gpui::Keystroke::parse(key).expect("key");
            if primary {
                keystroke.modifiers.platform = cfg!(target_os = "macos");
                keystroke.modifiers.control = !cfg!(target_os = "macos");
            }
            KeyDownEvent {
                keystroke,
                is_held: false,
                prefer_character_input: false,
            }
        };
        for key in ["tab", "shift-tab", "ctrl-tab", "ctrl-shift-tab", "alt-tab"] {
            assert!(reaches_window(&event(key, false)), "{key}");
        }
        for key in ["n", "o", "s", "shift-s", "w"] {
            let mut event = event(key, true);
            assert!(reaches_window(&event), "{key}");
            // Its repeats do not get through either.
            event.is_held = true;
            assert!(reaches_window(&event), "{key}");
        }
        // The focused item handles its own keys.
        for key in ["enter", "space", "down", "escape", "n"] {
            assert!(!reaches_window(&event(key, false)), "{key}");
        }
    }

    #[test]
    fn keys_stay_in_the_menu_and_leave_activation_to_the_item() {
        for (key, shift, from, to) in [
            ("down", false, 1, 0),
            ("up", false, 0, 1),
            ("tab", false, 1, 0),
            ("tab", true, 0, 1),
            ("home", false, 1, 0),
            ("end", false, 0, 1),
        ] {
            assert_eq!(step(from, 2, key, shift), Some(to), "{key}");
            assert_eq!(step(0, 1, key, shift), Some(0), "{key}");
        }
        for key in ["enter", "space", "a", "left"] {
            assert_eq!(step(0, 2, key, false), None);
        }
    }
}
