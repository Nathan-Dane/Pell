use super::*;
#[cfg(test)]
use pell_views::{
    CloseStep,
    operations::CloseScope,
    presentation::{Presenter, find::Hit, gallery_table::small_session},
};

#[cfg(test)]
fn note() -> Screen {
    let mut p = Presenter::untitled();
    p.replace_source(&p.source_capture().expect("source"), "ab ab")
        .expect("insert");
    Screen::Example(p)
}

#[cfg(test)]
fn start(state: &mut State, sessions: &WindowSessions, query: &str) -> Job {
    state.submit(sessions, query).expect("query");
    state.begin(sessions).expect("worker")
}

#[test]
fn only_latest_submission_can_publish_or_spend_the_guard() {
    let sessions = WindowSessions::new(note());
    let mut state = State::default();
    let late = start(&mut state, &sessions, "ab").run().expect("scan");
    for query in ["a", "missing", "ab"] {
        state.submit(&sessions, query).expect("replacement");
        assert!(state.begin(&sessions).is_none());
    }
    assert!(state.finish(&sessions, Some(late)).is_none());
    assert!(state.current(&sessions).is_none());
    let latest = state.begin(&sessions).expect("latest").run();
    let episode = state.finish(&sessions, latest).expect("accepted");
    assert_eq!(
        episode.automatic(&sessions).expect("jump").hit,
        Hit::Text(0..2)
    );
    assert!(episode.automatic(&sessions).is_none());
    assert!(state.begin(&sessions).is_none());
    assert_eq!(state.current(&sessions).expect("ready").0.query(), "ab");
}

#[test]
fn dismissal_cancels_but_reopening_waits_for_the_actual_worker() {
    let sessions = WindowSessions::new(note());
    let mut state = State::default();
    state.rescan(&sessions);
    assert!(state.episode.is_none());
    let old = start(&mut state, &sessions, "a");
    state.submit(&sessions, "b").expect("pending");
    state.dismiss();
    assert_eq!(old.generation.strong_count(), 0);
    state.submit(&sessions, "a").expect("reopen");
    assert!(state.begin(&sessions).is_none());
    assert!(old.run().is_none());
    assert!(state.finish(&sessions, None).is_none());
    let running = state.begin(&sessions).expect("reopened");
    state.submit(&sessions, "").expect("clear");
    assert!(running.run().is_none());
    assert!(state.finish(&sessions, None).is_none());
    assert!(state.begin(&sessions).is_none());
    assert!(state.current(&sessions).is_none());
}

#[test]
fn returning_to_the_same_mount_requires_a_fresh_passive_scan() {
    let mut sessions = WindowSessions::new(note());
    let a = sessions.active_id().expect("first");
    let b = sessions.add_background(note());
    let mut state = State::default();
    let old = start(&mut state, &sessions, "ab").run();
    for id in [b, a] {
        assert!(sessions.activate(id));
        state.rescan(&sessions);
        assert!(state.begin(&sessions).is_none());
    }
    assert!(state.finish(&sessions, old).is_none());
    let fresh = state.begin(&sessions).expect("return").run();
    let episode = state.finish(&sessions, fresh).expect("passive");
    assert!(episode.automatic(&sessions).is_none());
    assert_eq!(
        state
            .manual(&sessions, Direction::Previous)
            .expect("step")
            .hit,
        Hit::Text(3..5)
    );
}

#[test]
fn pending_query_samples_selection_before_the_worker_slot_opens() {
    let mut sessions = WindowSessions::new(note());
    let mut state = State::default();
    let old = start(&mut state, &sessions, "a");
    state.submit(&sessions, "ab").expect("pending");
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("editor")
    };
    p.select_source_utf16(&p.source_capture().expect("source"), 2..2)
        .expect("move caret");
    assert!(state.finish(&sessions, old.run()).is_none());
    let latest = state.begin(&sessions).expect("latest").run();
    let episode = state.finish(&sessions, latest).expect("hits");
    assert!(episode.automatic(&sessions).is_none());
    assert_eq!(
        state.manual(&sessions, Direction::Next).expect("step").hit,
        Hit::Text(3..5)
    );
}

#[test]
fn manual_input_spends_a_pending_jump_and_edits_retire_hits() {
    let mut sessions = WindowSessions::new(note());
    let mut state = State::default();
    let job = start(&mut state, &sessions, "a");
    assert!(state.manual(&sessions, Direction::Next).is_none());
    let episode = state.finish(&sessions, job.run()).expect("accepted");
    assert!(episode.automatic(&sessions).is_none());
    assert!(state.current(&sessions).is_some());
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("editor")
    };
    p.replace_source(&p.source_capture().expect("source"), "a")
        .expect("edit");
    assert!(state.current(&sessions).is_none());
    state.rescan(&sessions);
    let fresh = state.begin(&sessions).expect("edited input").run();
    let episode = state.finish(&sessions, fresh).expect("updated");
    assert!(episode.automatic(&sessions).is_none());
}

#[test]
fn replacement_and_changed_projection_hide_completed_hits() {
    let mut sessions = WindowSessions::new(note());
    let mut state = State::default();
    let complete = start(&mut state, &sessions, "a").run();
    assert!(state.finish(&sessions, complete).is_some());
    sessions.replace_active(note());
    assert!(state.current(&sessions).is_none());
    assert!(state.manual(&sessions, Direction::Next).is_none());

    let mut table = small_session();
    let late = start(&mut state, &table, "a").run();
    table.active_table_mut().expect("grid").set_compact(true);
    assert!(state.finish(&table, late).is_none());
    state.rescan(&table);
    let fresh = state.begin(&table).expect("new projection").run();
    assert!(state.finish(&table, fresh).is_some());
    table.active_table_mut().expect("grid").set_compact(false);
    assert!(state.current(&table).is_none());
}

#[test]
fn last_tab_and_window_commit_both_retire_pending_and_in_flight_work() {
    for scope in [CloseScope::Tab, CloseScope::Window] {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let mut state = State::default();
        let late = start(&mut state, &sessions, "a").run();
        state.submit(&sessions, "b").expect("pending");
        crate::close::checked_close(&mut sessions, scope);
        match sessions.finish_close() {
            CloseStep::Window => state.close_window(),
            CloseStep::Removed(_) => state.rescan(&sessions),
            _ => panic!("expected committed close"),
        }
        assert!(state.episode.is_none());
        assert!(state.finish(&sessions, late).is_none());
        assert!(state.begin(&sessions).is_none());
        assert!(state.submit(&sessions, "c").is_err());
    }
}

#[test]
fn shortcuts_respect_the_platform_field_and_modifiers() {
    use gpui::Keystroke;
    for mac in [true, false] {
        let primary = |name| {
            let mut key = Keystroke::parse(name).expect("key");
            key.modifiers.platform = mac;
            key.modifiers.control = !mac;
            key
        };
        let mut open = primary("f");
        assert_eq!(shortcut(&open, false, mac), Some(Action::Open));
        assert_eq!(shortcut(&open, true, !mac), None);
        open.modifiers.shift = true;
        assert_eq!(shortcut(&open, true, mac), None);
        let mut step = if mac {
            primary("g")
        } else {
            Keystroke::parse("f3").expect("F3")
        };
        let mut enter = Keystroke::parse("enter").expect("Enter");
        for (shift, direction) in [(false, Direction::Next), (true, Direction::Previous)] {
            step.modifiers.shift = shift;
            enter.modifiers.shift = shift;
            assert_eq!(shortcut(&step, false, mac), Some(Action::Step(direction)));
            assert_eq!(shortcut(&enter, true, mac), Some(Action::Step(direction)));
            assert_eq!(shortcut(&enter, false, mac), None);
        }
        step.modifiers.alt = true;
        assert_eq!(shortcut(&step, true, mac), None);
        let escape = Keystroke::parse("escape").expect("Escape");
        assert_eq!(shortcut(&escape, true, mac), Some(Action::Close));
        assert_eq!(shortcut(&escape, false, mac), None);
    }
}

#[test]
fn a_late_field_transfer_reconciles_once_without_an_automatic_jump() {
    let sessions = WindowSessions::new(note());
    let mut state = State::default();
    let old = start(&mut state, &sessions, "a").run();
    let episode = state.finish(&sessions, old).expect("original");
    assert!(!episode.reconcile(&sessions, "a"));
    assert!(episode.reconcile(&sessions, "missing"));
    assert!(state.current(&sessions).is_none());
    state.rescan(&sessions);
    let work = state.begin(&sessions).expect("replacement");
    let episode = state.finish(&sessions, work.run()).expect("fresh");
    assert!(episode.automatic(&sessions).is_none());
    assert!(!episode.reconcile(&sessions, "missing"));
    let (find, reply) = state.current(&sessions).expect("new count");
    assert_eq!(find.query(), "missing");
    assert!(matches!(reply.hits(), pell_views::presentation::find::Hits::Text(h) if h.is_empty()));
    assert!(state.begin(&sessions).is_none());
}

#[test]
fn direct_replacement_invalidates_a_scan_before_deferred_capture() {
    let mut sessions = WindowSessions::new(note());
    let mut state = State::default();
    let old = start(&mut state, &sessions, "ab").run();
    sessions.replace_active(note());
    let episode = state.episode.as_mut().expect("query");
    assert!(episode.reconcile(&sessions, "ab"));
    assert!(!episode.reconcile(&sessions, "ab"));
    assert!(state.finish(&sessions, old).is_none());
    state.rescan(&sessions);
    let work = state.begin(&sessions).expect("new document");
    let episode = state.finish(&sessions, work.run()).expect("new results");
    assert!(episode.automatic(&sessions).is_none());
}

#[test]
fn focus_return_or_same_cell_press_spends_only_the_jump() {
    let mut sessions = small_session();
    sessions
        .active_table_mut()
        .expect("grid")
        .set_selected(Some((1, 0)));
    let mut state = State::default();
    let job = start(&mut state, &sessions, "Basil");
    state.interrupt();
    let episode = state.finish(&sessions, job.run()).expect("still current");
    assert!(episode.automatic(&sessions).is_none());
    assert_eq!(
        state.manual(&sessions, Direction::Next).expect("wrap").hit,
        Hit::Cell(1, 0)
    );
}

#[test]
fn pinned_hit_under_the_second_row_moves_the_whole_panel() {
    use pell_design::placement::browser::Area;
    let panel = Area {
        left: 20.,
        top: 50.,
        width: 390.,
        height: 74.,
    };
    let cell = Area {
        left: 380.,
        top: 106.,
        width: 50.,
        height: 30.,
    };
    assert!(row::panel_top(panel, Some(cell), 600.) >= cell.bottom());
    assert_eq!(
        row::panel_top(panel, Some(Area { left: 410., ..cell }), 600.),
        panel.top
    );
    assert_eq!(row::panel_top(panel, None, 600.), panel.top);
}

#[test]
fn source_composition_hides_hits_until_a_passive_refresh() {
    let mut sessions = WindowSessions::new(note());
    let mut state = State::default();
    let result = start(&mut state, &sessions, "ab").run();
    let episode = state.finish(&sessions, result).expect("original");
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("note")
    };
    p.mark_source(&p.source_capture().expect("source"), None, "A", None)
        .expect("preedit");
    assert!(episode.reconcile(&sessions, "ab"));
    state.rescan(&sessions);
    assert!(state.current(&sessions).is_none());
    assert!(state.begin(&sessions).is_none());
    let Some(Screen::Example(p)) = sessions.active_mut() else {
        panic!("note")
    };
    p.cancel_source(&p.source_capture().expect("marked"))
        .expect("cancel");
    assert!(
        state
            .episode
            .as_mut()
            .expect("query")
            .reconcile(&sessions, "ab")
    );
    state.rescan(&sessions);
    let result = state.begin(&sessions).expect("ready").run();
    let episode = state.finish(&sessions, result).expect("refreshed");
    assert!(episode.automatic(&sessions).is_none());
    assert!(state.current(&sessions).is_some());
}

#[test]
fn query_preedit_blocks_traversal_but_preserves_native_input() {
    for mac in [true, false] {
        for shift in [false, true] {
            for name in ["tab", "escape", "enter", "f", "g", "f3", "a"] {
                let mut key = gpui::Keystroke::parse(name).expect("key");
                key.modifiers.shift = shift;
                if matches!(name, "f" | "g") {
                    key.modifiers.platform = mac;
                    key.modifiers.control = !mac;
                }
                let expected = match name {
                    "tab" | "escape" => Route::StopPropagation,
                    _ => Route::Platform,
                };
                assert_eq!(route(&key, true, true, mac), expected);
                if name == "tab" {
                    assert_eq!(route(&key, true, false, mac), Route::Platform);
                }
                if name == "enter" {
                    assert!(matches!(
                        route(&key, true, false, mac),
                        Route::Find(Action::Step(_))
                    ));
                }
            }
        }
    }
}

#[test]
fn marked_query_stops_window_show_with_files_hidden_or_docked() {
    use pell_views::presentation::field::{Field, MAX_BYTES};

    // Both layouts bubble Show to the same window listener. Capture must
    // decide before any sidebar focus or visibility check.
    for mac in [true, false] {
        let mut show = gpui::Keystroke::parse("j").expect("J");
        show.modifiers.platform = mac;
        show.modifiers.control = !mac;
        show.modifiers.shift = true;
        for commit in [true, false] {
            let mut query = Field::new("", MAX_BYTES).expect("query");
            let capture = |q: &Field| route(&show, true, q.submittable().is_none(), mac);
            assert_eq!(capture(&query), Route::Platform);
            query.mark(&query.target(), None, "日", None).expect("mark");
            assert_eq!(capture(&query), Route::StopPropagation);
            if commit {
                assert!(query.unmark(&query.target()).expect("commit"));
            } else {
                query.cancel();
            }
            assert_eq!(capture(&query), Route::Platform);
        }
        assert_eq!(route(&show, false, true, mac), Route::Platform);
        assert_eq!(route(&show, true, true, !mac), Route::Platform);
        let mut other = show.clone();
        other.key = "k".into();
        assert_eq!(route(&other, true, true, mac), Route::Platform);
        other = show.clone();
        other.modifiers.alt = true;
        assert_eq!(route(&other, true, true, mac), Route::Platform);
        other = show.clone();
        other.modifiers.shift = false;
        assert_eq!(route(&other, true, true, mac), Route::Platform);
        other = show.clone();
        other.modifiers.platform = true;
        other.modifiers.control = true;
        assert_eq!(route(&other, true, true, mac), Route::Platform);
        show.modifiers.function = true;
        let expected = if mac {
            Route::Platform
        } else {
            Route::StopPropagation
        };
        assert_eq!(route(&show, true, true, mac), expected);
    }
}

#[cfg(feature = "native-checks")]
pub(crate) fn find_grid_input(name: &'static str) {
    use crate::desktop::MORE;
    use gpui::PlatformInput;
    use pell_views::presentation::{files::Files, gallery_table::small_session};
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };

    let mut sessions = small_session();
    sessions
        .active_table_mut()
        .expect("table")
        .set_selected(Some((1, 2)));
    let title = "Find in table";
    let done = Rc::new(Cell::new(false));
    let completed = done.clone();
    pell_platform::run(title, move |window, cx| {
        let view =
            crate::build_host(title, sessions, Some((Files::native(&[]), None)), None)(window, cx);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            let until = Instant::now() + Duration::from_secs(8);
            while !cx.update(|w, _| w.is_window_active()).expect("window") {
                assert!(Instant::now() < until, "activate");
                executor.timer(Duration::from_millis(20)).await;
            }
            let open = || {
                let mut keystroke = gpui::Keystroke::parse("f").expect("key");
                keystroke.modifiers.platform = cfg!(target_os = "macos");
                keystroke.modifiers.control = !cfg!(target_os = "macos");
                KeyDownEvent {
                    keystroke,
                    is_held: false,
                    prefer_character_input: false,
                }
            };
            host.update_in(cx, |h, w, cx| {
                h.focus_editor(w, cx);
                assert!(!h.launch_keys.suppress(true, &open()));
            })
            .expect("hold launch key");
            // X11 repeats can arrive as fresh key-down events.
            for repeat in [true, false] {
                cx.update(|w, cx| {
                    w.draw(cx).clear(cx);
                    w.dispatch_event(PlatformInput::KeyDown(open()), cx);
                })
                .expect("shortcut");
                host.update_in(cx, |h, w, cx| {
                    h.launch_keys.release("f");
                    if repeat {
                        assert!(h.tabs.find.row.is_none());
                    } else {
                        assert!(h.find_focused(w, cx));
                        h.tabs
                            .find
                            .row
                            .as_ref()
                            .expect("row")
                            .field
                            .update(cx, |f, cx| f.set_number(8, w, cx));
                    }
                })
                .expect("launch guard");
            }
            while !host
                .read_with(cx, |h, _| h.tabs.find.current(&h.sessions).is_some())
                .expect("query")
            {
                assert!(Instant::now() < until, "find the unique 8");
                executor.timer(Duration::from_millis(20)).await;
            }
            host.update_in(cx, |h, w, cx| h.focus_editor(w, cx))
                .expect("return to grid");
            cx.update(|w, cx| w.draw(cx).clear(cx)).expect("paint");
            host.update_in(cx, |h, w, cx| {
                h.check_find_gestures(w, cx, |h, w, cx| h.step_find(Direction::Next, w, cx));
                h.table_cell_input()
                    .expect("draft")
                    .update(cx, |f, cx| f.set_number(42, w, cx));
            })
            .expect("same-cell wrap");
            for attempt in 0..3 {
                host.update_in(cx, |h, w, cx| {
                    assert_eq!(h.table_cell_input().expect("draft").read(cx).value(), "42");
                    h.open_find(w, cx);
                    assert!(h.grid_focus.is_focused(w));
                    assert!(h.table_cell_input().is_none(), "edit must be pending");
                    if attempt < 2 {
                        h.sessions.cancel_table_move();
                        if attempt == 1 {
                            w.focus(h.buttons.get(&("desktop", MORE)).expect("More"), cx);
                        }
                    }
                })
                .expect("request Find");
                while !host
                    .read_with(cx, |h, _| {
                        if attempt < 2 {
                            h.table_cell_input().is_some()
                        } else {
                            !h.table_holds_focus()
                                && h.sessions
                                    .active()
                                    .and_then(|s| s.table(h.sessions.active_id()?))
                                    .is_some()
                        }
                    })
                    .expect("cell delivery")
                {
                    assert!(Instant::now() < until, "cell delivery");
                    executor.timer(Duration::from_millis(20)).await;
                }
                host.update_in(cx, |h, w, cx| {
                    if attempt < 2 {
                        let draft = h.table_cell_input().expect("retained").read(cx);
                        assert_eq!(draft.value(), "42");
                        assert_eq!(draft.focus().is_focused(w), attempt == 0);
                        if attempt == 1 {
                            assert!(
                                h.buttons
                                    .get(&("desktop", MORE))
                                    .expect("More")
                                    .is_focused(w),
                                "late refusal stole focus"
                            );
                            w.focus(&draft.focus().clone(), cx);
                        }
                    } else {
                        assert!(h.find_focused(w, cx));
                        assert!(!h.find_cell_active());
                        assert_eq!(
                            h.sessions
                                .active_table_mut()
                                .expect("rebuilt")
                                .cell_text(1, 2)
                                .as_deref(),
                            Some("42")
                        );
                        // The committed 42 now matches alongside Dill and Oregano.
                        h.tabs
                            .find
                            .row
                            .as_ref()
                            .expect("query after edit")
                            .field
                            .update(cx, |f, cx| f.set_number(4, w, cx));
                    }
                })
                .expect("landing");
            }
            while !host
                .read_with(cx, |h, _| {
                    h.tabs
                        .find
                        .current(&h.sessions)
                        .is_some_and(|(find, _)| find.query() == "4")
                })
                .expect("updated query")
            {
                assert!(Instant::now() < until, "find all three counts containing 4");
                executor.timer(Duration::from_millis(20)).await;
            }
            let edited = host
                .read_with(cx, |h, _| {
                    let key = h.table_surface().expect("edited table");
                    let tab = h.sessions.active().expect("tab");
                    let grid = tab.table(key.open).expect("grid");
                    assert_eq!(grid.selected, Some((1, 2)));
                    key.content
                })
                .expect("first match");
            let step = if cfg!(target_os = "macos") { "g" } else { "f3" };
            for (key, shift, record) in [
                ("enter", false, 4),
                (step, false, 9),
                ("enter", false, 1), // wrap forward
                (step, true, 9),     // wrap backward
                ("enter", true, 4),
                ("escape", false, 4),
            ] {
                cx.update(|w, cx| {
                    w.draw(cx).clear(cx);
                    let mut keystroke = gpui::Keystroke::parse(key).expect("navigation key");
                    keystroke.modifiers.platform = key == "g";
                    keystroke.modifiers.shift = shift;
                    w.dispatch_event(
                        PlatformInput::KeyDown(KeyDownEvent {
                            keystroke,
                            is_held: false,
                            prefer_character_input: false,
                        }),
                        cx,
                    );
                    w.draw(cx).clear(cx);
                })
                .expect("dispatch navigation");
                host.update_in(cx, |h, w, cx| {
                    if key == "escape" {
                        assert!(h.tabs.find.row.is_none());
                        assert!(h.grid_focus.is_focused(w));
                    } else {
                        assert!(h.find_focused(w, cx));
                    }
                    assert_eq!(h.table_surface().expect("table").content, edited);
                    let grid = h.sessions.active_table_mut().expect("grid");
                    assert_eq!(grid.selected, Some((record, 2)), "{key}, shift={shift}");
                    assert_eq!(grid.cell_text(1, 2).as_deref(), Some("42"));
                })
                .expect("selection, focus and edit");
            }
            cx.update(|w, _| {
                completed.set(true);
                crate::native_pass(name);
                w.remove_window();
            })
            .expect("done");
        })
        .detach();
        view
    });
    assert!(done.get());
}

#[cfg(feature = "native-checks")]
pub(crate) fn find_source_input(name: &'static str) {
    use pell_views::presentation::{Presenter, files::Files, find::Hits};
    use std::{
        cell::Cell,
        time::{Duration, Instant},
    };

    const TEXT: &str = "ab ab\ncd cd\nef ef\n";

    fn source(host: &Host) -> &Presenter {
        let Some(Screen::Example(p)) = host.sessions.active() else {
            panic!("expected the untitled note");
        };
        p
    }

    fn dispatch(key: &'static str, window: &mut Window, cx: &mut gpui::App) {
        window.draw(cx).clear(cx);
        let stroke = gpui::Keystroke::parse(key).expect("keystroke");
        assert!(window.dispatch_keystroke(stroke, cx), "unhandled {key}");
    }

    let mut note = Presenter::untitled();
    note.replace_source(&note.source_capture().expect("empty note"), TEXT)
        .expect("insert fixture");
    note.select_source_utf16(&note.source_capture().expect("note"), 0..0)
        .expect("initial caret");
    let sessions = WindowSessions::new(Screen::Example(note));
    let title = "Find in Source";
    let done = Rc::new(Cell::new(false));
    let completed = done.clone();
    pell_platform::run(title, move |window, cx| {
        let view =
            crate::build_host(title, sessions, Some((Files::native(&[]), None)), None)(window, cx);
        let executor = cx.background_executor().clone();
        cx.spawn_in(window, async move |host, cx| {
            let until = Instant::now() + Duration::from_secs(8);
            while !cx.update(|w, _| w.is_window_active()).expect("window") {
                assert!(Instant::now() < until, "activate");
                executor.timer(Duration::from_millis(20)).await;
            }
            let original = host
                .update_in(cx, |h, w, cx| {
                    h.focus_editor(w, cx);
                    assert_eq!(source(h).source_capture().expect("note").selected(), 0..0);
                    Target::active(&h.sessions).expect("source target")
                })
                .expect("focus Source");
            let (open, next, previous) = if cfg!(target_os = "macos") {
                ("cmd-f", "cmd-g", "cmd-shift-g")
            } else {
                ("ctrl-f", "f3", "shift-f3")
            };
            cx.update(|w, cx| dispatch(open, w, cx)).expect("open Find");
            for (key, query, selected) in [
                ("a", "a", 0..1),
                ("b", "ab", 0..2),
                ("enter", "ab", 3..5),
                (next, "ab", 0..2),
                (previous, "ab", 3..5),
                ("shift-enter", "ab", 0..2),
                ("enter", "ab", 3..5),
            ] {
                cx.update(|w, cx| dispatch(key, w, cx)).expect("Find key");
                while !host
                    .read_with(cx, |h, _| {
                        h.tabs
                            .find
                            .current(&h.sessions)
                            .is_some_and(|(find, _)| find.query() == query)
                    })
                    .expect("validated results")
                {
                    assert!(Instant::now() < until, "waiting for {query}");
                    executor.timer(Duration::from_millis(20)).await;
                }
                host.update_in(cx, |h, w, cx| {
                    assert!(h.find_focused(w, cx));
                    assert!(Target::active(&h.sessions) == Some(original));
                    let (_, reply) = h.tabs.find.current(&h.sessions).expect("live hits");
                    let Hits::Text(ranges) = reply.hits() else {
                        panic!("expected text hits");
                    };
                    assert_eq!(ranges.as_slice(), &[0..query.len(), 3..3 + query.len()]);
                    let input = source(h).source_input().expect("Source");
                    assert_eq!(input.text, TEXT);
                    assert_eq!(input.selected(), selected, "after {key}");
                })
                .expect("selection");
            }
            cx.update(|w, cx| {
                dispatch("escape", w, cx);
                w.draw(cx).clear(cx);
            })
            .expect("close Find");
            host.update_in(cx, |h, w, _| {
                assert!(h.tabs.find.row.is_none());
                assert!(h.editor.active(w) && h.editor.handler_id().is_some());
                assert!(Target::active(&h.sessions) == Some(original));
                assert_eq!(source(h).source_capture().expect("Source").selected(), 3..5);
            })
            .expect("restore Source");
            cx.update(|w, cx| dispatch("x", w, cx))
                .expect("replace match");
            host.update_in(cx, |h, w, _| {
                let input = source(h).source_input().expect("edited Source");
                assert_eq!(input.text, "ab x\ncd cd\nef ef\n");
                assert_eq!(input.selected(), 4..4);
                let edited = Target::active(&h.sessions).expect("edited target");
                assert_eq!(edited.surface.open, original.surface.open);
                assert_ne!(edited.surface.content, original.surface.content);
                completed.set(true);
                crate::native_pass(name);
                w.remove_window();
            })
            .expect("selected edit");
        })
        .detach();
        view
    });
    assert!(done.get());
}
