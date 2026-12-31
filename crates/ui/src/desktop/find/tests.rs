use super::*;
use pell_views::{
    CloseStep,
    operations::CloseScope,
    presentation::{Presenter, find::Hit, gallery_table::small_session},
};

fn note() -> Screen {
    let mut p = Presenter::untitled();
    p.replace_source(&p.source_capture().expect("source"), "ab ab")
        .expect("insert");
    Screen::Example(p)
}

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
