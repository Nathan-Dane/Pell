//! Pointer and keyboard routing for the table perimeter. Gestures are bound
//! to the displayed surface and keep file coordinates across projection.
use super::*;
use gpui::{AppContext, Role, rgb};
use pell_design::table::{Hit, Layout};
use pell_views::{
    presentation::{TableEdit, table_tools::structure as text},
    surface::table::Impact,
};
use std::time::{Duration, Instant};
mod commands;
mod edges;
mod menu;
mod target;
use menu::Menu;

type Grid<'a, 'b> = GridState<'a, &'b mut TablePane>;
type Point = (f32, f32);

#[derive(Default)]
pub(super) struct Structure {
    menu: Option<Menu>,
    pub(super) clip: Option<std::sync::Arc<()>>,
    notice: Option<(Instant, String)>,
    drag: Option<Drag>,
    pub(super) press: Option<(
        Frame,
        Edge,
        crate::content::table::Position,
        gpui::Size<gpui::Pixels>,
    )>,
    over: Option<Edge>,
    ticks: Option<Ticks>,
    last_down: Option<(usize, SurfaceKey)>,
    pub(super) message: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ticks {
    Heading(usize),
    Rail(usize),
    Row(usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Edge {
    Width(usize),
    Row(usize),
    Column(usize),
}

struct Drag {
    frame: Frame,
    col: usize,
    origin: f32,
    zoom: f32,
    original: Option<f32>,
    width: f32,
    fit: f32,
    limit: f32,
    preview: f32,
    moved: bool,
    size: gpui::Size<gpui::Pixels>,
}

use pell_views::surface::table::Direction;

fn shortcut(
    k: &Keystroke,
    column: usize,
    order: Option<(usize, Direction)>,
    stale: bool,
) -> Option<menu::Intent> {
    use menu::Intent;
    let m = k.modifiers;
    if m.function {
        return None;
    }
    let key = k.key.as_str();
    if m.alt && m.shift && !m.control && !m.platform {
        let direction = match key {
            "up" => Direction::Ascending,
            "down" => Direction::Descending,
            _ => return None,
        };
        return Some(Intent::Order(
            column,
            (stale || order != Some((column, direction))).then_some(direction),
        ));
    }
    if m.shift || m.alt {
        return None;
    }
    if !m.platform && !m.control && matches!(key, "backspace" | "delete") {
        return Some(Intent::Clear);
    }
    let primary = if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    };
    if !primary {
        return None;
    }
    match key {
        "x" => Some(Intent::Cut),
        "c" => Some(Intent::Copy),
        "v" => Some(Intent::Paste),
        _ => None,
    }
}

fn snapped(width: f32, fit: f32, max: f32) -> f32 {
    (if (width - fit).abs() <= 4. {
        fit
    } else {
        width
    })
    .round()
    .clamp(40., max.max(40.))
}

impl Structure {
    pub(super) fn busy(&self) -> bool {
        self.drag.is_some() || self.menu.is_some()
    }
    pub(super) fn clear(&mut self) {
        self.over = None;
        self.ticks = None;
    }
    pub(super) fn hover(
        &mut self,
        layout: Option<&Layout<'_>>,
        point: Option<Point>,
        editable: bool,
        records: usize,
    ) -> bool {
        if self.busy() {
            return false;
        }
        let before = (self.over, self.ticks);
        self.clear();
        if let (Some(l), Some((x, y))) = (layout, point) {
            let h = l.heading();
            self.over = edges::hit(l, x, y, editable, records);
            self.ticks = if l.gutter().contains(&x) && editable {
                l.hover(y).map(Ticks::Row)
            } else if h.contains(&y) || editable && (h.start - 17. * l.zoom()..h.start).contains(&y)
            {
                let col = match l.hit(x, h.start) {
                    Some(Hit::Number(i) | Hit::Cell { column: i, .. }) => Some(i),
                    _ => None,
                };
                col.map(|i| {
                    if h.contains(&y) {
                        Ticks::Heading(i)
                    } else {
                        Ticks::Rail(i)
                    }
                })
            } else {
                None
            };
        }
        before != (self.over, self.ticks)
    }
}

impl Scene {
    pub(super) fn reset_button(
        &self,
        g: &Grid<'_, '_>,
        frame: Frame,
        p: Palette,
        cx: &Context<Host>,
    ) -> Option<gpui::Stateful<Div>> {
        use crate::icon::{self, Hint, Icon, IconSize};
        let (col, _) = g.order()?.sort?;
        let layout = self.renderer.painted_layout(g, frame.key)?;
        let gutter = layout.gutter();
        let head = layout.heading();
        let side = (head.end - head.start)
            .min(26.)
            .min(gutter.end - gutter.start);
        let label = pell_views::presentation::table_tools::ORDERS[0];
        Some(
            div()
                .id("table-file-order")
                .absolute()
                .left(px((gutter.start + gutter.end - side) / 2.))
                .top(px((head.start + head.end - side) / 2.))
                .size(px(side))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .occlude()
                .role(Role::Button)
                .aria_label(label)
                .track_focus(&self.reset_sort)
                .cursor_pointer()
                .focus_visible(|s| s.border_1().border_color(rgb(p.focus)))
                .hover(|s| s.bg(rgb(p.selected)))
                .child(icon::icon(Icon::ResetWidth, IconSize::Small, p.accent))
                .tooltip(move |_, cx| cx.new(|_| Hint(p, label.into())).into())
                .on_click(cx.listener(move |host, _, w, cx| host.reset_order(frame, col, w, cx))),
        )
    }

    pub(super) fn cancel_resize(&mut self, sessions: &mut WindowSessions) {
        self.structure.press = None;
        if let Some(d) = self.structure.drag.take()
            && let Some(mut g) = grid(sessions)
            && g.index_key() == self.index
        {
            self.renderer.resize(&mut g, d.col, d.original, false);
        }
        self.structure.clear();
    }

    pub(super) fn reconcile_structure(
        &mut self,
        sessions: &mut WindowSessions,
        passive: bool,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) {
        let inactive = passive || !window.is_window_active();
        if inactive
            || self
                .structure
                .drag
                .as_ref()
                .is_some_and(|d| d.size != window.viewport_size() || !d.frame.current(sessions))
        {
            self.cancel_resize(sessions);
        }
        if self
            .structure
            .menu
            .as_ref()
            .is_some_and(|m| inactive || !m.frame.current(sessions))
        {
            self.dismiss_structure(window, cx);
        }
    }

    fn dismiss_structure(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        if let Some(menu) = self.structure.menu.take() {
            menu.input.update(cx, |field, cx| field.retire(window, cx));
        }
        self.structure.clear();
    }

    pub(super) fn structure_overlay(
        &self,
        live: &Grid<'_, '_>,
        size: Point,
        p: Palette,
        base: &crate::surfaces::Layer,
        cx: &Context<Host>,
    ) -> Option<Div> {
        let layout = self.renderer.painted_layout(live, live.surface_key())?;
        let mut layer = div().absolute().inset_0().overflow_hidden();
        if let Some(menu) = &self.structure.menu {
            layer = layer.child(menu.render(live, &layout, size, p, base, cx));
        } else if self.open.is_none() && !self.moves.pending && self.moves.held.is_none() {
            layer = layer.child(self.structure.guides(&layout, live, size, p));
        }
        if self
            .structure
            .message
            .is_some_and(|t| t.elapsed() < Duration::from_secs(4))
        {
            layer = layer.child(edges::badge(
                text::KEPT.to_string(),
                16.,
                (size.1 - 100.).max(0.),
                p,
            ));
        }
        if let Some((at, message)) = &self.structure.notice
            && at.elapsed() < Duration::from_secs(4)
        {
            layer = layer.child(edges::badge(
                message.clone(),
                16.,
                (size.1 - 100.).max(0.),
                p,
            ));
        }
        Some(layer)
    }
}

impl Host {
    fn close_structure(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(scene) = &mut self.table {
            scene.dismiss_structure(window, cx);
            scene.cancel_resize(&mut self.sessions);
        }
        window.focus(&self.grid_focus, cx);
        cx.notify();
    }

    pub(super) fn drag_column(
        &mut self,
        x: f32,
        release: bool,
        active: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let blocked = self.table_blocked() || !self.grid_focus.is_focused(window);
        let Some(scene) = &mut self.table else {
            return false;
        };
        let Some(d) = &mut scene.structure.drag else {
            return false;
        };
        if blocked
            || !active
            || !window.is_window_active()
            || !d.frame.current(&self.sessions)
            || d.size != window.viewport_size()
        {
            scene.cancel_resize(&mut self.sessions);
        } else {
            let delta = x - d.origin;
            d.moved |= delta.abs() > 2.;
            if d.moved
                && let Some(mut g) = grid(&mut self.sessions)
            {
                d.preview = snapped(d.width + delta / d.zoom, d.fit, d.limit);
                scene
                    .renderer
                    .resize(&mut g, d.col, Some(d.preview), !release);
            }
            if release {
                scene.structure.drag = None;
                scene.structure.clear();
            }
        }
        cx.notify();
        true
    }

    fn reset_order(&mut self, frame: Frame, col: usize, w: &mut Window, cx: &mut Context<Self>) {
        if frame.current(&self.sessions) && !self.commit_table_input(w, cx) {
            self.table_menu_command(frame, menu::Intent::Order(col, None), w, cx);
        }
    }

    pub(super) fn structure_key(
        &mut self,
        frame: Frame,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &event.keystroke;
        let key = k.key.as_str();
        let Some(scene) = &self.table else {
            return false;
        };
        if scene.structure.drag.is_some() {
            if key == "escape" {
                self.close_structure(window, cx);
            }
        } else if scene.structure.menu.is_some() {
            if !self.menu_key(event, window, cx) {
                return false;
            }
        } else if self.table_blocked() || scene.moves.pending || !frame.current(&self.sessions) {
            return false;
        } else if scene.reset_sort.is_focused(window) && matches!(key, "enter" | "space") {
            if !event.is_held
                && let Some(g) = grid(&mut self.sessions)
                && let Some((col, _)) = g.order().and_then(|o| o.sort)
            {
                self.reset_order(frame, col, window, cx);
            }
        } else if (key == "contextmenu"
            || key == "f10" && k.modifiers.shift
            || cfg!(target_os = "macos") && key == "enter" && k.modifiers.control)
            && (self.grid_focus.is_focused(window)
                || scene.cell.is_some()
                || scene.focused(window).is_some())
        {
            if !event.is_held {
                self.selection_menu(frame, window, cx);
            }
        } else if (self.grid_focus.is_focused(window)
            || scene.cell.as_ref().is_some_and(|cell| {
                let input = cell.input.read(cx);
                input.armed() && input.focus().is_focused(window)
            }))
            && let Some(g) = grid(&mut self.sessions)
            && let Some((_, column)) = g.selected
            && let Some(intent) =
                shortcut(k, column, g.order().and_then(|o| o.sort), g.sort_stale())
        {
            if !event.is_held {
                self.table_menu_command(frame, intent, window, cx);
            }
        } else {
            return false;
        }
        cx.stop_propagation();
        window.prevent_default();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directional_shortcut_reapplies_stale_order_and_toggles_a_fresh_one() {
        let key = Keystroke::parse("alt-shift-up").expect("shortcut");
        let order = Some((2, Direction::Ascending));
        assert_eq!(
            shortcut(&key, 2, order, true),
            Some(menu::Intent::Order(2, Some(Direction::Ascending)))
        );
        assert_eq!(
            shortcut(&key, 2, order, false),
            Some(menu::Intent::Order(2, None))
        );
    }

    #[test]
    fn resizing_fits_gently_and_respects_limits() {
        assert_eq!(snapped(104., 100., 800.), 100.);
        assert_eq!(snapped(105., 100., 800.), 105.);
        assert_eq!(snapped(0., 100., 800.), 40.);
        assert_eq!(snapped(301., 300., 214.), 214.);
    }
}
