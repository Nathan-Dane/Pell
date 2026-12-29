use super::*;
use gpui::{FocusHandle, SharedString, Stateful};
use pell_views::surface::table::Direction;

mod items;
mod render;
mod state;
use Action::*;
use items::{Action, COUNT, Line, SORTS};
pub(super) use items::{Intent, Part, Request, Selection};

pub(super) struct Menu {
    lifetime: std::sync::Arc<()>,
    pub(super) frame: Frame,
    at: Option<Point>,
    target: Selection,
    lines: Vec<Line>,
    column_title: String,
    size: f32,
    limit: f32,
    reset: bool,
    root: FocusHandle,
    _blur: gpui::Subscription,
    editable: bool,
    impact: Option<Impact>,
    confirm: Option<(Action, Instant)>,
    pub(super) input: Entity<TextField>,
    handles: [FocusHandle; COUNT],
    hover: Option<Action>,
    cursor: Option<Action>,
    scroll: ScrollHandle,
}

fn number(width: f32, w: &mut Window, cx: &mut Context<Host>) -> Entity<TextField> {
    let s = width.round().to_string();
    let mut field = Field::new(&s, 4).expect("bounded width");
    field.select(&field.target(), 0, s.len()).expect("width");
    cx.new(|cx| TextField::new(field, w, cx).with_text_size(px(13.)))
}

// Keyboard focus can clear the visual hover before the pointer leaves.
fn pointer_exit(a: Action, hover: &mut Option<Action>, confirm: &mut Option<(Action, Instant)>) {
    if *hover == Some(a) {
        *hover = None;
    }
    if confirm.is_some_and(|(key, _)| key == a) {
        *confirm = None;
    }
}

fn approved(armed: &mut Option<(Action, Instant)>, action: Action, now: Instant) -> bool {
    if let Some((a, t)) = *armed
        && a == action
    {
        return now.duration_since(t) >= Duration::from_millis(450);
    }
    *armed = Some((action, now));
    false
}

impl Scene {
    pub(in super::super) fn reconcile_edit_access(
        &mut self,
        sessions: &WindowSessions,
        editable: bool,
    ) {
        if !editable {
            self.structure.press = None;
            if matches!(self.structure.over, Some(Edge::Row(_) | Edge::Column(_))) {
                self.structure.clear();
            }
        }
        if let Some(menu) = &mut self.structure.menu {
            menu.restrict(sessions);
        }
    }
}

impl Menu {
    // An open menu may lose authority but never gains new commands in place.
    fn restrict(&mut self, sessions: &WindowSessions) {
        if self.editable && sessions.table_edit_authority(self.frame.key).is_err() {
            self.editable = false;
            self.confirm = None;
            self.impact = None;
        }
    }
}

impl Host {
    pub(in super::super) fn structure_menu(
        &mut self,
        frame: Frame,
        at: Option<Point>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_structure(frame, at, Request::Toolbar, w, cx);
    }

    pub(super) fn selection_menu(&mut self, frame: Frame, w: &mut Window, cx: &mut Context<Self>) {
        self.open_structure(frame, None, Request::Keyboard, w, cx);
    }

    pub(in super::super) fn column_menu(
        &mut self,
        frame: Frame,
        column: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_structure(frame, None, Request::Heading(column), w, cx);
    }

    fn open_structure(
        &mut self,
        frame: Frame,
        at: Option<Point>,
        source: Request,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked()
            || !frame.current(&self.sessions)
            || !w.is_window_active()
            || self.commit_table_input(w, cx)
        {
            return;
        }
        let editable = self.sessions.table_edit_authority(frame.key).is_ok();
        let Some(scene) = self.table.as_mut() else {
            return;
        };
        if scene.moves.held.is_some() || scene.structure.busy() {
            return;
        }
        let Some(actions) = history(&self.sessions) else {
            return;
        };
        let Some(mut g) = grid(&mut self.sessions) else {
            return;
        };
        let Some(l) = scene.renderer.hit_layout(&g, frame.key) else {
            return;
        };
        let request = match at {
            Some((x, y)) => match l.hit(x, y) {
                Some(Hit::Cell { row: 0, column }) if g.header() => Request::Heading(column),
                Some(Hit::Number(column)) => Request::Heading(column),
                Some(Hit::Cell { row, column }) => {
                    let Some(record) = g.file_record(row) else {
                        return;
                    };
                    Request::Cell { record, column }
                }
                Some(Hit::Grip(row)) => {
                    let Some(record) = g.file_record(row) else {
                        return;
                    };
                    Request::Row(record)
                }
                None => return,
            },
            None => source,
        };
        let Some(target) = scene.select_menu_target(&mut g, request) else {
            return;
        };
        let col = target.col;
        let Some((width, _, limit)) = scene.renderer.column_size(col) else {
            return;
        };
        let keyboard = matches!(source, Request::Heading(_) | Request::Keyboard);
        let at = if keyboard {
            let layout = scene.renderer.hit_layout(&g, frame.key);
            layout.and_then(|l| {
                let x = l.column(col)?.start.max(l.gutter().end) + 12.;
                let y = target
                    .row
                    .and_then(|r| g.display_row(r))
                    .and_then(|r| l.row(r))
                    .map_or(l.heading().end, |r| r.end);
                Some((x, y))
            })
        } else {
            at
        };
        let column_title =
            if g.header() && matches!(target.part, Part::Heading | Part::Cell | Part::Toolbar) {
                g.cell_text(0, col)
                    .filter(|s| !s.is_empty())
                    .map(|s| text::named_column(&s))
            } else {
                None
            }
            .unwrap_or_else(|| text::column(col));
        let input = number(width, w, cx);
        let id = input.entity_id();
        let mut handles: [FocusHandle; COUNT] = std::array::from_fn(|_| cx.focus_handle());
        handles[Width as usize] = input.read(cx).focus().clone();
        let blur = cx.on_blur(&handles[Width as usize], w, move |host, w, cx| {
            if let Some(m) = host.table.as_ref().and_then(|s| s.structure.menu.as_ref())
                && m.input.entity_id() == id
                && m.input.read(cx).value() != m.size.round().to_string()
            {
                host.menu_action(id, Width, w, cx);
            }
        });
        let mut menu = Menu {
            lifetime: std::sync::Arc::new(()),
            _blur: blur,
            frame: Frame::new(&g, &actions),
            at,
            target,
            column_title,
            size: width,
            limit,
            reset: false,
            lines: Vec::new(),
            root: cx.focus_handle(),
            editable,
            impact: None,
            confirm: None,
            input,
            handles,
            hover: None,
            cursor: None,
            scroll: ScrollHandle::new(),
        };
        menu.refresh(&g, width, limit);
        let job = (editable
            && menu
                .actions()
                .any(|(_, a)| a.deletion() || matches!(a, Cut | Clear)))
        .then(|| {
            let lifetime = std::sync::Arc::downgrade(&menu.lifetime);
            g.cancellable_impact(menu.target.row, col, move || lifetime.strong_count() == 0)
        });
        if (keyboard || at.is_none())
            && let Some(a) = menu.stops(&g).first().copied()
        {
            menu.focus(a, w, cx);
        } else {
            w.focus(&menu.root, cx);
        }
        cx.subscribe_in(&menu.input, w, move |host, _, event, w, cx| {
            if host
                .table
                .as_ref()
                .and_then(|s| s.structure.menu.as_ref())
                .is_none_or(|m| m.input.entity_id() != id)
            {
                return;
            }
            match event {
                field::Event::Submit(_) => host.menu_action(id, Width, w, cx),
                field::Event::Escape => host.escape_menu(w, cx),
                _ => {}
            }
        })
        .detach();
        scene.open = None;
        scene.motion.reset();
        scene.structure.clear();
        scene.structure.menu = Some(menu);
        cx.notify();
        let Some(job) = job else { return };
        let work = cx.background_spawn(async move { job() });
        cx.spawn(async move |host, cx| {
            let impact = work.await;
            let _ = host.update(cx, |host, cx| {
                if let Some(m) = host.table.as_mut().and_then(|s| s.structure.menu.as_mut())
                    && m.input.entity_id() == id
                    && m.frame.current(&host.sessions)
                    && m.editable
                    && host.sessions.table_edit_authority(m.frame.key).is_ok()
                {
                    m.target.filled = impact.is_some_and(|i| i.selection_filled);
                    m.impact = impact;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_menu_width(&mut self, width: Option<f32>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(scene) = self.table.as_mut() else {
            return;
        };
        let Some(m) = scene.structure.menu.as_mut() else {
            return;
        };
        if !m.frame.current(&self.sessions) {
            return;
        }
        let Some(mut g) = grid(&mut self.sessions) else {
            return;
        };
        if !scene.renderer.resize(&mut g, m.target.col, width, false) {
            return;
        }
        let Some((size, _, limit)) = scene.renderer.column_size(m.target.col) else {
            return;
        };
        let focus = m.input.read(cx).focus().is_focused(w);
        m.input
            .update(cx, |field, cx| field.set_number(size.round() as u32, w, cx));
        if focus {
            w.focus(&m.input.read(cx).focus().clone(), cx);
        }
        m.refresh(&g, size, limit);
        if matches!(m.cursor, Some(Reset | ResetAll))
            || m.cursor.is_some_and(|a| m.reason(a, &g).is_some())
        {
            m.focus(Width, w, cx);
        }
        cx.notify();
    }

    fn menu_action(
        &mut self,
        id: gpui::EntityId,
        a: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !w.is_window_active() {
            return;
        }
        let Some(scene) = self.table.as_mut() else {
            return;
        };
        let Some(m) = scene.structure.menu.as_mut() else {
            return;
        };
        if m.input.entity_id() != id
            || !m.frame.current(&self.sessions)
            || m.input.read(cx).composing()
        {
            return;
        }
        m.restrict(&self.sessions);
        let Some(g) = grid(&mut self.sessions) else {
            return;
        };
        if !m.actions().any(|(_, item)| item == a) || m.reason(a, &g).is_some() {
            return;
        }
        if a != Width {
            if m.confirm.is_some_and(|(key, _)| key != a) {
                m.confirm = None;
            }
            m.cursor = Some(a);
            w.focus(&m.handles[a as usize], cx);
        }
        if let Some(intent) = a.intent(m.target.col) {
            let frame = m.frame;
            if !matches!(intent, Intent::Order(..)) {
                self.close_structure(w, cx);
            } else {
                m.focus(a, w, cx);
                cx.notify();
            }
            self.table_menu_command(frame, intent, w, cx);
            return;
        }
        if a == ResetAll {
            let mut g = g;
            g.set_column_widths(Vec::new());
            self.set_menu_width(None, w, cx);
            return;
        }
        if a.deletion() && m.counts(a).0 > 0 && !approved(&mut m.confirm, a, Instant::now()) {
            cx.notify();
            return;
        }
        let (row, col, key) = (m.target.row, m.target.col, m.frame.key);
        let edit = match a {
            Above | Below => TableEdit::InsertRow {
                anchor: row.expect("row action"),
                after: a == Below,
            },
            Left | Right => TableEdit::InsertColumn(col + usize::from(a == Right)),
            DeleteColumn => TableEdit::DeleteColumn(col),
            DeleteRow => TableEdit::DeleteRow(row.expect("row action")),
            _ => {
                let Some((size, fit, _)) = scene.renderer.column_size(col) else {
                    return;
                };
                let width = match a {
                    Width => {
                        let Some(n) = m
                            .input
                            .read(cx)
                            .submittable()
                            .and_then(|s| s.parse::<u16>().ok())
                        else {
                            if m.input.read(cx).submittable().is_some() {
                                m.input.update(cx, |field, cx| {
                                    field.set_number(size.round() as u32, w, cx)
                                });
                            }
                            return;
                        };
                        if f32::from(n) == size.round() {
                            return;
                        }
                        Some(f32::from(n))
                    }
                    Plus => Some(size + 10.),
                    Minus => Some(size - 10.),
                    Fit => Some(fit),
                    Reset => None,
                    _ => unreachable!(),
                };
                self.set_menu_width(width, w, cx);
                return;
            }
        };
        self.close_structure(w, cx);
        self.start_cell_work(
            key,
            edit,
            if a.deletion() {
                edit::Landing::Stay
            } else {
                edit::Landing::Added
            },
            w,
            cx,
        );
    }

    fn escape_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let toolbar = self
            .table
            .as_ref()
            .and_then(|s| s.structure.menu.as_ref())
            .is_some_and(|m| m.target.part == Part::Toolbar);
        self.close_structure(w, cx);
        if toolbar && let Some(scene) = &self.table {
            scene.focus(Target::Structure, w, cx);
        }
    }

    pub(super) fn menu_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(scene) = self.table.as_mut() else {
            return false;
        };
        let Some(m) = scene.structure.menu.as_mut() else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        let shift = e.keystroke.modifiers.shift;
        let field = m.input.read(cx);
        if field.composing() {
            return false;
        }
        let current = m
            .actions()
            .map(|(_, a)| a)
            .find(|a| m.handles[*a as usize].is_focused(w));
        let id = m.input.entity_id();
        match key {
            "escape" => self.escape_menu(w, cx),
            "left" | "right" if current.is_some_and(|a| SORTS.contains(&a)) => {
                let i = SORTS
                    .iter()
                    .position(|&a| Some(a) == current)
                    .expect("focused order");
                let a = SORTS[interaction::adjacent(i, 3, key == "left")];
                self.menu_action(id, a, w, cx);
            }
            "up" | "down" if current == Some(Width) => {
                let Some((size, _, _)) = scene.renderer.column_size(m.target.col) else {
                    return true;
                };
                let n = field.value().parse::<u16>().map(f32::from).unwrap_or(size);
                let step = if shift { 10. } else { 1. };
                self.set_menu_width(Some(n + if key == "up" { step } else { -step }), w, cx);
            }
            "up" | "down" | "tab" => {
                let Some(g) = grid(&mut self.sessions) else {
                    return true;
                };
                let stops = m.stops(&g);
                if stops.is_empty() {
                    return true;
                }
                let back = key == "up" || key == "tab" && shift;
                let i = current
                    .and_then(|a| {
                        stops
                            .iter()
                            .position(|&s| s == a || SORTS.contains(&a) && SORTS.contains(&s))
                    })
                    .map_or(if back { stops.len() - 1 } else { 0 }, |i| {
                        interaction::adjacent(i, stops.len(), back)
                    });
                m.focus(stops[i], w, cx);
                cx.notify();
            }
            "enter" | "space" => {
                if !e.is_held
                    && let Some(a) = current
                {
                    self.menu_action(id, a, w, cx);
                }
            }
            _ => return current != Some(Width),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn leaving_after_keyboard_focus_withdraws_confirmation() {
        let now = Instant::now();
        let mut armed = Some((DeleteColumn, now));
        pointer_exit(DeleteColumn, &mut None, &mut armed);
        assert!(!approved(
            &mut armed,
            DeleteColumn,
            now + Duration::from_secs(1)
        ));
    }
    #[test]
    fn confirmation_requires_same_command_and_deliberate_delay() {
        let now = Instant::now();
        let mut armed = None;
        assert!(!approved(&mut armed, DeleteRow, now));
        assert!(!approved(
            &mut armed,
            DeleteRow,
            now + Duration::from_millis(449)
        ));
        assert!(approved(
            &mut armed,
            DeleteRow,
            now + Duration::from_millis(450)
        ));
        assert!(!approved(
            &mut armed,
            DeleteColumn,
            now + Duration::from_secs(2)
        ));
    }
}
