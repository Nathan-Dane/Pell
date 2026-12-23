//! Document overview, a menu page that lists the headings of the active note.
//! The status keeps focus until the scan settles, then hands it to a row.
use super::{
    Action, Entry, Menu, MenuRow, Page,
    outline::{self, Gap, Located},
    tab_list::{Extent, list_height},
    text,
};
use crate::{
    ButtonKind, Host, Palette, button, controls,
    icon::{Icon, lead},
    modal,
};
use gpui::{
    AnyElement, Context, Div, FocusHandle, KeyDownEvent, Pixels, Role, ScrollStrategy, Size,
    Stateful, UniformListScrollHandle, Window, canvas, div, prelude::*, px, uniform_list,
};
use pell_design::CONTROL_HEIGHT;
use pell_views::tool::Tool;
use std::ops::Range;

/// Extra space before a heading for each level below the second.
const INDENT: f32 = 14.;
/// The page's links count up from here, last one first. Headings use their row.
const LINKS: usize = outline::LIMITS.max_headings;

enum State {
    Scanning,
    Ready {
        found: Located,
        focus: Vec<FocusHandle>,
    },
    Missing(Gap),
}

impl State {
    /// The icon before the status. Only a running scan has one.
    fn icon(&self) -> Option<Icon> {
        matches!(self, Self::Scanning).then_some(Icon::Loading)
    }
}

pub(super) struct Overview {
    state: State,
    /// Takes focus while there are no rows, and when a focused row scrolls away.
    status: FocusHandle,
    scroll: UniformListScrollHandle,
    extent: Extent,
}

impl Overview {
    pub(super) fn new(cx: &Context<Host>) -> Self {
        Self {
            state: State::Scanning,
            status: cx.focus_handle().tab_stop(false),
            scroll: UniformListScrollHandle::new(),
            extent: Extent::default(),
        }
    }

    pub(super) fn status(&self) -> &FocusHandle {
        &self.status
    }

    fn rows(&self) -> &[FocusHandle] {
        match &self.state {
            State::Ready { focus, .. } => focus,
            State::Scanning | State::Missing(_) => &[],
        }
    }

    fn found(&self) -> Option<&Located> {
        match &self.state {
            State::Ready { found, .. } => Some(found),
            State::Scanning | State::Missing(_) => None,
        }
    }

    fn scanning(&self) -> bool {
        matches!(self.state, State::Scanning)
    }

    /// The first heading in full view, even if none has focus.
    fn first_visible(&self) -> usize {
        let scrolled = -self.scroll.0.borrow().base_handle.offset().y;
        (scrolled / px(CONTROL_HEIGHT)).ceil() as usize
    }

    fn message(&self) -> String {
        match &self.state {
            State::Scanning => text::FINDING_HEADINGS.into(),
            State::Missing(Gap::NoSource) => text::NO_SOURCE.into(),
            State::Missing(Gap::Busy) => text::HEADINGS_BUSY.into(),
            State::Ready { found, .. } => {
                text::listed_headings(found.headings().len(), found.omitted())
            }
        }
    }
}

/// A link keeps its slot when rows appear above it, so a press held on it
/// survives a finished scan and never lands on a heading.
pub(super) fn link_slot(index: usize, count: usize) -> usize {
    LINKS + (count - 1 - index)
}

/// The next stop among the headings and the links after them. Tab crosses the
/// headings in one step. Without a current stop, start at the `lead` heading.
fn step(
    key: &str,
    shift: bool,
    at: Option<usize>,
    headings: usize,
    links: usize,
    lead: usize,
) -> Option<usize> {
    let count = headings + links;
    let last = count - 1;
    // Without headings this is the first link.
    let lead = lead.min(headings.saturating_sub(1));
    Some(match (key, at) {
        ("home", _) => 0,
        ("end", _) => last,
        ("down", None) => lead,
        ("down", Some(at)) => (at + 1) % count,
        ("up", None) => last,
        ("up", Some(at)) => (at + last) % count,
        ("tab", None) if shift => last,
        ("tab", None) => lead,
        ("tab", Some(at)) if at < headings => {
            if shift {
                last
            } else {
                headings
            }
        }
        ("tab", Some(at)) if shift && at == headings => {
            if headings > 0 {
                lead
            } else {
                last
            }
        }
        ("tab", Some(at)) if shift => at - 1,
        ("tab", Some(at)) if at == last => lead,
        ("tab", Some(at)) => at + 1,
        _ => return None,
    })
}

fn indent(depth: usize) -> f32 {
    depth.saturating_sub(2) as f32 * INDENT
}

impl Host {
    fn overview(&self) -> Option<&Overview> {
        self.tabs.menu.as_ref()?.overview.as_ref()
    }

    /// Where focus returns when a focused heading leaves the tree.
    pub(crate) fn overview_fallback(&self, window: &Window) -> Option<FocusHandle> {
        let status = &self.overview()?.status;
        status.is_rendered(window).then(|| status.clone())
    }

    /// Ask for the headings of the text as it is now.
    pub(super) fn scan_headings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.scans.request(self.tabs.epoch);
        self.start_scan(window, cx);
    }

    fn start_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A cancelled scan may still be returning. Its delivery starts this one.
        if !self.tabs.scans.ready() {
            return;
        }
        let (owner, snapshot) = match outline::capture(&self.sessions) {
            Ok(captured) => captured,
            Err(gap) => {
                self.tabs.scans.cancel();
                self.settle_overview(Err(gap), window, cx);
                return;
            }
        };
        let Some((job, cancel)) = self.tabs.scans.begin(owner) else {
            return;
        };
        let reply = cx
            .background_spawn(async move { snapshot.scan(outline::LIMITS, || cancel.cancelled()) });
        cx.spawn_in(window, async move |host, cx| {
            let reply = reply.await;
            let _ = host.update_in(cx, |host, window, cx| {
                let menu = host.tabs.epoch;
                match host.tabs.scans.deliver(job, reply, menu, &host.sessions) {
                    Some(result) => host.settle_overview(result, window, cx),
                    // A page that is still waiting needs the current text.
                    None if host.overview().is_some_and(Overview::scanning) => {
                        host.scan_headings(window, cx);
                    }
                    None => {}
                }
            });
        })
        .detach();
    }

    fn settle_overview(
        &mut self,
        result: Result<Located, Gap>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &mut self.tabs.menu else {
            return;
        };
        let Some(overview) = &mut menu.overview else {
            return;
        };
        let target = || cx.focus_handle().tab_stop(true);
        overview.state = match result {
            Ok(found) => State::Ready {
                focus: found.headings().iter().map(|_| target()).collect(),
                found,
            },
            Err(gap) => {
                if gap == Gap::Busy {
                    let retry = MenuRow {
                        entry: Entry::Tool(Tool::TryAgain),
                        action: Action::Page(Page::Overview),
                        focus: target(),
                    };
                    menu.rows.insert(0, retry);
                }
                State::Missing(gap)
            }
        };
        // Leave focus alone if someone already moved to a link.
        if overview.status.is_focused(window) {
            let first = overview.rows().first().unwrap_or(&menu.rows[0].focus);
            window.focus(&first.clone(), cx);
        }
        cx.notify();
    }

    /// Move the caret to a heading. A refusal keeps the page and lists the
    /// current text again.
    pub(super) fn reach_heading(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let menu = self.tabs.menu.as_ref();
        let Some(found) = menu
            .and_then(|menu| menu.overview.as_ref())
            .and_then(Overview::found)
        else {
            return false;
        };
        if found.jump(row, &mut self.sessions).is_err() {
            // The text changed behind the menu. List it again, and retire every
            // press on the old rows.
            self.tabs.epoch += 1;
            self.modal_press = None;
            if let Some(overview) = self
                .tabs
                .menu
                .as_mut()
                .and_then(|menu| menu.overview.as_mut())
            {
                *overview = Overview::new(cx);
                window.focus(&overview.status, cx);
            }
            self.scan_headings(window, cx);
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn overview_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = &self.tabs.menu else { return };
        let Some(overview) = &menu.overview else {
            return;
        };
        let rows = overview.rows();
        let links = menu.rows.iter().map(|row| &row.focus);
        let at = rows
            .iter()
            .chain(links)
            .position(|focus| focus.is_focused(window));
        let key = &event.keystroke;
        let lead = overview.first_visible();
        let Some(next) = step(
            &key.key,
            key.modifiers.shift,
            at,
            rows.len(),
            menu.rows.len(),
            lead,
        ) else {
            return;
        };
        let focus = if let Some(focus) = rows.get(next) {
            // The row must be in the next frame to keep its focus.
            overview
                .scroll
                .scroll_to_item(next, ScrollStrategy::Nearest);
            focus
        } else {
            &menu.rows[next - rows.len()].focus
        };
        let focus = focus.clone();
        self.tab_navigation = true;
        window.focus(&focus, cx);
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
    }

    /// Keep a focused heading in view when the list's height or scale changes.
    fn resize_overview(&mut self, size: Size<Pixels>, window: &Window) {
        if let Some(overview) = self
            .tabs
            .menu
            .as_mut()
            .and_then(|menu| menu.overview.as_mut())
            && overview.extent.changed(size, window.scale_factor())
            && let Some(row) = overview
                .rows()
                .iter()
                .position(|focus| focus.is_focused(window))
        {
            overview.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// The status and headings above the menu's links, within its spare height.
    pub(super) fn overview_body(
        &self,
        menu: &Menu,
        room: f32,
        p: Palette,
        cx: &Context<Self>,
    ) -> Option<[AnyElement; 2]> {
        let overview = menu.overview.as_ref()?;
        let count = overview.rows().len();
        let status = self.overview_status(overview, p);
        let height = list_height(count, room - (1 + menu.rows.len()) as f32 * CONTROL_HEIGHT);
        let host = cx.weak_entity();
        let extent = canvas(
            move |bounds, window, cx| {
                let _ = host.update(cx, |host, _| host.resize_overview(bounds.size, window));
            },
            |_, (), _, _| (),
        )
        .absolute()
        .inset_0();
        let rows = uniform_list(
            "overview-rows",
            count,
            cx.processor(move |host, range: Range<usize>, _, cx| host.heading_rows(range, p, cx)),
        )
        .track_scroll(&overview.scroll)
        .size_full();
        let list = div()
            .id("overview-list")
            .relative()
            .flex_none()
            .w_full()
            .h(px(height))
            .when(count > 0, |el| {
                el.role(Role::ListBox)
                    .aria_label(text::DOCUMENT_OVERVIEW)
                    .aria_size_of_set(count)
                    // Measure before the rows below take their scroll position.
                    .child(extent)
                    .child(rows)
                    .child(crate::viewport::list_cue(p, &overview.scroll))
            });
        Some([status.into_any_element(), list.into_any_element()])
    }

    fn overview_status(&self, overview: &Overview, p: Palette) -> Stateful<Div> {
        let message = overview.message();
        let status = div()
            .id("overview-status")
            .track_focus(&overview.status)
            .role(Role::Status)
            .aria_label(message.clone())
            .a11y_synthetic_children(|b| b.parent_node().set_live(gpui::accesskit::Live::Polite))
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(controls::LABEL_GAP))
            .w_full()
            .min_h(px(CONTROL_HEIGHT))
            .px(px(crate::BUTTON_PADDING + 2.))
            .text_size(px(pell_design::LABEL_SIZE))
            .text_color(gpui::rgb(p.quiet))
            .children(overview.state.icon().map(|icon| lead(icon, p.quiet)))
            .child(gpui::Text::new_inaccessible(message.into()));
        let kind = ButtonKind::Quiet;
        controls::keyboard_cue(status, self.tab_navigation, p, kind, &overview.status)
    }

    /// Build only the rows the list asks for.
    fn heading_rows(&self, range: Range<usize>, p: Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(State::Ready { found, focus }) = self.overview().map(|view| &view.state) else {
            return Vec::new();
        };
        let epoch = self.tabs.epoch;
        range
            .filter_map(|row| {
                let heading = found.headings().get(row)?;
                let label = if heading.truncated {
                    format!("{}…", heading.label)
                } else {
                    heading.label.clone()
                };
                let face = button(
                    self.tab_navigation,
                    cx,
                    p,
                    ("overview-heading", row),
                    text::DOCUMENT_OVERVIEW,
                    ButtonKind::Quiet,
                )
                .role(Role::ListBoxOption)
                .aria_label(label.clone())
                .aria_description(text::heading_level(heading.depth))
                .aria_level(heading.depth)
                .aria_position_in_set(row)
                .justify_start()
                .w_full()
                .h(px(CONTROL_HEIGHT))
                .pl(px(crate::BUTTON_PADDING + indent(heading.depth)))
                .child(
                    div()
                        .truncate()
                        .flex_1()
                        .min_w_0()
                        .child(gpui::Text::new_inaccessible(label.into())),
                );
                let target = modal::Target::Desktop(epoch, row);
                let open = move |host: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
                    host.activate_desktop(Action::Heading(row), window, cx);
                };
                let face = self.guarded_action(face, target, &focus[row], cx, open);
                Some(face.into_any_element())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_never_share_a_slot_with_a_heading_and_keep_theirs() {
        // All actions stays last while Try again comes and goes.
        assert_eq!(link_slot(0, 1), link_slot(1, 2));
        assert_ne!(link_slot(0, 2), link_slot(1, 2));
        for slot in [link_slot(0, 1), link_slot(0, 2)] {
            assert!(slot >= outline::LIMITS.max_headings);
        }
    }

    #[test]
    fn only_a_running_scan_looks_busy() {
        assert_eq!(State::Scanning.icon(), Some(Icon::Loading));
        for gap in [Gap::NoSource, Gap::Busy] {
            assert_eq!(State::Missing(gap).icon(), None);
        }
    }

    #[test]
    fn the_status_tells_empty_and_shortened_lists_apart() {
        assert_eq!(text::listed_headings(0, false), "No headings");
        assert_eq!(text::listed_headings(1, false), "1 heading");
        let limit = outline::LIMITS.max_headings;
        assert_eq!(text::listed_headings(limit, false), "1,000 headings");
        assert_eq!(text::listed_headings(limit, true), "First 1,000 headings");
    }

    #[test]
    fn arrows_visit_every_heading_and_link() {
        for (headings, links) in [(0, 1), (0, 2), (1, 1), (4, 1)] {
            let count = headings + links;
            let mut at = None;
            for expected in (0..count).chain([0]) {
                at = step("down", false, at, headings, links, 0);
                assert_eq!(at, Some(expected));
            }
            let mut at = None;
            for expected in (0..count).rev().chain([count - 1]) {
                at = step("up", false, at, headings, links, 0);
                assert_eq!(at, Some(expected));
            }
            for at in [None, Some(0), Some(count - 1)] {
                assert_eq!(step("home", false, at, headings, links, 0), Some(0));
                assert_eq!(step("end", false, at, headings, links, 0), Some(count - 1));
                assert_eq!(step("enter", false, at, headings, links, 0), None);
            }
        }
    }

    #[test]
    fn tab_crosses_the_headings_and_returns_to_the_visible_one() {
        let tab = |shift, at| step("tab", shift, at, 100, 1, 40);
        assert_eq!(tab(false, None), Some(40));
        assert_eq!(tab(false, Some(3)), Some(100));
        assert_eq!(tab(true, Some(3)), Some(100));
        assert_eq!(tab(false, Some(100)), Some(40));
        assert_eq!(tab(true, Some(100)), Some(40));
        // With only links, it visits each of them.
        let links = |shift, at| step("tab", shift, at, 0, 2, 0);
        assert_eq!(links(false, None), Some(0));
        assert_eq!(links(false, Some(0)), Some(1));
        assert_eq!(links(false, Some(1)), Some(0));
        assert_eq!(links(true, Some(1)), Some(0));
        assert_eq!(links(true, Some(0)), Some(1));
    }

    #[test]
    fn deeper_headings_step_in_and_keep_room_for_their_label() {
        assert_eq!([1, 2, 3].map(indent), [0., 0., INDENT]);
        assert!(indent(6) < 304. / 4.);
    }
}
