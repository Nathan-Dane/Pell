use super::*;
use crate::modal::Escape;
use pell_views::surface::table::{Accepted, OrderWork};

fn change(
    grid: &mut GridState<'_, &mut TablePane>,
    choices: &mut Choices,
    target: Target,
) -> Result<Option<OrderWork>, pell_views::surface::table::TableError> {
    let command = match target {
        Target::Tool(Header) => Change::ToggleHeader,
        Target::Tool(Total) => Change::ToggleTotal,
        Target::Tool(Compact) => Change::ToggleCompact,
        Target::Pin(n) => Change::Pin(n),
        Target::RowNumbers => Change::ToggleRowNumbers,
        _ => return Ok(None),
    };
    let compact = grid.compact();
    let work = choices.apply(grid, command)?;
    if compact != grid.compact() {
        let mut position = grid.position;
        position.offset *= if compact { 32. / 24. } else { 24. / 32. };
        grid.set_position(position);
    }
    Ok(work)
}

pub(super) fn run(
    grid: &mut GridState<'_, &mut TablePane>,
    work: OrderWork,
    cx: &mut Context<Host>,
) {
    let Some(runner) = grid.queue_order(work) else {
        return;
    };
    let job = cx.background_spawn(async move { runner.run() });
    cx.spawn(async move |host, cx| {
        if let Ok(reply) = job.await {
            let _ = host.update(cx, |host, cx| {
                if host.sessions.deliver_order(reply) == Accepted::Visible {
                    cx.notify();
                }
            });
        }
    })
    .detach();
}

pub(super) fn adjacent(i: usize, len: usize, back: bool) -> usize {
    if back {
        (i + len - 1) % len
    } else {
        (i + 1) % len
    }
}

#[derive(Debug, PartialEq)]
enum Level {
    Columns,
    Panel,
}

// One press leaves one level, so a held Escape leaves no more.
fn leaving(event: &KeyDownEvent, choosing: bool) -> Option<Level> {
    (Escape::from_event(event) == Some(Escape::Fresh)).then_some(if choosing {
        Level::Columns
    } else {
        Level::Panel
    })
}

impl MoveGuard {
    pub(super) fn allows_hints(&self, open: Option<TableTool>) -> bool {
        self.held.is_none() && open.is_none()
    }

    /// The button whose hint keyboard focus shows, and whether buttons offer
    /// their tooltips. A tooltip stays hidden after keyboard input and the focus
    /// hint needs it, so the two never show together.
    pub(super) fn hints(
        &self,
        open: Option<TableTool>,
        focus: Option<Target>,
        keyboard_input: bool,
    ) -> (Option<Target>, bool) {
        let allowed = self.allows_hints(open);
        let focus = focus.filter(|target| {
            allowed
                && keyboard_input
                && matches!(
                    target,
                    Target::Tool(_) | Target::Command(_) | Target::Structure
                )
        });
        (focus, allowed)
    }
}

impl Scene {
    pub(super) fn submit(&mut self, sessions: &mut WindowSessions, cx: &mut Context<Host>) {
        if let Some(mut grid) = grid(sessions)
            && let Ok(work) = self.choices.submit(&mut grid)
        {
            run(&mut grid, work, cx);
        }
    }

    pub(super) fn focused(&self, window: &Window) -> Option<Target> {
        self.focus
            .iter()
            .find(|(_, f)| f.is_focused(window))
            .map(|(key, _)| *key)
    }

    pub(super) fn focus(&self, key: Target, window: &mut Window, cx: &mut Context<Host>) {
        match key {
            Target::Option(i) => self.scroll.scroll_to_item(i),
            Target::Pin(i) => {
                self.panel_scroll.scroll_to_item(1);
                self.scroll.scroll_to_item(i);
            }
            Target::RowNumbers => self.panel_scroll.scroll_to_item(3),
            Target::Column => self.panel_scroll.scroll_to_item(0),
            Target::Input => self.panel_scroll.scroll_to_item(1),
            Target::Clear => self.panel_scroll.scroll_to_item(2),
            _ => {}
        }
        if let Some((_, handle)) = self.focus.iter().find(|(k, _)| *k == key) {
            window.focus(handle, cx);
        }
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Host>) {
        self.choosing = false;
        if let Some(tool) = self.open.take() {
            self.focus(Target::Tool(tool), window, cx);
        }
    }

    fn activate(
        &mut self,
        sessions: &mut WindowSessions,
        key: Target,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) {
        let mut next = key;
        match key {
            Target::Tool(tool @ (Pins | Filter)) => {
                self.choosing = false;
                if self.open == Some(tool) {
                    self.close(window, cx);
                    return;
                }
                self.open = Some(tool);
                let Some(grid) = grid(sessions) else {
                    return;
                };
                self.choices.open(&grid, tool);
                next = match tool {
                    Pins => Target::Pin(self.renderer.pins().0),
                    _ => Target::Input,
                };
            }
            Target::Column => {
                self.choosing = true;
                next = Target::Option(self.choices.filter_column);
            }
            Target::Option(i) => {
                self.choosing = false;
                next = Target::Column;
                if self.open != Some(Filter) {
                    return;
                }
                self.choices.filter_column = i;
                self.submit(sessions, cx);
            }
            Target::RowNumbers | Target::Pin(_) if self.open != Some(Pins) => return,
            Target::Clear => {
                self.input.update(cx, |field, cx| field.clear(window, cx));
                next = Target::Input;
            }
            Target::Tool(Header | Total | Compact) | Target::Pin(_) | Target::RowNumbers => {
                if matches!(key, Target::Tool(_)) {
                    self.open = None;
                    self.choosing = false;
                }
                if let Some(mut grid) = grid(sessions)
                    && let Ok(Some(work)) = change(&mut grid, &mut self.choices, key)
                {
                    run(&mut grid, work, cx);
                }
            }
            _ => return,
        }
        self.focus(next, window, cx);
    }

    fn tab(
        &mut self,
        sessions: &mut WindowSessions,
        files: FileAvailability,
        grid_focus: (&FocusHandle, bool),
        back: bool,
        window: &mut Window,
        cx: &mut Context<Host>,
    ) -> bool {
        let current = self.focused(window);
        let mut stops = vec![None];
        let Some(history) = history(sessions) else {
            return false;
        };
        let Some(grid) = grid(sessions) else {
            return false;
        };
        let Ok(items) = items(&grid, self.renderer.pins().0, &history, files) else {
            return false;
        };
        for item in items.into_iter().filter(|item| item.enabled) {
            stops.push(Some(item.target));
            if let Some(tool) = self.open
                && item.target == Target::Tool(tool)
            {
                if self.choosing {
                    stops.push(current);
                } else {
                    match tool {
                        Pins => stops.extend([
                            Some(Target::Pin(self.renderer.pins().0)),
                            Some(Target::RowNumbers),
                        ]),
                        Filter => {
                            stops.extend([Some(Target::Column), Some(Target::Input)]);
                            if !self.choices.contains.is_empty() {
                                stops.push(Some(Target::Clear));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        let i = stops.iter().position(|&s| s == current).unwrap_or(0);
        if !grid_focus.1 && ((back && i == 0) || (!back && i + 1 == stops.len())) {
            return false;
        }
        let next = stops[adjacent(i, stops.len(), back)];
        if matches!(
            next,
            None | Some(Target::Tool(_) | Target::Command(_) | Target::Structure)
        ) {
            self.open = None;
            self.choosing = false;
        }
        if let Some(target) = next {
            self.focus(target, window, cx)
        } else {
            window.focus(grid_focus.0, cx)
        }
        true
    }
}

impl Host {
    pub(crate) fn activate_table_tool(
        &mut self,
        key: SurfaceKey,
        tool: TableTool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || self.table_surface() != Some(key) {
            return;
        }
        let Some(scene) = &mut self.table else {
            return;
        };
        let Some(grid) = grid(&mut self.sessions) else {
            return;
        };
        if !pell_views::presentation::table_tools::read_only(&grid, scene.renderer.pins().0)
            .is_ok_and(|buttons| buttons.iter().any(|b| b.tool == tool && b.enabled))
        {
            return;
        }
        if tool == Sort {
            let column = grid.selected.or(scene.last_cell).map_or(0, |(_, c)| c);
            let Some(actions) = history(&self.sessions) else {
                return;
            };
            let Some(grid) = super::grid(&mut self.sessions) else {
                return;
            };
            let frame = Frame::new(&grid, &actions);
            self.column_menu(frame, column, window, cx);
            return;
        }
        scene.activate(&mut self.sessions, Target::Tool(tool), window, cx);
        if matches!(tool, Header | Total | Compact) {
            window.focus(&self.grid_focus, cx);
        }
        cx.notify();
    }

    pub(super) fn table_event(
        &mut self,
        frame: Frame,
        event: Event,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !frame.current(&self.sessions) {
            return;
        }
        if !matches!(
            event,
            Event::Activate(Target::Command(Tool::Save | Tool::SaveAs))
        ) && self.commit_table_input(window, cx)
        {
            return;
        }
        if matches!(event, Event::Activate(Target::Structure)) {
            self.structure_menu(frame, None, window, cx);
            return;
        }
        let Some(scene) = &mut self.table else { return };
        match event {
            Event::Activate(Target::Command(tool @ (Tool::Save | Tool::SaveAs))) => {
                let files = self.table_files();
                let command = match tool {
                    Tool::Save if files.save => pell_views::operations::FileCommand::Save,
                    Tool::SaveAs if files.save_as => pell_views::operations::FileCommand::SaveAs,
                    _ => return,
                };
                self.run_file(self.file_target(), command, window, cx);
            }
            Event::Activate(Target::Command(tool @ (Tool::Undo | Tool::Redo))) => {
                self.table_command(frame, Command::History(tool), window, cx);
            }
            Event::Activate(key) => {
                scene.activate(&mut self.sessions, key, window, cx);
                if matches!(key, Target::Tool(Header | Total | Compact)) && !self.tab_navigation {
                    window.focus(&self.grid_focus, cx);
                }
            }
            Event::Dismiss => scene.close(window, cx),
        }
        cx.notify();
    }

    pub(super) fn table_key(
        &mut self,
        frame: Frame,
        files: FileAvailability,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.table_blocked() || !frame.current(&self.sessions) {
            return;
        }
        let Some(scene) = &mut self.table else { return };
        let stroke = &event.keystroke;
        let focused = scene.focused(window);
        // Let the button arm on key down, then keep Windows from queuing
        // a space for a filter field opened by the matching release.
        #[cfg(windows)]
        if crate::controls::is_button_space(stroke)
            && focused.is_some_and(|target| target != Target::Input)
        {
            cx.stop_propagation();
            return;
        }
        if focused == Some(Target::Input) && scene.input.read(cx).composing() {
            if crate::is_traversal(stroke) {
                cx.stop_propagation();
            }
            return;
        }
        let key = stroke.key.as_str();
        if crate::is_traversal(stroke) {
            if !scene.tab(
                &mut self.sessions,
                files,
                (&self.grid_focus, self.table_gallery),
                stroke.modifiers.shift,
                window,
                cx,
            ) {
                return;
            }
        } else if key == "escape" && scene.open.is_some() {
            match leaving(event, scene.choosing) {
                Some(Level::Columns) => {
                    scene.choosing = false;
                    scene.focus(Target::Column, window, cx);
                }
                Some(Level::Panel) => scene.close(window, cx),
                None => {}
            }
        } else if matches!(key, "left" | "right" | "up" | "down") && !stroke.modifiers.modified() {
            let back = matches!(key, "left" | "up");
            let Some(grid) = grid(&mut self.sessions) else {
                return;
            };
            let columns = grid.index().columns();
            match focused {
                Some(Target::Pin(i)) => scene.activate(
                    &mut self.sessions,
                    Target::Pin(adjacent(i, scene.renderer.pins().1 + 1, back)),
                    window,
                    cx,
                ),
                Some(Target::Option(i)) => {
                    scene.focus(Target::Option(adjacent(i, columns, back)), window, cx)
                }
                Some(Target::Column) => scene.activate(
                    &mut self.sessions,
                    Target::Option(adjacent(scene.choices.filter_column, columns, back)),
                    window,
                    cx,
                ),
                _ => return,
            }
        } else {
            return;
        }
        self.tab_navigation = true;
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gallery::table::{TablePreset, sample};
    use pell_views::surface::table::{Direction, TableError};

    #[test]
    fn settings_resubmit_the_combined_draft_and_ignore_old_replies() -> Result<(), TableError> {
        let mut sessions = sample(TablePreset::default());
        let mut grid = grid(&mut sessions).expect("grid");
        let mut choices = Choices::new(&grid);
        grid.set_selected(Some((1, 2)));
        let old = choices.cycle_sort(&mut grid, 2)?.run(|| false)?;
        grid.set_selected(Some((2, 1)));
        choices.open(&grid, Filter);
        choices.contains = "Clay".into();
        let mut current = choices.submit(&mut grid)?.run(|| false)?;
        assert!(change(&mut grid, &mut choices, Target::RowNumbers)?.is_none());
        assert!(!grid.row_numbers());
        assert!(change(&mut grid, &mut choices, Target::Tool(Total))?.is_none());
        assert!(grid.total());
        assert!(grid.order_pending());
        for key in [Target::Tool(Header), Target::Tool(Compact), Target::Pin(1)] {
            let reply = current;
            current = change(&mut grid, &mut choices, key)?
                .expect("replacement")
                .run(|| false)?;
            assert_eq!(grid.accept_order(reply), Err(TableError::Stale));
        }
        assert_eq!(grid.accept_order(old), Err(TableError::Stale));
        assert!(grid.order_pending());
        grid.accept_order(current)?;
        assert_eq!(
            grid.order().and_then(|order| order.sort),
            Some((2, Direction::Ascending))
        );
        assert_eq!(grid.display_rows(), 5);
        assert_eq!(grid.selected.map(|(_, c)| c), Some(1));
        assert!(change(&mut grid, &mut choices, Target::Tool(Header))?.is_none());
        choices.contains = "absent".into();
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert!(grid.selected.is_none());
        choices.contains.clear();
        let reply = choices.submit(&mut grid)?.run(|| false)?;
        grid.accept_order(reply)?;
        assert_eq!(grid.selected.map(|(_, c)| c), Some(1));
        Ok(())
    }

    #[test]
    fn captured_row_suppresses_toolbar_hints_until_release() {
        let mut sessions = sample(TablePreset::default());
        let live = grid(&mut sessions).expect("sample");
        let key = live.surface_key();
        let renderer = crate::content::table::scrolling_renderer(&live);
        let layout = renderer.hit_layout(&live, key).expect("painted");
        let mut moves = MoveGuard::default();
        assert!(moves.allows_hints(None));
        assert_eq!(moves.press(&mut sessions, key, &layout, 35., 89.), Some(1));
        assert!(!moves.allows_hints(None));
        let focus = Some(Target::Command(Tool::Undo));
        assert_eq!(moves.hints(None, focus, true), (None, false));
        assert!(
            moves
                .release(&mut sessions, &renderer, &mut Motion::default(), 89., true)
                .is_none()
        );
        assert!(moves.allows_hints(None));
        assert!(!moves.allows_hints(Some(Filter)));
    }

    #[test]
    fn focus_hints_follow_the_last_input_and_panels_withdraw_all_hints() {
        let moves = MoveGuard::default();
        for button in [Target::Tool(Header), Target::Command(Tool::Undo)] {
            let focus = Some(button);
            // Keyboard, then pointer, then keyboard again. Focus stays put.
            assert_eq!(moves.hints(None, focus, true), (focus, true));
            assert_eq!(moves.hints(None, focus, false), (None, true));
            assert_eq!(moves.hints(None, focus, true), (focus, true));
        }
        assert_eq!(moves.hints(None, Some(Target::Input), true), (None, true));
        assert_eq!(moves.hints(None, None, false), (None, true));
        // GPUI drops a pending or visible tooltip once its button stops offering one.
        for open in [Pins, Filter] {
            for keyboard in [true, false] {
                let focus = Some(Target::Tool(open));
                assert_eq!(moves.hints(Some(open), focus, keyboard), (None, false));
            }
        }
    }

    #[test]
    fn held_escape_leaves_only_one_panel_level() {
        let mut event = KeyDownEvent {
            keystroke: Keystroke::parse("escape").expect("key"),
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(leaving(&event, true), Some(Level::Columns));
        event.is_held = true;
        assert_eq!(leaving(&event, false), None);
        assert_eq!(leaving(&event, true), None);
        event.is_held = false;
        assert_eq!(leaving(&event, false), Some(Level::Panel));
    }

    #[test]
    fn radio_navigation_wraps() {
        assert_eq!(adjacent(0, 3, true), 2);
        assert_eq!(adjacent(2, 3, false), 0);
        assert_eq!(adjacent(0, 1, true), 0);
    }
}
