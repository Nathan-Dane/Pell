//! An inline field is bound to the exact file cell on which input began.
use super::*;
use gpui::rgb;
use pell_design::table::Hit;
use pell_views::presentation::{TableEdit, table_tools::EDIT_CELL};

pub(super) struct CellInput {
    pub(super) input: Entity<TextField>,
    original: String,
    key: SurfaceKey,
    cell: (usize, usize),
}

type Cell = (usize, usize);
pub(super) struct Retained {
    pub selection: pell_views::surface::table::Selection,
    pub anchor: Cell,
    pub head: Cell,
}

#[derive(Clone, Copy)]
pub(super) enum Landing {
    Added,
    Rectangle(Cell, Cell),
    Save(FileCommand, FileScope),
    Stay,
    Select(Option<Cell>),
    Append(usize),
}

impl Landing {
    fn request_save(&mut self, save: Self) {
        if !matches!(self, Self::Save(..)) {
            *self = save;
        }
    }
}

impl Scene {
    pub(super) fn arm(
        &mut self,
        sessions: &mut WindowSessions,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) {
        if self.moves.pending
            || self.open.is_some()
            || !matches!(sessions.active(), Some(Screen::Example(_)))
        {
            return;
        }
        let Some(mut g) = grid(sessions) else { return };
        let Some(cell) = g.selected else { return };
        if g.edits_locked() {
            return;
        }
        let Some(original) = g.cell_text(cell.0, cell.1) else {
            return;
        };
        let Ok(model) = Field::cell(&original) else {
            return;
        };
        // Preserve the extended end of a range during keyboard or edge scrolling.
        if g.selection_count() == 1 {
            g.reveal_selected();
        }
        let key = g.surface_key();
        let zoom = self
            .renderer
            .painted_layout(&g, key)
            .map_or(1., |l| l.zoom());
        let input = cx.new(|cx| {
            TextField::new(model, window, cx)
                .with_text_size(px(13. * zoom))
                .inline(true)
        });
        window.focus(&input.read(cx).focus().clone(), cx);
        self.cell = Some(CellInput {
            input,
            original,
            key,
            cell,
        });
        cx.notify();
    }

    pub(super) fn editor(
        &self,
        g: &GridState<'_, &mut TablePane>,
        p: Palette,
        cx: &Context<Host>,
    ) -> Option<Div> {
        let edit = self.cell.as_ref()?;
        if g.selected != Some(edit.cell) {
            return None;
        }
        let layout = self.renderer.painted_layout(g, edit.key)?;
        let cell = super::super::selected(g)?;
        let (Some(x), Some(y)) = (layout.column(cell.column), layout.row(cell.row)) else {
            // Keep the native client mounted while the user extends a range
            // beyond its anchor. Actual input requests a reveal on the next draw.
            let input =
                TextField::element(&edit.input, "table-cell-input", EDIT_CELL, p, false, cx);
            return Some(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size(px(1.))
                    .overflow_hidden()
                    .opacity(0.)
                    .child(input),
            );
        };
        let zoom = layout.zoom();
        let field = edit.input.read(cx);
        let width = (x.end - x.start).max(if field.armed() {
            0.
        } else {
            let available = self.renderer.frame.as_ref()?.geometry.view.width - x.start - 14.;
            let desired = field
                .value()
                .lines()
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(0) as f32
                * 9.
                * zoom
                + 30.;
            desired.min(340.).min(available)
        });
        let lines = if field.armed() {
            1
        } else {
            field.value().split(['\n', '\r']).count().min(6)
        };
        let (near, far, radius) = if g.compact() || layout.row_height() < 28. {
            (1., 2., 4.)
        } else {
            (3., 4., 7.)
        };
        let pad = if g.compact() { 7. } else { 10. };
        let input = TextField::element(&edit.input, "table-cell-input", EDIT_CELL, p, false, cx);
        Some(
            div()
                .absolute()
                .left(px(x.start + near))
                .top(px(y.start + near))
                .w(px((width - near - far).max(1.)))
                .h(px(y.end - y.start - near - far + (lines - 1) as f32 * 20.))
                .overflow_hidden()
                // The armed field owns text input, but the grid still tracks hover.
                // Keep double-clicks in the field after it places the caret.
                .when_else(
                    field.armed(),
                    |d| {
                        d.opacity(0.)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    },
                    |d| d.occlude(),
                )
                .bg(rgb(p.selected))
                .rounded(px(radius))
                .border(px(1.25))
                .border_color(rgb(p.focus))
                .px(px((pad * zoom - near - 1.25).max(0.)))
                .when(cell.row == 0 && g.header(), |d| {
                    d.font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .child(input),
        )
    }

    pub(super) fn retire_cell(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        if let Some(cell) = self.cell.take() {
            cell.input.update(cx, |field, cx| field.retire(window, cx));
        }
    }
}

impl Host {
    pub(super) fn add_table(
        &mut self,
        frame: Frame,
        i: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !frame.current(&self.sessions) || !window.is_window_active() {
            return;
        }
        if self.finish_cell(Landing::Append(i), window, cx) {
            return;
        }
        let edit = if i == 0 {
            TableEdit::AppendRow
        } else {
            TableEdit::AppendColumn
        };
        self.start_cell_work(frame.key, edit, Landing::Added, window, cx);
    }

    pub(super) fn start_cell_work(
        &mut self,
        key: SurfaceKey,
        edit: TableEdit,
        next: Landing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scene) = self.table.as_mut() else {
            return;
        };
        if scene.moves.pending || scene.moves.held.is_some() {
            return;
        }
        let retained =
            if matches!(edit, TableEdit::ReplaceCells(_)) && matches!(next, Landing::Stay) {
                grid(&mut self.sessions).and_then(|g| {
                    Some(Retained {
                        selection: g.selection(),
                        anchor: g.selection_anchor()?,
                        head: g.selection_head()?,
                    })
                })
            } else {
                None
            };
        let Ok(work) = self.sessions.start_table_edit(key, edit) else {
            return;
        };
        let owner = scene.input.entity_id();
        scene.moves.pending = true;
        scene.settling = Some(next);
        window.focus(&self.grid_focus, cx);
        cx.notify();
        let job = cx.background_spawn(async move { work.run(|| false) });
        cx.spawn_in(window, async move |host, cx| {
            let result = job.await;
            let _ = host.update_in(cx, |host, window, cx| {
                if let Some(scene) = host.table.as_mut().filter(|s| s.input.entity_id() == owner) {
                    scene.moves.pending = false;
                    let next = scene.settling.take().unwrap_or(next);
                    if let Ok(reply) = result
                        && let Ok(changed) = host.sessions.deliver_table_move(reply)
                    {
                        scene.retire_cell(window, cx);
                        if let Landing::Save(command, scope) = next {
                            // Only the accepted edit on the original pane may continue
                            // the request. Recheck permissions against its new revision.
                            if host.file_scope() == scope && !host.table_blocked() {
                                host.run_file(host.file_target(), command, window, cx);
                            }
                        } else if changed {
                            host.rebuild.retained = retained;
                            host.rebuild.after_edit = host.table_surface().map(|k| (k, next));
                        }
                    } else if let Some(edit) = &scene.cell {
                        window.focus(&edit.input.read(cx).focus().clone(), cx);
                    }
                }
                host.rebuild.wake();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn finish_for_press(
        &mut self,
        frame: Frame,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(scene) = &self.table else {
            return false;
        };
        if scene.moves.pending {
            return true;
        }
        let Some(g) = grid(&mut self.sessions) else {
            return true;
        };
        let Some(l) = scene.renderer.hit_layout(&g, frame.key) else {
            return true;
        };
        let next = match l.hit(x, y) {
            Some(Hit::Cell { row, column }) => g.file_record(row).map(|r| (r, column)),
            _ => None,
        };
        self.finish_cell(Landing::Select(next), window, cx)
    }

    // A delayed Open may install a background tab, but must never unmount
    // an editor or redirect a checked reply to a different document.
    pub(crate) fn table_holds_focus(&self) -> bool {
        self.table
            .as_ref()
            .is_some_and(|s| s.cell.is_some() || s.moves.pending)
    }

    pub(crate) fn commit_before_save(
        &mut self,
        command: FileCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let save = Landing::Save(command, self.file_scope());
        if let Some(scene) = self.table.as_mut().filter(|s| s.moves.pending) {
            // Save supersedes keyboard travel, never a previously requested save.
            if let Some(landing) = &mut scene.settling {
                landing.request_save(save);
            }
            return true;
        }
        self.finish_cell(save, window, cx)
    }

    // Only retire modified input after the original checked edit succeeds.
    pub(crate) fn commit_table_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.table.as_ref().is_some_and(|s| s.moves.pending) {
            return true;
        }
        self.finish_cell(Landing::Stay, window, cx)
    }

    fn finish_cell(&mut self, next: Landing, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(scene) = self.table.as_mut() else {
            return false;
        };
        let Some(cell) = &scene.cell else {
            return false;
        };
        let Some(value) = cell.input.read(cx).submittable() else {
            return true;
        };
        if value == cell.original {
            let focused = cell.input.read(cx).focus().is_focused(window);
            scene.retire_cell(window, cx);
            if focused {
                window.focus(&self.grid_focus, cx);
            }
            cx.notify();
            return false;
        }
        if grid(&mut self.sessions).is_some_and(|g| g.selected == Some(cell.cell)) {
            let key = cell.key;
            let value = value.to_owned();
            self.start_cell_work(key, TableEdit::Replace(value), next, window, cx);
        }
        true
    }

    pub(super) fn cell_key(
        &mut self,
        frame: Frame,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !frame.current(&self.sessions) {
            return;
        }
        let Some(scene) = &mut self.table else { return };
        if scene.moves.pending {
            if matches!(
                crate::new_note::file_shortcut(event),
                Some(FileCommand::Save | FileCommand::SaveAs)
            ) {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            return;
        }
        let k = &event.keystroke;
        let key = k.key.as_str();
        let back = k.modifiers.shift;
        let Some(cell) = &scene.cell else {
            if key == "escape"
                && self.grid_focus.is_focused(window)
                && scene.moves.held.is_none()
                && !scene.moves.pending
                && let Some(mut g) = grid(&mut self.sessions)
            {
                scene.last_cell = g.selected.or(scene.last_cell);
                g.set_selected(None);
                cx.notify();
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            if self.grid_focus.is_focused(window)
                && matches!(key, "f2" | "enter")
                && matches!(self.sessions.active(), Some(Screen::Example(_)))
            {
                scene.arm(&mut self.sessions, window, cx);
                if let Some(cell) = &scene.cell {
                    cell.input
                        .update(cx, |field, cx| field.caret_end(window, cx));
                }
                window.prevent_default();
                cx.stop_propagation();
            }
            return;
        };
        let field = cell.input.read(cx);
        if !field.focus().is_focused(window) || field.composing() {
            return;
        }
        let armed = field.armed();
        let (r, c) = cell.cell;
        if key == "enter" && k.modifiers.alt {
            cell.input.update(cx, |field, cx| field.newline(window, cx));
        } else if key == "escape" {
            scene.retire_cell(window, cx);
            if armed && let Some(mut g) = grid(&mut self.sessions) {
                scene.last_cell = g.selected;
                g.set_selected(None);
            }
            window.focus(&self.grid_focus, cx);
        } else if armed && matches!(key, "enter" | "f2") {
            cell.input
                .update(cx, |field, cx| field.caret_end(window, cx));
        } else if armed
            && (movement(k, true).is_some() || key == "tab" || history::command(k).is_some())
        {
            scene.retire_cell(window, cx);
            window.focus(&self.grid_focus, cx);
            if let Some(dir) = movement(k, true)
                && let Some(mut g) = grid(&mut self.sessions)
            {
                scene.renderer.navigate(&mut g, frame.key, dir);
            } else if key == "tab" {
                // Let toolbar traversal continue from the grid in either direction.
                return;
            } else if let Some(command) = history::command(k) {
                self.table_command(frame, command, window, cx);
            }
        } else if matches!(key, "enter" | "tab") {
            let Some(g) = grid(&mut self.sessions) else {
                return;
            };
            let next = advance(
                (g.display_row(r).unwrap_or(0), c),
                g.display_rows(),
                g.index().columns(),
                key == "tab",
                back,
            );
            let Some(row) = g.file_record(next.0) else {
                return;
            };
            let next = (row, next.1);
            if !self.finish_cell(Landing::Select(Some(next)), window, cx)
                && let Some(mut g) = grid(&mut self.sessions)
            {
                g.set_selected(Some(next));
                if let Some(scene) = &mut self.table {
                    scene.arm(&mut self.sessions, window, cx);
                }
            }
        } else {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

fn advance(cell: Cell, rows: usize, cols: usize, tab: bool, back: bool) -> Cell {
    let (r, c) = cell;
    match (tab, back) {
        (true, true) if c > 0 => (r, c - 1),
        (true, true) if r > 0 => (r - 1, cols - 1),
        (true, false) if c + 1 < cols => (r, c + 1),
        (true, false) if r + 1 < rows => (r + 1, 0),
        (false, true) if r > 0 => (r - 1, c),
        (false, false) if r + 1 < rows => (r + 1, c),
        _ => cell,
    }
}

#[test]
fn edit_travel_wraps_only_between_existing_records() {
    assert_eq!(advance((0, 2), 2, 3, true, false), (1, 0));
    assert_eq!(advance((1, 0), 2, 3, true, true), (0, 2));
    assert_eq!(advance((1, 2), 2, 3, true, false), (1, 2));
    assert_eq!(advance((0, 0), 2, 3, false, true), (0, 0));
}

#[test]
fn pending_cell_save_supersedes_travel_once() {
    for mut next in [Landing::Select(Some((2, 1))), Landing::Stay, Landing::Added] {
        next.request_save(Landing::Save(FileCommand::Save, FileScope::Background));
        next.request_save(Landing::Save(FileCommand::SaveAs, FileScope::Background));
        assert!(matches!(
            next,
            Landing::Save(FileCommand::Save, FileScope::Background)
        ));
    }
}
