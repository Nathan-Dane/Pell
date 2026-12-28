//! Pointer ranges and keyboard extension share the pane's display coordinates.
use super::*;
use crate::content::table::{current, position};
use gpui::{Modifiers, Role, rgb};
use pell_design::table::{Cell, Layout, Viewport};
use pell_views::surface::table::{RangeMode, Selection};
use std::time::{Duration, Instant};

type Grid<'a, 'b> = GridState<'a, &'b mut TablePane>;
type Point = (f32, f32);

fn primary(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    }
}

pub(super) fn mode(m: Modifiers) -> RangeMode {
    if m.shift {
        RangeMode::Extend
    } else if primary(m) {
        RangeMode::Toggle
    } else {
        RangeMode::Replace
    }
}

pub(super) fn intercept(event: &MouseDownEvent) -> bool {
    event.button == MouseButton::Left
        && !(cfg!(target_os = "macos") && event.modifiers.control)
        && (event.click_count == 1 || mode(event.modifiers) != RangeMode::Replace)
}

pub(super) struct Sweep {
    origin: Point,
    pub(super) x: f32,
    mode: RangeMode,
    dragging: bool,
    last: Option<(usize, usize)>,
    anchor: Option<(usize, usize)>,
    expected: Selection,
    view: Viewport,
}

impl Sweep {
    pub(super) fn begin(
        g: &mut Grid<'_, '_>,
        view: Viewport,
        origin: Point,
        cell: (usize, usize),
        mode: RangeMode,
    ) -> Option<Self> {
        if !g.begin_range(cell, mode) {
            return None;
        }
        Some(Self {
            origin,
            x: origin.0,
            mode,
            dragging: false,
            last: None,
            anchor: g.selected,
            expected: g.selection(),
            view,
        })
    }

    pub(super) fn update(
        &mut self,
        renderer: &Renderer,
        g: &mut Grid<'_, '_>,
        key: SurfaceKey,
        y: f32,
        elapsed: Duration,
    ) -> Option<bool> {
        let (painted, columns) = renderer.current_frame(g, key)?;
        if self.view != painted.geometry.view
            || self.anchor != g.selected
            || self.expected != g.selection()
            || !self.x.is_finite()
            || !y.is_finite()
        {
            return None;
        }
        if !self.dragging && (self.x - self.origin.0).hypot(y - self.origin.1) < 4. {
            return Some(false);
        }
        self.dragging = true;
        let l = painted.geometry.layout(columns, current(g));
        let (r, c) = g.selection_anchor()?;
        let (dx, dy) = velocity(&l, self.view, (self.x, y), (r, c));
        let seconds = elapsed.as_secs_f32().min(0.05);
        let moved = seconds > 0.
            && (dx != 0. || dy != 0.)
            && renderer.scroll(g, key, dx * seconds, dy * seconds);
        let next = painted.geometry.layout(columns, current(g));
        let cell = nearest(&next, self.x, y)?;
        if self.last != Some(cell) {
            if !g.drag_range(cell) {
                return None;
            }
            self.anchor = g.selected;
            self.expected = g.selection();
            self.last = Some(cell);
        }
        // A zero-duration pointer sample requests the first timed edge tick.
        Some(moved || (seconds == 0. && (dx != 0. || dy != 0.)))
    }

    pub(super) fn release(&self, g: &mut Grid<'_, '_>, accepted: bool) -> bool {
        let valid = accepted && self.anchor == g.selected && self.expected == g.selection();
        g.end_range(valid);
        valid && !self.dragging && self.mode == RangeMode::Replace
    }
}

// Use only the two visible column runs. The first scrolling column can
// begin under the pins, and the final one can be partly outside the pane.
fn nearest(layout: &Layout<'_>, x: f32, y: f32) -> Option<(usize, usize)> {
    let rows = layout.rows();
    let row = layout.hover(y).unwrap_or_else(|| {
        if y < layout.body_top() {
            rows.start
        } else {
            rows.end.saturating_sub(1)
        }
    });
    let [pins, moving] = layout.columns();
    let mut visible = pins.chain(moving).peekable();
    while let Some(c) = visible.next() {
        if x < layout.column(c)?.end || visible.peek().is_none() {
            return Some((row, c));
        }
    }
    None
}

fn velocity(l: &Layout<'_>, v: Viewport, (x, y): Point, (r, c): (usize, usize)) -> Point {
    let speed = |d: f32| d.signum() * (120. + 12. * d.abs()).min(960.);
    let dx = if x > v.width - 12. {
        speed(x - v.width + 12.)
    } else if x < l.boundary() && c >= l.columns()[0].end {
        speed(x - l.boundary())
    } else {
        0.
    };
    let dy = if v.header && r == 0 {
        0.
    } else if y < l.body_top() {
        speed(y - l.body_top())
    } else if y > v.height - 50. {
        speed(y - v.height + 50.)
    } else {
        0.
    };
    (dx, dy)
}

pub(super) struct Blocked {
    start: f32,
    selection: Selection,
}
impl Blocked {
    pub(super) fn new(g: &Grid<'_, '_>, start: f32) -> Self {
        Self {
            start,
            selection: g.selection(),
        }
    }
    pub(super) fn attempted(&self, g: &Grid<'_, '_>, y: f32) -> bool {
        g.order().is_some() && self.selection == g.selection() && (y - self.start).abs() > 6.
    }
}

pub(super) struct Warning {
    key: SurfaceKey,
    shown: Instant,
}

impl Warning {
    pub(super) fn show(key: SurfaceKey, cx: &mut Context<Host>) -> Self {
        cx.spawn(async move |host, cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            let _ = host.update(cx, |_, cx| cx.notify());
        })
        .detach();
        Self {
            key,
            shown: Instant::now(),
        }
    }

    pub(super) fn render(&self, g: &Grid<'_, '_>, p: Palette) -> Option<impl IntoElement> {
        use pell_views::presentation::table_tools::structure::move_blocked;
        if self.key != g.surface_key() || self.shown.elapsed() >= Duration::from_secs(4) {
            return None;
        }
        let order = g.order()?;
        let label = move_blocked(order.sort.is_some(), order.filter.is_some());
        Some(
            div()
                .id("table-move-blocked")
                .role(Role::Status)
                .aria_label(label)
                .absolute()
                .left(px(16.))
                .bottom(px(76.))
                .rounded(px(7.))
                .px(px(9.))
                .py(px(4.))
                .text_size(px(12.))
                .bg(rgb(p.ink))
                .text_color(rgb(p.paper))
                .child(label),
        )
    }
}

fn extend(renderer: &Renderer, g: &mut Grid<'_, '_>, key: SurfaceKey, direction: Movement) -> bool {
    let Some((frame, columns)) = renderer.current_frame(g, key) else {
        return false;
    };
    let Some((row, column)) = g.selection_head() else {
        return false;
    };
    let layout = frame.geometry.layout(columns, current(g));
    let Some((to, _)) = layout.navigate(Cell { row, column }, direction) else {
        return false;
    };
    if !g.extend_range((to.row, to.column)) {
        return false;
    }
    if let Some((row, column)) = g.selection_head()
        && let Some(scroll) = layout.reveal(Cell { row, column })
    {
        g.set_position(position(scroll));
    }
    true
}

impl Host {
    /// Capture before the armed text field sees Select All or Shift travel.
    /// Once the field starts editing, its own selection and IME take priority.
    pub(super) fn range_key(
        &mut self,
        frame: Frame,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = &event.keystroke;
        let m = k.modifiers;
        let all = k.key == "a" && primary(m) && !m.shift && !m.alt && !m.function;
        let escape = history::command(k) == Some(Command::Cancel);
        let travel = movement(k, m.shift);
        if !(all || escape || travel.is_some())
            || self.table_blocked()
            || !window.is_window_active()
            || !frame.current(&self.sessions)
        {
            return false;
        }
        let Some(scene) = &mut self.table else {
            return false;
        };
        if scene.moves.pending || scene.open.is_some() || !scene.renderer.painted(frame.key) {
            return false;
        }
        if let Some(cell) = &scene.cell {
            let field = cell.input.read(cx);
            if !field.focus().is_focused(window)
                || !field.armed()
                || field.composing()
                || field.submittable().is_none()
            {
                return false;
            }
        } else if !self.grid_focus.is_focused(window) {
            return false;
        }
        if scene.moves.held.is_some() {
            if !escape {
                return false;
            }
            scene.moves.cancel(&mut self.sessions);
            scene.motion.land(false);
        } else {
            let Some(mut g) = grid(&mut self.sessions) else {
                return false;
            };
            if all {
                g.select_all_data();
            } else if escape {
                scene.last_cell = g.selected.or(scene.last_cell);
                g.escape_range();
                g.reveal_selected();
            } else if let Some(direction) = travel
                && !extend(&scene.renderer, &mut g, frame.key, direction)
            {
                return false;
            }
            if scene.cell.is_some() {
                scene.retire_cell(window, cx);
                window.focus(&self.grid_focus, cx);
            }
            scene.motion.reset();
        }
        cx.notify();
        window.prevent_default();
        cx.stop_propagation();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        content::table::scrolling_renderer,
        gallery::table::{TablePreset, sample},
    };
    use pell_views::surface::table::{Direction, Order};

    #[test]
    fn armed_editor_keeps_plain_double_click_and_routes_modified_presses() {
        let mut event = MouseDownEvent {
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        };
        assert!(intercept(&event));
        event.click_count = 2;
        assert!(!intercept(&event));
        event.modifiers.shift = true;
        assert!(intercept(&event));
        assert_eq!(mode(event.modifiers), RangeMode::Extend);
        event.modifiers.shift = false;
        event.modifiers.platform = cfg!(target_os = "macos");
        event.modifiers.control = !cfg!(target_os = "macos");
        assert!(intercept(&event));
        assert_eq!(mode(event.modifiers), RangeMode::Toggle);
    }

    #[test]
    fn heading_drag_never_scrolls_body_and_shift_keeps_header_separate() {
        let mut sessions = sample(TablePreset {
            header: true,
            ..Default::default()
        });
        let mut g = grid(&mut sessions).expect("sample grid");
        let mut renderer = scrolling_renderer(&g);
        renderer
            .frame
            .as_mut()
            .expect("painted frame")
            .geometry
            .view
            .header = true;
        let view = renderer
            .frame
            .as_ref()
            .expect("painted frame")
            .geometry
            .view;
        let key = g.surface_key();
        let mut sweep = Sweep::begin(&mut g, view, (80., 29.), (0, 0), RangeMode::Replace)
            .expect("valid gesture start");
        sweep.x = 260.;
        assert_eq!(
            sweep.update(&renderer, &mut g, key, 410., Duration::from_millis(32)),
            Some(false)
        );
        assert_eq!(g.selection().bounds().expect("selected area").rows, 0..1);
        assert_eq!(g.selection().count(), 3);
        sweep.release(&mut g, true);
        g.set_selected(Some((2, 0)));
        assert!(extend(&renderer, &mut g, key, Movement::FirstRow));
        assert_eq!(g.selection_head(), Some((1, 0)));
        assert_eq!(g.selection().count(), 2);
    }

    #[test]
    fn changed_membership_retires_deferred_click_at_the_same_anchor() {
        let mut sessions = sample(TablePreset::default());
        let mut g = grid(&mut sessions).expect("sample grid");
        let renderer = scrolling_renderer(&g);
        let view = renderer
            .frame
            .as_ref()
            .expect("painted frame")
            .geometry
            .view;
        let key = g.surface_key();
        let mut sweep = Sweep::begin(&mut g, view, (80., 57.), (0, 0), RangeMode::Toggle)
            .expect("valid gesture start");
        g.select_all_data();
        let all = g.selection();
        assert_eq!(
            sweep.update(&renderer, &mut g, key, 57., Duration::ZERO),
            None
        );
        assert!(!sweep.release(&mut g, false));
        assert_eq!(g.selection(), all);
    }

    #[test]
    fn click_arms_but_toggle_waits_for_release_and_a_drag_adds() {
        let mut sessions = sample(TablePreset::default());
        let mut g = grid(&mut sessions).expect("sample grid");
        let renderer = scrolling_renderer(&g);
        let view = renderer
            .frame
            .as_ref()
            .expect("painted frame")
            .geometry
            .view;
        let key = g.surface_key();
        let start = (80., 57.);
        let click = Sweep::begin(&mut g, view, start, (0, 0), RangeMode::Replace)
            .expect("valid gesture start");
        assert!(click.release(&mut g, true));
        let toggle = Sweep::begin(&mut g, view, start, (0, 0), RangeMode::Toggle)
            .expect("valid gesture start");
        assert!(!toggle.release(&mut g, false));
        assert_eq!(g.selection().count(), 1);
        let mut sweep = Sweep::begin(&mut g, view, start, (0, 0), RangeMode::Toggle)
            .expect("valid gesture start");
        sweep.x = 185.;
        sweep
            .update(&renderer, &mut g, key, 89., Duration::ZERO)
            .expect("valid table fixture");
        assert_eq!(g.selection().count(), 4);
        assert!(!sweep.release(&mut g, true));
        let toggle = Sweep::begin(&mut g, view, start, (0, 0), RangeMode::Toggle)
            .expect("valid gesture start");
        assert!(!toggle.release(&mut g, true));
        assert!(!g.selection().contains(0, 0));
    }

    #[test]
    fn shift_repeats_from_head_plain_arrows_from_anchor() {
        let mut sessions = sample(TablePreset::default());
        let mut g = grid(&mut sessions).expect("sample grid");
        let renderer = scrolling_renderer(&g);
        let key = g.surface_key();
        g.set_selected(Some((1, 1)));
        for _ in 0..2 {
            assert!(extend(&renderer, &mut g, key, Movement::Down));
        }
        assert_eq!(g.selection_head(), Some((3, 1)));
        assert_eq!(g.selection_anchor(), Some((1, 1)));
        assert!(renderer.navigate(&mut g, key, Movement::Right));
        assert_eq!(g.selection_head(), Some((1, 2)));
        assert_eq!(g.selection().count(), 1);
        g.select_all_data();
        assert!(g.escape_range());
        assert_eq!(g.selected, Some((1, 2)));
        assert!(g.escape_range());
        assert!(g.selected.is_none());
    }

    #[test]
    fn autoscroll_reprojects_stationary_pointer_and_rejects_stale_frames() {
        let mut sessions = sample(TablePreset {
            large: true,
            ..Default::default()
        });
        let mut g = grid(&mut sessions).expect("sample grid");
        let renderer = scrolling_renderer(&g);
        let view = renderer
            .frame
            .as_ref()
            .expect("painted frame")
            .geometry
            .view;
        let key = g.surface_key();
        let mut sweep = Sweep::begin(&mut g, view, (80., 57.), (0, 0), RangeMode::Replace)
            .expect("valid gesture start");
        sweep.x = 450.;
        for _ in 0..5 {
            assert_eq!(
                sweep.update(&renderer, &mut g, key, 350., Duration::from_millis(40)),
                Some(true)
            );
        }
        assert!(g.position.record > 0 && g.position.x > 0.);
        assert!(g.selection_head().expect("valid table fixture").0 > view.height as usize / 32);
        g.set_compact(true);
        assert_eq!(
            sweep.update(&renderer, &mut g, key, 350., Duration::ZERO),
            None
        );
    }

    #[test]
    fn blocked_row_click_selects_and_only_vertical_drag_warns() {
        let mut sessions = sample(TablePreset::default());
        let mut g = grid(&mut sessions).expect("sample grid");
        let work = g
            .start_order(Order {
                sort: Some((0, Direction::Ascending)),
                filter: None,
            })
            .expect("valid table fixture");
        g.accept_order(work.run(|| false).expect("valid table fixture"))
            .expect("valid table fixture");
        assert!(g.select_row(1, RangeMode::Replace));
        assert_eq!(g.selection().count(), g.index().columns());
        let blocked = Blocked::new(&g, 89.);
        assert!(!blocked.attempted(&g, 95.));
        assert!(blocked.attempted(&g, 96.));
        g.select_row(2, RangeMode::Replace);
        assert!(!blocked.attempted(&g, 100.));
    }
}
