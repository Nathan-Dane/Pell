use pell_actions::{
    Edit, OpenId, Rejection, Snapshot,
    command::{Access, DocumentText, FIND_SEARCH, FIND_STEP, Hits, SearchResult},
};
use pell_mcp::{Client, Grant, Refusal, commands, find::Search};
use pell_views::{
    presentation::{
        Content, Direction, Presenter,
        find::{Case, Find, Hit, Position, Step},
        gallery_table::small_session,
    },
    surface::{
        ContentKey,
        table::{Accepted, Order},
    },
    window::{
        HostInput, Screen, WindowSessions,
        find::{Delivery, Work},
    },
};

fn note() -> Screen {
    let mut p = Presenter::untitled();
    p.replace_source(&p.source_capture().expect("source"), "ø ab ab")
        .expect("type");
    Screen::Example(p)
}

fn presenter(w: &WindowSessions, id: OpenId) -> &Presenter {
    let Some((_, Screen::Example(p))) = w.items().find(|(open, _)| *open == id) else {
        panic!("editor")
    };
    p
}

fn history(p: &Presenter) -> (bool, bool, bool) {
    let view = p.present();
    let Content::Source { redo, .. } = view.content else {
        panic!("source")
    };
    (
        view.identity.expect("identity").modified,
        view.undo.activation.is_some(),
        redo.activation.is_some(),
    )
}

fn source_state(p: &Presenter) -> (std::ops::Range<usize>, (bool, bool, bool)) {
    (p.source_capture().expect("source").selected(), history(p))
}

fn grant(w: &mut WindowSessions, id: OpenId, access: Access) -> Grant {
    Grant::new(&w.document_port(id, HostInput::Idle), access).expect("grant")
}

fn read(w: &mut WindowSessions, id: OpenId, grant: &Grant) -> DocumentText {
    Client::new(grant, &mut w.document_port(id, HostInput::Idle))
        .read()
        .expect("read")
}

fn search(
    w: &mut WindowSessions,
    id: OpenId,
    grant: &Grant,
    expected: Snapshot,
    query: &str,
    case: Case,
) -> Result<Search<Work<Find>>, Refusal> {
    Client::new(grant, &mut w.document_port(id, HostInput::Idle)).find_search(expected, query, case)
}

fn run(work: Search<Work<Find>>) -> Search<Delivery<Find>> {
    std::thread::spawn(move || work.run(|| false))
        .join()
        .expect("worker")
        .expect("valid")
        .expect("complete")
}

fn deliver(
    w: &mut WindowSessions,
    id: OpenId,
    grant: &Grant,
    reply: Search<Delivery<Find>>,
) -> Result<SearchResult, Refusal> {
    Client::new(grant, &mut w.document_port(id, HostInput::Idle)).deliver_find(reply)
}

fn step(
    w: &mut WindowSessions,
    id: OpenId,
    grant: &Grant,
    reply: Search<Delivery<Find>>,
    from: Position,
    direction: Direction,
    wrap: bool,
) -> Result<Option<Step>, Refusal> {
    Client::new(grant, &mut w.document_port(id, HostInput::Held))
        .find_step(reply, &from, direction, wrap)
}

#[test]
fn step_uses_utf8_selection_boundaries_without_moving_the_background_tab() {
    use Direction::{Next, Previous};
    assert!(
        commands()
            .windows(2)
            .any(|pair| pair == [FIND_SEARCH, FIND_STEP])
    );
    assert_eq!(FIND_STEP.access, &[Access::Read]);
    let mut w = WindowSessions::new(note());
    let front = w.active_id().expect("front");
    let id = w.add_background(note());
    let reader = grant(&mut w, id, Access::Read);
    let before = read(&mut w, id, &reader);
    let state = |w: &WindowSessions| [front, id].map(|open| source_state(presenter(w, open)));
    let original = state(&w);
    let mut lookup = |query, from, direction, wrap| {
        let work =
            search(&mut w, id, &reader, before.snapshot, query, Case::Exact).expect("capture");
        step(&mut w, id, &reader, run(work), from, direction, wrap)
    };
    for (range, direction, wrap, expected) in [
        (3..5, Next, false, Some((6..8, 1, false))),
        (6..8, Previous, false, Some((3..5, 0, false))),
        (6..8, Next, false, None),
        (3..5, Previous, false, None),
        (6..8, Next, true, Some((3..5, 0, true))),
        (3..5, Previous, true, Some((6..8, 1, true))),
    ] {
        assert_eq!(
            lookup("ab", Position::Text(range), direction, wrap),
            Ok(expected.map(|(range, index, wrapped)| Step {
                hit: Hit::Text(range),
                index,
                wrapped
            }))
        );
    }
    assert_eq!(
        lookup("missing", Position::Text(0..0), Next, true),
        Ok(None)
    );
    for invalid in [
        Position::Text(1..1),
        Position::Text(0..9),
        Position::Cell(None),
    ] {
        assert_eq!(
            lookup("ab", invalid, Next, true),
            Err(Refusal::Rejected(Rejection::InvalidRange))
        );
    }
    assert_eq!(state(&w), original);
    assert_eq!(w.active_id(), Some(front));
    assert_eq!(read(&mut w, id, &reader), before);
}

#[test]
fn read_search_matches_native_source_without_moving_either_caret_or_changing_history() {
    assert!(commands().contains(&FIND_SEARCH));
    assert_eq!(FIND_SEARCH.access, &[Access::Read]);
    assert!(!commands().iter().any(|d| d.id == "find.reveal"));
    let mut w = WindowSessions::new(note());
    let front = w.active_id().expect("front");
    let id = w.add_background(note());
    let reader = grant(&mut w, id, Access::Read);
    let before = read(&mut w, id, &reader);
    let state = |w: &WindowSessions| [front, id].map(|open| source_state(presenter(w, open)));
    let original = state(&w);
    let native = w
        .find_search(
            id,
            ContentKey::Session(before.snapshot),
            "AB",
            Case::Insensitive,
        )
        .expect("capture")
        .run(|| false)
        .expect("run")
        .expect("complete");
    let native = w.deliver_find(native).expect("native");
    let work = search(
        &mut w,
        id,
        &reader,
        before.snapshot,
        "AB",
        Case::Insensitive,
    )
    .expect("authorized");
    let result = deliver(&mut w, id, &reader, run(work)).expect("live");
    assert_eq!(result.snapshot, before.snapshot);
    assert_eq!(&result.hits, native.hits());
    assert_eq!(result.hits, Hits::Text(vec![3..5, 6..8]));
    assert_eq!(result.hidden_rows, 0);
    assert_eq!(state(&w), original);
    assert_eq!(w.active_id(), Some(front));
    assert_eq!(read(&mut w, id, &reader), before);
}

#[test]
fn only_the_live_initiating_grant_can_collect_a_scan() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let other = w.add_background(note());
    let mut reader = grant(&mut w, id, Access::Read);
    let second = grant(&mut w, id, Access::Read);
    let peer = grant(&mut w, other, Access::Read);
    let snapshot = read(&mut w, id, &reader).snapshot;
    let foreign = read(&mut w, other, &peer).snapshot;
    assert!(matches!(
        search(&mut w, id, &reader, foreign, "ab", Case::Exact),
        Err(Refusal::Rejected(Rejection::Stale))
    ));
    assert!(matches!(
        search(&mut w, other, &reader, snapshot, "ab", Case::Exact),
        Err(Refusal::Denied)
    ));
    assert!(matches!(
        search(&mut w, id, &reader, snapshot, "a\nb", Case::Exact),
        Err(Refusal::Rejected(Rejection::RawControl))
    ));
    let capture = |w: &mut WindowSessions| {
        search(w, id, &reader, snapshot, "ab", Case::Exact).expect("capture")
    };
    let wrong = run(capture(&mut w));
    assert_eq!(deliver(&mut w, id, &second, wrong), Err(Refusal::Denied));
    let cancelled = capture(&mut w);
    assert!(cancelled.run(|| true).expect("cancel").is_none());
    let pending = capture(&mut w);
    reader.revoke();
    assert_eq!(
        deliver(&mut w, id, &reader, run(pending)),
        Err(Refusal::Denied)
    );
    assert!(matches!(
        search(&mut w, id, &reader, foreign, "a\nb", Case::Exact),
        Err(Refusal::Denied)
    ));
}

#[test]
fn undo_and_tab_replacement_retire_pending_results() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let editor = grant(&mut w, id, Access::Edit);
    let before = read(&mut w, id, &editor);
    let work = search(&mut w, id, &editor, before.snapshot, "ab", Case::Exact)
        .expect("edit includes read");
    let late =
        run(search(&mut w, id, &editor, before.snapshot, "ab", Case::Exact).expect("capture"));
    {
        let mut port = w.document_port(id, HostInput::Idle);
        let mut client = Client::new(&editor, &mut port);
        let changed = client
            .invoke(
                before.snapshot,
                Edit::Replace {
                    range: 0..0,
                    value: "!",
                },
            )
            .expect("insert");
        client.invoke(changed.snapshot(), Edit::Undo).expect("undo");
    }
    let restored = read(&mut w, id, &editor);
    assert_eq!(before.text, restored.text);
    assert_ne!(before.snapshot, restored.snapshot);
    let history_before = history(presenter(&w, id));
    assert_eq!(
        step(
            &mut w,
            id,
            &editor,
            late,
            Position::Text(1..1),
            Direction::Next,
            false
        ),
        Err(Refusal::Rejected(Rejection::Stale))
    );
    assert_eq!(
        deliver(&mut w, id, &editor, run(work)),
        Err(Refusal::Rejected(Rejection::Stale))
    );
    assert_eq!(history(presenter(&w, id)), history_before);
    let old = search(&mut w, id, &editor, restored.snapshot, "ab", Case::Exact).expect("fresh");
    let wrong = search(&mut w, id, &editor, restored.snapshot, "ab", Case::Exact).expect("fresh");
    let replacement = w.replace_active(note());
    assert_eq!(
        deliver(&mut w, replacement, &editor, run(wrong)),
        Err(Refusal::Denied)
    );
    assert_eq!(
        deliver(&mut w, id, &editor, run(old)),
        Err(Refusal::Rejected(Rejection::Stale))
    );
    assert_eq!(w.active_id(), Some(replacement));
}

#[test]
fn step_checks_the_initiating_grant_before_a_missing_tab_or_invalid_position() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let editor = grant(&mut w, id, Access::Edit);
    let snapshot = read(&mut w, id, &editor).snapshot;
    let mut reader = grant(&mut w, id, Access::Read);
    let pending = |w: &mut WindowSessions| {
        run(search(w, id, &reader, snapshot, "ab", Case::Exact).expect("fresh"))
    };
    let foreign = pending(&mut w);
    let removed = pending(&mut w);
    let revoked = pending(&mut w);
    let replacement = w.replace_active(note());
    let lookup = |w: &mut WindowSessions, grant: &Grant, reply| {
        step(
            w,
            id,
            grant,
            reply,
            Position::Text(1..1),
            Direction::Next,
            false,
        )
    };
    assert_eq!(lookup(&mut w, &editor, foreign), Err(Refusal::Denied));
    assert_eq!(
        lookup(&mut w, &reader, removed),
        Err(Refusal::Rejected(Rejection::Stale))
    );
    reader.revoke();
    assert_eq!(lookup(&mut w, &reader, revoked), Err(Refusal::Denied));
    assert_eq!(w.active_id(), Some(replacement));
}

#[test]
fn a_new_filter_retires_the_scan_at_the_same_revision_and_hides_nonmatches() {
    let mut w = small_session();
    let id = w.active_id().expect("table");
    let reader = grant(&mut w, id, Access::Read);
    let before = read(&mut w, id, &reader);
    let original = history(presenter(&w, id));
    let filter = w
        .active_table_mut()
        .expect("grid")
        .start_order(Order {
            sort: None,
            filter: Some((0, "Mint".into())),
        })
        .expect("order");
    let front = w.add(note());
    let late =
        run(search(&mut w, id, &reader, before.snapshot, "Clay", Case::Exact).expect("capture"));
    let scan = |w: &mut WindowSessions| {
        run(search(w, id, &reader, before.snapshot, "Stone", Case::Exact).expect("capture"))
    };
    let pending = scan(&mut w);
    assert_eq!(
        w.deliver_order(filter.run(|| false).expect("filter")),
        Accepted::Hidden
    );
    assert_eq!(
        deliver(&mut w, id, &reader, late),
        Err(Refusal::Rejected(Rejection::Stale))
    );
    let grid = presenter(&w, id).table(id).expect("table");
    let selected = grid.selected;
    let hidden = grid.index().records() - 1;
    let next = |w: &mut WindowSessions, reply, column| {
        step(
            w,
            id,
            &reader,
            reply,
            Position::Cell(Some((0, column))),
            Direction::Next,
            false,
        )
    };
    assert_eq!(
        next(&mut w, pending, 0),
        Err(Refusal::Rejected(Rejection::Stale))
    );
    let first = scan(&mut w);
    assert_eq!(
        next(&mut w, first, 0),
        Ok(Some(Step {
            hit: Hit::Cell(2, 1),
            index: 0,
            wrapped: false
        }))
    );
    let current = scan(&mut w);
    assert_eq!(next(&mut w, current, 1), Ok(None));
    for (query, cells) in [("Stone", vec![(2, 1)]), ("Clay", vec![])] {
        let work =
            search(&mut w, id, &reader, before.snapshot, query, Case::Exact).expect("capture");
        let result = deliver(&mut w, id, &reader, run(work)).expect("filtered");
        assert_eq!(
            result,
            SearchResult {
                snapshot: before.snapshot,
                hits: Hits::Cells(cells),
                hidden_rows: hidden
            }
        );
    }
    assert_eq!(
        presenter(&w, id).table(id).expect("table").selected,
        selected
    );
    assert_eq!(history(presenter(&w, id)), original);
    assert_eq!(w.active_id(), Some(front));
    assert_eq!(read(&mut w, id, &reader), before);
}
