use pell_actions::{
    EDITABLE_LIMIT, Edit, OpenId, Rejection, Session, Snapshot,
    command::{DocumentPort, DocumentText},
};
use pell_format_core::Format;
use pell_format_tabular::Delimited;
use pell_views::{
    CloseStep, SAMPLE,
    commands::{Command, Pending, offers},
    operations::{ClosePoll, CloseScope, FileCompletion, FileLifecycle, OpenResult},
    presentation::{
        Content, Inspection, Presenter, ReadError, SourcePage, SourceSpan, files::Files,
    },
    surface::{
        Builtin,
        table::{Accepted, Direction, Order},
    },
    tool::Tool,
    window::{HostInput, Screen, WindowSessions},
};
use std::{collections::HashSet, fs, io::Write, path::PathBuf};

const TYPES: &[Builtin] = &[Builtin::Delimited(&Delimited {
    format: Format {
        id: "csv",
        extensions: &["csv"],
    },
    delimiter: b',',
    quote: Some(b'"'),
    alternates: b";",
})];
const TEXT: &str = "\u{feff}Name,Group\r\nZ,keep\n港,omit\r\nA,keep\n";

struct File(PathBuf);
impl File {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("folder")
            .join(format!("pell-commands-{}-{name}", std::process::id()));
        fs::File::create_new(&path)
            .expect("fixture")
            .write_all(TEXT.as_bytes())
            .expect("write");
        Self(path)
    }

    fn window(&self) -> WindowSessions {
        WindowSessions::new(
            Files::native(TYPES)
                .open(self.0.clone())
                .expect("open")
                .into(),
        )
    }
}
impl Drop for File {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn begin_close(w: &mut WindowSessions, scope: CloseScope) {
    let now = std::time::Instant::now();
    let check = w.begin_close_check(scope, now).expect("close");
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
}

fn note() -> Screen {
    Screen::Example(Presenter::untitled())
}

fn editor(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("editor")
    };
    p
}

fn read(window: &mut WindowSessions, id: OpenId) -> DocumentText {
    window
        .document_port(id, HostInput::Idle)
        .read()
        .expect("document")
}

fn insert(value: &str) -> Edit<'_> {
    Edit::Replace { range: 0..0, value }
}

fn edit(window: &mut WindowSessions, id: OpenId, edit: Edit<'_>) -> Snapshot {
    let mut port = window.document_port(id, HostInput::Idle);
    port.edit(port.snapshot().expect("current"), edit)
        .expect("accepted")
        .snapshot()
}

fn undo(p: &mut Presenter) {
    p.activate(p.present().undo.activation.expect("undo"));
}

#[test]
fn background_edits_follow_the_caret_and_leave_focus_with_the_pending_open() {
    let file = File::new("focus.txt");
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let p = editor(&mut w);
    p.insert_source(&p.source_capture().expect("source"), None, "end")
        .expect("type");
    let front = w.add(note());
    let active = read(&mut w, front);
    let focus = editor(&mut w).source_capture().expect("front");
    assert!(w.queue_system_open(file.0.clone()));
    let work = w.start_system_open().expect("pending");
    edit(&mut w, id, insert("ø"));
    edit(&mut w, id, insert("x"));
    edit(&mut w, id, Edit::Undo);
    assert_eq!(read(&mut w, id).text, "øend");
    assert_eq!(w.active_id(), Some(front));
    assert_eq!(read(&mut w, front), active);
    assert!(
        w.stage_system_reply(work.execute(Files::native(TYPES)))
            .is_none()
    );
    assert!(matches!(
        w.next_system_result(),
        Some((_, OpenResult::Opened(_, true)))
    ));
    editor(&mut w)
        .insert_source(&focus, None, "front")
        .expect("front still current");
    assert!(w.activate(id));
    assert_eq!(
        editor(&mut w)
            .source_capture()
            .expect("caret")
            .selection()
            .head
            .byte,
        "øend".len()
    );
}

#[test]
fn native_and_port_undo_restore_exact_bytes_and_retire_queued_input() {
    let file = File::new("history.txt");
    let mut w = file.window();
    let id = w.active_id().expect("tab");
    let original = read(&mut w, id);
    assert_eq!(
        original.text,
        TEXT.strip_prefix('\u{feff}').expect("prefix")
    );
    let p = editor(&mut w);
    p.insert_source(&p.source_capture().expect("source"), None, "🌱")
        .expect("type");
    edit(&mut w, id, Edit::Undo);
    assert_eq!(editor(&mut w).draft().expect("draft").text(), TEXT);
    let queued = editor(&mut w).source_capture().expect("capture");
    edit(&mut w, id, insert("ø"));
    let p = editor(&mut w);
    assert_eq!(
        p.insert_source(&queued, None, "late"),
        Err(Rejection::Stale)
    );
    undo(p);
    assert_eq!(p.draft().expect("draft").text(), TEXT);
    assert!(!w.active().expect("tab").dirty());
}

#[test]
fn stale_and_closed_targets_leave_redo_intact() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let other = w.add_background(note());
    let original = read(&mut w, id);
    let peer = read(&mut w, other);
    assert_eq!(
        w.document_port(id, HostInput::Idle)
            .edit(peer.snapshot, insert("x")),
        Err(Rejection::Stale)
    );
    edit(&mut w, id, insert("a"));
    edit(&mut w, id, Edit::Undo);
    let current = read(&mut w, id);
    begin_close(&mut w, CloseScope::Tab);
    for snapshot in [original.snapshot, peer.snapshot] {
        assert_eq!(
            w.document_port(id, HostInput::Idle)
                .edit(snapshot, insert("x")),
            Err(Rejection::Stale)
        );
    }
    assert_eq!(
        w.document_port(id, HostInput::Idle)
            .edit(current.snapshot, insert("x")),
        Err(Rejection::Busy)
    );
    w.cancel_close();
    assert_eq!(read(&mut w, id), current);
    assert!(editor(&mut w).present().undo.activation.is_none());
    edit(&mut w, id, Edit::Redo);
    assert_eq!(read(&mut w, id).text, "a");
    edit(&mut w, id, Edit::Undo);
    begin_close(&mut w, CloseScope::Tab);
    assert!(matches!(w.finish_close(), CloseStep::Removed(tab) if tab == id));
    {
        let mut port = w.document_port(id, HostInput::Idle);
        assert_eq!(port.snapshot(), None);
        assert_eq!(port.read(), Err(Rejection::Stale));
        assert_eq!(
            port.edit(current.snapshot, Edit::Redo),
            Err(Rejection::Stale)
        );
    }
    assert_eq!(read(&mut w, other), peer);
}

#[test]
fn composition_survives_refusal_and_commits_as_one_step() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let before = read(&mut w, id);
    let p = editor(&mut w);
    p.mark_source(&p.source_capture().expect("source"), None, "あ", None)
        .expect("mark");
    let mark = p.source_capture().expect("marked");
    assert_eq!(
        w.document_port(id, HostInput::Idle)
            .edit(before.snapshot, insert("x")),
        Err(Rejection::Busy)
    );
    assert_eq!(read(&mut w, id), before);
    let p = editor(&mut w);
    assert!(p.source_capture().expect("source").is_marked());
    p.unmark_source(&mark).expect("commit");
    assert_eq!(read(&mut w, id).text, "あ");
    edit(&mut w, id, Edit::Undo);
    assert_eq!(read(&mut w, id).text, "");
    assert!(editor(&mut w).present().undo.activation.is_none());
}

#[test]
fn held_input_allows_only_committed_reads() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let check_held = |w: &mut WindowSessions, id| {
        let before = read(w, id);
        let mut port = w.document_port(id, HostInput::Held);
        assert_eq!(
            port.edit(before.snapshot, insert("x")),
            Err(Rejection::Busy)
        );
        assert_eq!(port.read(), Ok(before));
    };
    check_held(&mut w, id);
    assert!(editor(&mut w).present().undo.activation.is_none());
    assert!(!editor(&mut w).present().status_is_refusal);

    edit(&mut w, id, insert("note"));
    edit(&mut w, id, insert("new "));
    edit(&mut w, id, Edit::Undo);
    let p = editor(&mut w);
    p.select_source_utf16(&p.source_capture().expect("source"), 1..3)
        .expect("select");
    let selected = p.source_capture().expect("selection");
    assert_eq!(
        p.insert_source(&selected, None, "\0"),
        Err(Rejection::RawControl)
    );
    let refusal = |p: &Presenter| {
        let view = p.present();
        assert!(view.status_is_refusal);
        let Content::Source { status, redo } = view.content else {
            panic!("source")
        };
        assert!(redo.activation.is_some());
        status.expect("refusal message")
    };
    let message = refusal(p);
    check_held(&mut w, id);
    let p = editor(&mut w);
    assert_eq!(
        p.source_capture().expect("source").selection(),
        selected.selection()
    );
    assert_eq!(refusal(p), message);
    edit(&mut w, id, Edit::Redo);
    assert_eq!(read(&mut w, id).text, "new note");
}

#[test]
fn window_close_protects_clean_background_tabs_until_cancel() {
    let mut w = WindowSessions::new(note());
    let front = w.active_id().expect("tab");
    edit(&mut w, front, insert("dirty"));
    let id = w.add_background(note());
    let before = read(&mut w, id);
    begin_close(&mut w, CloseScope::Window);
    assert_eq!(
        w.document_port(id, HostInput::Idle)
            .edit(before.snapshot, insert("x")),
        Err(Rejection::Busy)
    );
    assert_eq!(read(&mut w, id), before);
    assert_eq!(w.cancel_close(), Some(front));
    edit(&mut w, id, insert("x"));
    begin_close(&mut w, CloseScope::Window);
    assert!(matches!(w.finish_close(), CloseStep::Review(tab) if tab == id));
}

#[test]
fn unavailable_items_and_invalid_text_cannot_be_edited() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    let before = read(&mut w, id);
    for screen in [
        Screen::Inspection(Inspection::new(|_| Err(ReadError::Failed))),
        Screen::Example(Presenter::sample(Session::new(SAMPLE.into()))),
    ] {
        let target = w.add_background(screen);
        let mut port = w.document_port(target, HostInput::Idle);
        assert_eq!(port.snapshot(), None);
        assert_eq!(port.read(), Err(Rejection::Unavailable));
        assert_eq!(
            port.edit(before.snapshot, insert("x")),
            Err(Rejection::Unavailable)
        );
    }
    for (value, reason) in [
        ("\0", Rejection::RawControl),
        (&"a".repeat(EDITABLE_LIMIT + 1), Rejection::TooLarge),
    ] {
        assert_eq!(
            w.document_port(id, HostInput::Idle)
                .edit(before.snapshot, insert(value)),
            Err(reason)
        );
    }
    assert_eq!(read(&mut w, id), before);
    assert!(editor(&mut w).present().undo.activation.is_none());
}

#[test]
fn saves_block_table_edits_and_parked_reviews_but_allow_typing_in_text() {
    for table in [true, false] {
        let file = File::new(if table { "save.csv" } else { "save.txt" });
        let files = Files::native(TYPES);
        let mut w = file.window();
        let id = w.active_id().expect("tab");
        let before = read(&mut w, id);
        let mut flow = FileLifecycle::default();
        let job = flow.start_save(w.file_source()).expect("save");
        let work = w.start_write(&mut flow, job).expect("writer");
        let result = w
            .document_port(id, HostInput::Idle)
            .edit(before.snapshot, insert("x"));
        if table {
            assert_eq!(result, Err(Rejection::Busy));
            w.add(note());
            fs::write(&file.0, "external").expect("conflict");
            assert!(
                matches!(w.deliver_write(&mut flow, work.execute(files)), Some((tab, FileCompletion::Failed)) if tab == id)
            );
            assert!(w.holds_review(id));
            assert_eq!(
                w.document_port(id, HostInput::Idle)
                    .edit(before.snapshot, insert("x")),
                Err(Rejection::Busy)
            );
            assert_eq!(read(&mut w, id), before);
        } else {
            result.expect("edit while saving");
            assert!(
                matches!(w.deliver_write(&mut flow, work.execute(files)), Some((tab, FileCompletion::Saved)) if tab == id)
            );
            assert_eq!(fs::read(&file.0).expect("saved"), TEXT.as_bytes());
            assert!(w.active().expect("tab").dirty());
            let current = read(&mut w, id);
            assert_eq!(current.text, format!("x{}", before.text));
            editor(&mut w).request_close().expect("question");
            assert_eq!(
                w.document_port(id, HostInput::Idle)
                    .edit(current.snapshot, Edit::Undo),
                Err(Rejection::Busy)
            );
            assert_eq!(read(&mut w, id), current);
        }
    }
}

fn rebuild(w: &mut WindowSessions) {
    let reply = w.table_work().expect("capture").expect("work").execute();
    assert_eq!(w.deliver_table(reply), Accepted::Visible);
}

#[test]
fn pending_close_blocks_the_port_but_preserves_native_table_authority() {
    let file = File::new("close.csv");
    let mut w = file.window();
    let id = w.active_id().expect("tab");
    let snapshot = edit(&mut w, id, insert("x"));
    rebuild(&mut w);
    let mut grid = w.active_table_mut().expect("dirty grid");
    grid.set_selected(Some((1, 0)));
    let key = grid.surface_key();
    assert!(w.capture_table_move(key).is_ok());
    editor(&mut w).request_close().expect("dirty tab");
    assert_eq!(w.table_history_authority(key), Ok(()));
    assert_eq!(w.table_edit_authority(key), Ok(()));
    assert!(matches!(
        w.capture_table_move(key),
        Err(Rejection::Unavailable)
    ));
    assert_eq!(
        w.document_port(id, HostInput::Idle)
            .edit(snapshot, Edit::Undo),
        Err(Rejection::Busy)
    );
    assert_eq!(read(&mut w, id).snapshot, snapshot);
}

#[test]
fn sorted_table_restores_order_after_background_and_native_undo() {
    let file = File::new("order.csv");
    let mut w = file.window();
    let id = w.active_id().expect("tab");
    let mut grid = w.active_table_mut().expect("table");
    grid.set_header(true);
    grid.set_selected(Some((1, 0)));
    let order = Order {
        sort: Some((0, Direction::Ascending)),
        filter: Some((1, "keep".into())),
    };
    let reply = grid
        .start_order(order.clone())
        .expect("order")
        .run(|| false)
        .expect("reply");
    grid.accept_order(reply).expect("order");
    let check = |w: &mut WindowSessions| {
        assert_eq!(editor(w).draft().expect("bytes").text(), TEXT);
        let grid = w.active_table_mut().expect("restored");
        assert_eq!(grid.order(), Some(&order));
        assert_eq!(grid.display_rows(), 3);
        assert_eq!(
            [0, 1, 2].map(|i| grid.file_record(i)),
            [Some(0), Some(3), Some(1)]
        );
        let (record, column) = grid.selected.expect("selection");
        assert!(record < grid.index().records() && column < 2);
    };
    check(&mut w);
    let late = w
        .active_table_mut()
        .expect("table")
        .start_order(Order::default())
        .expect("order")
        .run(|| false)
        .expect("late reply");
    let front = w.add(note());
    let other = read(&mut w, front);
    for change in [insert("x"), insert("y"), Edit::Undo, Edit::Undo] {
        edit(&mut w, id, change);
        assert_eq!(w.active_id(), Some(front));
    }
    assert_eq!(read(&mut w, front), other);
    assert_eq!(w.deliver_order(late), Accepted::Dropped);
    assert!(w.activate(id));
    rebuild(&mut w);
    check(&mut w);
    edit(&mut w, id, insert("z"));
    let obsolete = w.table_work().expect("capture").expect("rebuild").execute();
    edit(&mut w, id, insert("x"));
    assert_eq!(w.deliver_table(obsolete), Accepted::Dropped);
    edit(&mut w, id, Edit::Undo);
    rebuild(&mut w);
    undo(editor(&mut w));
    rebuild(&mut w);
    check(&mut w);

    let mut grid = w.active_table_mut().expect("ordered grid");
    let last = (grid.index().records() - 1, grid.index().columns() - 1);
    grid.set_selected(Some(last));
    assert_eq!(grid.selected, Some(last));
    let body = read(&mut w, id).text;
    let shortened = body.strip_suffix("A,keep\n").expect("last record");
    edit(
        &mut w,
        id,
        Edit::Replace {
            range: shortened.len()..body.len(),
            value: "",
        },
    );
    rebuild(&mut w);
    let grid = w.active_table_mut().expect("shorter grid");
    assert_eq!(grid.index().records(), last.0);
    let (row, column) = grid.selected.expect("selection after deletion");
    assert!(row < grid.index().records() && column < grid.index().columns());
    undo(editor(&mut w));
    rebuild(&mut w);
    check(&mut w);
}

#[test]
fn menu_history_uses_the_edit_definitions() {
    let mut w = WindowSessions::new(note());
    let id = w.active_id().expect("tab");
    edit(&mut w, id, insert("x"));
    edit(&mut w, id, insert("y"));
    edit(&mut w, id, Edit::Undo);
    let mut shared = HashSet::new();
    let mut native = HashSet::new();
    let mut collect = |window: &WindowSessions| {
        let screen = window.active().expect("tab");
        let open = window.active_id().expect("id");
        for (_, tool, command) in offers(screen, Pending::Nothing, open) {
            if let Some(definition) = command.definition() {
                let (expected, other_id) = match tool {
                    Tool::Undo => (Edit::Undo.definition(), "redo"),
                    Tool::Redo => (Edit::Redo.definition(), "undo"),
                    _ => panic!("unexpected shared command {tool:?}"),
                };
                assert_eq!(definition, expected);
                let Command::Control(_, intent, surface) = command else {
                    panic!("history control")
                };
                let renamed = Command::Control((other_id, 0), intent, surface);
                assert_eq!(renamed.definition(), Some(expected));
                shared.insert(tool);
            } else {
                native.insert(tool);
            }
        }
    };
    collect(&w);
    collect(&WindowSessions::new(Screen::Example(
        Presenter::source_fixture(),
    )));
    let saved = File::new("menu.txt");
    collect(&saved.window());
    let table = File::new("menu.csv");
    let mut window = table.window();
    collect(&window);
    let p = editor(&mut window);
    p.activate(
        p.present()
            .view_destination()
            .expect("source")
            .activation
            .expect("switch"),
    );
    collect(&window);

    for more in [false, true] {
        let mut reader = Inspection::new(move |index| {
            Ok(SourcePage {
                offset: index * 4096,
                editable: Some((b"", "x".into())),
                spans: vec![SourceSpan::Text("x".into())],
                more: more && index == 0,
            })
        });
        let page = reader.take_read().expect("first").execute();
        assert!(reader.deliver(page));
        let mut window = WindowSessions::new(Screen::Inspection(reader));
        collect(&window);
        if more {
            let Some(Screen::Inspection(reader)) = window.active_mut() else {
                panic!("inspection")
            };
            reader.activate(reader.present().navigation[1].activation.expect("next"));
            let page = reader.take_read().expect("second").execute();
            assert!(reader.deliver(page));
            collect(&window);
        }
    }
    assert_eq!(shared, HashSet::from([Tool::Undo, Tool::Redo]));
    assert_eq!(
        native,
        HashSet::from([
            Tool::New,
            Tool::Open,
            Tool::Recent,
            Tool::Save,
            Tool::SaveAs,
            Tool::FileDetails,
            Tool::CloseTab,
            Tool::OpenTabs,
            Tool::UnsavedTabs,
            Tool::Find,
            Tool::Outline,
            Tool::DocumentDetails,
            Tool::Settings,
            Tool::ViewSource,
            Tool::ViewTable,
            Tool::ViewNote,
            Tool::HeaderRow,
            Tool::PinColumns,
            Tool::TotalRow,
            Tool::CompactSpacing,
            Tool::SortRows,
            Tool::FilterRows,
            Tool::EditCopy,
            Tool::NextPage,
            Tool::PreviousPage,
        ])
    );
}
