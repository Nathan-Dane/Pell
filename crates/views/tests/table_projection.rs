use pell_actions::{OpenId, Rejection, files::Fixture};
use pell_format_core::Format;
use pell_format_tabular::Delimited;
use pell_views::{
    presentation::{
        Content, Presenter, TableEdit,
        files::{CheckedFiles, Files, Opened, ReadOnlyReason},
    },
    surface::{
        Builtin, ContentKey, Display,
        table::{Accepted, CellKind, Direction, MAX_CELLS, Order, Position, TableError},
    },
    window::{Screen, WindowSessions},
};
use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
};

const CSV: Delimited = Delimited {
    format: Format {
        id: "csv",
        extensions: &["csv"],
    },
    delimiter: b',',
    quote: Some(b'"'),
    alternates: b";",
};
const LEDGER: Delimited = Delimited {
    format: Format {
        id: "ledger",
        extensions: &["ledger"],
    },
    ..CSV
};
const TYPES: &[Builtin] = &[
    Builtin::Delimited(&CSV),
    Builtin::Delimited(&Delimited {
        format: Format {
            id: "tsv",
            extensions: &["tsv"],
        },
        delimiter: b'\t',
        quote: Some(b'"'),
        alternates: b"",
    }),
    Builtin::Delimited(&LEDGER),
];

const TEXT: &str = concat!(
    "\u{feff}Item,Group,Note\r\n",
    "A10,keep,\"港,\"\"east\"\"\r\n船\"\n",
    "A1,omit,hidden\r\n",
    "A2,keep\r\n",
    "A3,keep,\"\"\n",
);

struct File(PathBuf);
impl File {
    fn new(name: &str, text: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temporary directory")
            .join(format!("pell-projection-{}-{name}", std::process::id()));
        let mut file = fs::File::create_new(&path).expect("fresh fixture");
        file.write_all(text.as_bytes()).expect("write fixture");
        Self(path)
    }

    fn editor(&self) -> Presenter {
        let Opened::Editable(p) = Files::native(TYPES).open(self.0.clone()).expect("open") else {
            panic!("editable table")
        };
        p
    }
}
impl Drop for File {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn order() -> Order {
    Order {
        sort: Some((0, Direction::Ascending)),
        filter: Some((1, "keep".into())),
    }
}

#[test]
fn shared_punctuation_keeps_registration_and_file_coordinates() {
    for (name, descriptor) in [("rows.csv", &CSV), ("rows.LEDGER", &LEDGER)] {
        let file = File::new(name, TEXT);
        let mut p = file.editor();
        let shown = p.shown().expect("recognized");
        assert_eq!(shown.recognized, Some(Builtin::Delimited(descriptor)));
        assert_eq!(shown.display, Display::Table);
        let id = OpenId::new();
        let mut grid = p.table_mut(id).expect("table");
        grid.set_header(true);
        grid.set_selected(Some((1, 2)));
        let index = grid.index_key();
        let original = grid
            .visible(grid.surface_key(), 0..5, 2..3)
            .expect("file order");
        let reply = grid
            .start_order(order())
            .expect("order")
            .run(|| false)
            .expect("sorted");
        grid.accept_order(reply).expect("project");
        assert_eq!(grid.index_key(), index);
        assert!(matches!(
            grid.visible(original.key, 0..1, 0..1),
            Err(TableError::Stale)
        ));
        assert_eq!(grid.selected, Some((1, 2)));
        assert_eq!(grid.display_row(2), None);
        assert_eq!(grid.display_rows(), 4);
        let key = grid.surface_key();
        let projected = grid.visible(key, 1..4, 2..3).expect("notes");
        let source = grid.width_sample(key).expect("source sample");
        assert_eq!(source.file_record(2), Some(2));
        assert_eq!(source.cell(2, 2).expect("filtered out").value, "hidden");
        for (row, record) in [(1, 3), (2, 4), (3, 1)] {
            assert_eq!(projected.file_record(row), Some(record));
            assert_eq!(grid.display_row(record), Some(row));
            let cell = projected.cell(row, 2).expect("note");
            assert_eq!(Some(cell), original.cell(record, 2));
            assert_eq!(Some(cell), source.cell(record, 2));
            assert_eq!(
                cell.range,
                grid.index().field_range(record, 2).expect("raw range")
            );
        }
        let missing = projected.cell(1, 2).expect("missing");
        assert_eq!((missing.kind, &missing.range), (CellKind::Missing, &None));
        let empty = projected.cell(2, 2).expect("quoted empty");
        assert_eq!(empty.kind, CellKind::Empty);
        let multiline = projected.cell(3, 2).expect("multiline");
        assert_eq!(multiline.kind, CellKind::Multiline);
        assert_eq!(multiline.value, "港,\"east\"\r\n船");
        assert_eq!(multiline.preview(), "港,\"east\"");
        for (cell, raw) in [(empty, "\"\""), (multiline, "\"港,\"\"east\"\"\r\n船\"")] {
            let range = cell.range.as_ref().expect("absolute bytes");
            assert_eq!(&TEXT[range.start as usize..range.end as usize], raw);
        }
        assert_eq!(p.draft().expect("unchanged").text(), TEXT);
        assert!(!p.file_identity().expect("file").modified);
        assert!(p.present().undo.activation.is_none());
        assert_eq!(fs::read(&file.0).expect("disk"), TEXT.as_bytes());
    }
}

#[test]
fn bounded_reader_has_its_own_viewport_and_inspection_cannot_commit() {
    let text = format!("{TEXT}{}", "A4,omit,more\n".repeat(MAX_CELLS));
    let file = File::new("reader.ledger", &text);
    let mut p = file.editor();
    let id = OpenId::new();
    let mut grid = p.table_mut(id).expect("table");
    grid.set_selected(Some((1, 2)));
    let position = Position {
        record: 1,
        offset: 2.5,
        x: 21.,
    };
    grid.set_position(position);
    let generation = grid.selection_generation();
    let key = grid.surface_key();
    assert!(matches!(key.content, ContentKey::Session(_)));

    // A second consumer only borrows the live grid and retains owned windows.
    let reader = p.table(id).expect("same revision");
    let batch = reader
        .visible(key, 0..usize::MAX, 0..usize::MAX)
        .expect("bounded");
    assert_eq!(batch.cells.len(), MAX_CELLS);
    assert_eq!(batch.records, 0..MAX_CELLS);
    assert_eq!(batch.columns, 0..1);
    let tail = reader
        .visible(key, MAX_CELLS..usize::MAX, 2..3)
        .expect("another viewport");
    assert_eq!(tail.cells.len(), 5);
    assert_eq!(tail.file_record(MAX_CELLS - 1), None);
    assert_eq!(tail.cell(MAX_CELLS, 2).expect("tail").value, "more");
    assert_eq!(tail.key, batch.key);

    // Deny only the write probe. Recognition, indexing and admission stay native.
    let mut files = Files::native(TYPES);
    files.checked = CheckedFiles::Fixture(Fixture {
        probe: |_| Err(io::ErrorKind::PermissionDenied.into()),
        same_destination: |_, _| unreachable!(),
        same_object: |_, _| unreachable!(),
        create: |_, _| unreachable!(),
        replace: |_, _, _| unreachable!(),
    });
    let Opened::ReadOnly(inspection) = files.open(file.0.clone()).expect("inspect") else {
        panic!("write probe denied")
    };
    assert_eq!(
        inspection.access_reason(),
        Some(ReadOnlyReason::NotWritable)
    );
    let shown = inspection.shown().expect("inspection");
    assert_eq!(shown.recognized, Some(Builtin::Delimited(&LEDGER)));
    assert_eq!(shown.offered, &[Display::Table]);
    let mut window = WindowSessions::new(Screen::Inspection(inspection));
    let mut other = window.active_table_mut().expect("inspection table");
    other.set_selected(Some((3, 0)));
    let frame = other.surface_key();
    assert!(matches!(frame.content, ContentKey::File(_)));
    assert!(matches!(
        other.visible(key, 0..1, 0..1),
        Err(TableError::Stale)
    ));
    assert!(matches!(
        window.start_table_edit(frame, TableEdit::Replace("bad".into())),
        Err(Rejection::Unavailable)
    ));
    assert!(matches!(
        window.capture_table_move(frame),
        Err(Rejection::Unavailable)
    ));
    assert!(!window.active().expect("inspection").dirty());
    let live = p.table(id).expect("editor");
    assert_eq!(live.selected, Some((1, 2)));
    assert_eq!(live.position, position);
    assert_eq!(live.selection_generation(), generation);
    assert_eq!(live.surface_key(), key);
    assert_eq!(p.draft().expect("unchanged").text(), text);
    assert!(!p.file_identity().expect("file").modified);
    assert!(p.present().undo.activation.is_none());
    assert_eq!(fs::read(&file.0).expect("disk"), text.as_bytes());
}

fn editor(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("editor")
    };
    p
}

fn rebuild(window: &mut WindowSessions) {
    let work = window.table_work().expect("capture").expect("rebuild");
    assert_eq!(window.deliver_table(work.execute()), Accepted::Visible);
}

#[test]
fn undo_and_rebinding_retire_windows_and_pending_projection_replies() {
    let file = File::new("history.ledger", TEXT);
    let mut window = WindowSessions::new(Screen::Example(file.editor()));
    let mut grid = window.active_table_mut().expect("table");
    grid.set_selected(Some((1, 0)));
    let initial = grid.surface_key();
    let edit = window
        .start_table_edit(initial, TableEdit::Replace("A99".into()))
        .expect("edit");
    assert_eq!(
        window.deliver_table_move(edit.run(|| false).expect("plan")),
        Ok(true)
    );
    rebuild(&mut window);
    let mut grid = window.active_table_mut().expect("edited");
    let edited = grid
        .visible(grid.surface_key(), 1..2, 0..1)
        .expect("edited window");
    assert_eq!(edited.cell(1, 0).expect("edited item").value, "A99");
    let late = grid
        .start_order(order())
        .expect("order")
        .run(|| false)
        .expect("reply");
    let p = editor(&mut window);
    p.activate(p.present().undo.activation.expect("undo"));
    rebuild(&mut window);
    assert_eq!(window.deliver_order(late), Accepted::Dropped);
    let mut grid = window.active_table_mut().expect("restored");
    let restored = grid.surface_key();
    assert_ne!(restored.content, initial.content);
    assert_ne!(restored.content, edited.key.content);
    for stale in [initial, edited.key] {
        assert!(matches!(
            grid.visible(stale, 1..2, 0..1),
            Err(TableError::Stale)
        ));
    }
    assert!(grid.order().is_none());
    let late = grid
        .start_order(order())
        .expect("order")
        .run(|| false)
        .expect("reply");
    let p = editor(&mut window);
    for display in [Display::Text, Display::Table] {
        let destination = p.present().view_destination().expect("other view");
        p.activate(destination.activation.expect("switch"));
        assert_eq!(p.shown().expect("bound").display, display);
    }
    assert_eq!(window.deliver_order(late), Accepted::Dropped);
    let grid = window.active_table_mut().expect("rebound");
    assert_eq!(grid.surface_key().content, restored.content);
    assert!(matches!(
        grid.visible(restored, 0..1, 0..1),
        Err(TableError::Stale)
    ));
    assert!(grid.order().is_none());
    let p = editor(&mut window);
    assert_eq!(p.draft().expect("restored").text(), TEXT);
    assert!(!p.file_identity().expect("file").modified);
    assert!(p.present().undo.activation.is_none());
    let Content::Source { redo, .. } = p.present().content else {
        panic!("document history")
    };
    p.activate(redo.activation.expect("redo survived stale deliveries"));
    rebuild(&mut window);
    let p = editor(&mut window);
    assert_eq!(
        p.draft().expect("redone").text(),
        TEXT.replace("A10", "A99")
    );
    assert!(p.file_identity().expect("file").modified);
    assert_eq!(fs::read(&file.0).expect("unsaved"), TEXT.as_bytes());
}
