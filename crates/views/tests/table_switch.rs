use pell_actions::{OpenId, Rejection};
use pell_format_core::Format;
use pell_format_tabular::Delimited;
use pell_views::{
    presentation::{
        Affinity, Anchor, Content, Intent, Presenter, Selection,
        files::{Files, Opened},
    },
    surface::{
        Builtin, Display,
        table::{Direction, Order, Position},
    },
};

const TEXT: &str = "\u{feff}a,b,c\r\n\"港,\"\"x\"\"\r\n船\",,3\r\nx,y\r\n";
const TYPES: &[Builtin] = &[
    Builtin::Delimited(&Delimited {
        format: Format {
            id: "csv",
            extensions: &["csv"],
        },
        delimiter: b',',
        quote: Some(b'"'),
        alternates: b";",
    }),
    Builtin::Delimited(&Delimited {
        format: Format {
            id: "tsv",
            extensions: &["tsv"],
        },
        delimiter: b'\t',
        quote: Some(b'"'),
        alternates: b"",
    }),
];

fn open(name: &str) -> (Presenter, OpenId) {
    open_text(name, "csv", TEXT)
}

fn open_text(name: &str, extension: &str, text: &str) -> (Presenter, OpenId) {
    let path = std::env::temp_dir()
        .canonicalize()
        .expect("folder")
        .join(format!(
            "pell-switch-{name}-{}.{extension}",
            std::process::id()
        ));
    std::fs::write(&path, text).expect("fixture");
    let opened = Files::native(TYPES).open(path.clone()).expect("read");
    std::fs::remove_file(path).expect("cleanup");
    let Opened::Editable(p) = opened else {
        panic!("editor")
    };
    (p, OpenId::new())
}

fn switch(p: &mut Presenter) -> Intent {
    let action = p
        .present()
        .view_destination()
        .expect("destination")
        .activation
        .expect("enabled");
    assert!(p.accepts_document_intent(action));
    p.activate(action);
    assert!(!p.accepts_document_intent(action));
    action
}

fn caret(p: &mut Presenter, byte: usize) {
    let target = p.source_capture().expect("source");
    p.select_source(
        &target,
        Selection::caret(Anchor {
            byte,
            affinity: Affinity::After,
        }),
    )
    .expect("select");
}

#[test]
fn raw_field_selection_and_scroll_survive_a_round_trip() {
    let (mut p, id) = open("quoted");
    let mut grid = p.table_mut(id).expect("table");
    let key = grid.surface_key();
    let position = Position {
        record: 1,
        offset: 3.5,
        x: 49.0,
    };
    grid.set_position(position);
    grid.set_selected(Some((1, 0)));
    let raw = "\"港,\"\"x\"\"\r\n船\"";
    let range = 7..7 + raw.len();
    assert_eq!(
        grid.index().field_range(1, 0),
        Ok(Some(10..10 + raw.len() as u64))
    );
    let source = switch(&mut p);
    assert_eq!(p.shown().expect("shown").display, Display::Text);
    assert!(p.table(id).is_none());
    let old = p.source_input().expect("input");
    assert_eq!(old.selected(), range);
    assert_eq!(&old.text[range], raw);
    assert_eq!(old.viewport.reading.byte, 7);
    let table = switch(&mut p);
    let mut grid = p.table_mut(id).expect("table");
    assert!(!grid.take_reveal());
    assert_eq!(grid.selected, Some((1, 0)));
    assert_eq!(grid.position, position);
    assert_eq!(grid.surface_key().content, key.content);
    assert_ne!(grid.surface_key(), key);
    assert!(!p.accepts_document_intent(source));
    switch(&mut p);
    assert_eq!(p.replace_source(&old, "bad"), Err(Rejection::Stale));
    let input = p.source_capture().expect("current");
    p.mark_source(&input, None, "draft", None).expect("mark");
    p.activate(table);
    assert!(p.source_capture().expect("mark remains").is_marked());
    switch(&mut p);
    switch(&mut p);
    assert_eq!(
        p.source_capture().expect("restored").selected(),
        old.selected()
    );
    assert_eq!(p.draft().expect("draft").text(), TEXT);
    assert!(!p.file_identity().expect("file").modified);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn caret_boundaries_empty_and_absent_cells_keep_distinct_meanings() {
    let (mut p, id) = open("caret");
    p.table_mut(id).expect("table").set_selected(Some((1, 1)));
    switch(&mut p);
    let body = TEXT.trim_start_matches('\u{feff}');
    let empty = body.find(",,").expect("empty") + 1;
    assert_eq!(p.source_capture().expect("empty").selected(), empty..empty);
    for (offset, cell, decoded) in [
        (0, (0, 0), 0),
        (1, (0, 0), 1),
        (2, (0, 1), 0),
        (5, (0, 2), 1),
        (6, (0, 2), 1),
        (7, (1, 0), 0),
        (8, (1, 0), 0),
        (11, (1, 0), 3),
        (12, (1, 0), 4),
        (13, (1, 0), 4),
        (14, (1, 0), 5),
        (17, (1, 0), 7),
        (body.find("船").expect("quoted"), (1, 0), 9),
        (empty - 2, (1, 0), 12),
        (empty - 1, (1, 0), 12),
        (empty, (1, 1), 0),
        (empty + 1, (1, 2), 0),
        (body.len(), (2, 1), 1),
    ] {
        caret(&mut p, offset);
        switch(&mut p);
        let mut grid = p.table_mut(id).expect("mapped");
        assert!(grid.take_reveal());
        assert!(!grid.take_reveal());
        assert_eq!(
            p.table(id).expect("table").selected,
            Some(cell),
            "offset {offset}"
        );
        assert_eq!(
            p.table(id).expect("table").decoded_offset,
            Some(decoded),
            "offset {offset}"
        );
        switch(&mut p);
        assert_eq!(
            p.source_capture().expect("caret").selected(),
            offset..offset
        );
    }
    switch(&mut p);
    let mut grid = p.table_mut(id).expect("table");
    assert!(grid.take_reveal());
    assert!(!grid.take_reveal());
    grid.set_selected(Some((2, 2)));
    assert_eq!(grid.decoded_offset, None);
    assert_eq!(grid.index().field_range(2, 2), Ok(None));
    switch(&mut p);
    assert!(p.source_capture().expect("no range").selected().is_empty());
    switch(&mut p);
    assert_eq!(p.table(id).expect("missing").selected, Some((2, 2)));
    assert_eq!(p.draft().expect("draft").text(), TEXT);
}

#[test]
fn a_backwards_selection_without_a_cell_reveals_the_new_field_in_sorted_order() {
    let (mut p, id) = open("backwards");
    let mut grid = p.table_mut(id).expect("table");
    let order = grid
        .start_order(Order {
            sort: Some((0, Direction::Descending)),
            filter: None,
        })
        .expect("sort")
        .run(|| false)
        .expect("sorted");
    grid.accept_order(order).expect("current");
    grid.set_selected(None);
    switch(&mut p);
    let input = p.source_capture().expect("source");
    let head = input.selection().head;
    assert_eq!(head.byte, 0);
    p.select_source(
        &input,
        Selection {
            anchor: Anchor { byte: 1, ..head },
            head,
        },
    )
    .expect("select first field");
    switch(&mut p);
    let grid = p.table(id).expect("table");
    assert_eq!(grid.selected, Some((0, 0)));
    assert_eq!(grid.position.record, 2);
    assert_eq!(grid.file_record(2), Some(0));
    assert!(grid.order().is_some());
}

#[test]
fn returning_follows_display_order_and_clears_only_a_hiding_projection() {
    let (mut p, id) = open("projection");
    let mut grid = p.table_mut(id).expect("table");
    grid.set_header(true);
    let order = grid
        .start_order(Order {
            sort: Some((0, Direction::Ascending)),
            filter: Some((2, "3".into())),
        })
        .expect("order")
        .run(|| false)
        .expect("reply");
    grid.accept_order(order).expect("current");
    grid.set_selected(Some((1, 0)));
    switch(&mut p);
    caret(&mut p, 2);
    switch(&mut p);
    let grid = p.table(id).expect("header");
    assert!(grid.order().is_some());
    assert_eq!(grid.selected, Some((0, 1)));
    switch(&mut p);
    caret(&mut p, TEXT.trim_start_matches('\u{feff}').len() - 3);
    switch(&mut p);
    let grid = p.table(id).expect("revealed");
    assert!(grid.header() && grid.order().is_none());
    assert_eq!(grid.selected, Some((2, 1)));
    assert_eq!(grid.position.record, 2);
    let view = p.present();
    assert!(!view.status_is_refusal);
    let Content::Source { status, .. } = view.content else {
        panic!("surface")
    };
    assert_eq!(
        status,
        Some("Sort and filter cleared to reveal the selected record")
    );
    assert!(!p.file_identity().expect("clean").modified);
    let mut grid = p.table_mut(id).expect("table");
    let order = grid
        .start_order(Order {
            sort: Some((0, Direction::Ascending)),
            filter: None,
        })
        .expect("order")
        .run(|| false)
        .expect("reply");
    grid.accept_order(order).expect("current");
    assert!(matches!(
        p.present().content,
        Content::Source { status: None, .. }
    ));
}

#[test]
fn tsv_switch_preserves_a_quoted_tab_and_follows_the_next_record() {
    let text = "\u{feff}a\t\"b\tc\"\r\nd\te\r\n";
    let (mut p, id) = open_text("tabs", "tsv", text);
    p.table_mut(id).expect("table").set_selected(Some((0, 1)));
    switch(&mut p);
    let input = p.source_input().expect("source");
    assert_eq!(&input.text[input.selected()], "\"b\tc\"");
    caret(&mut p, input.text.find('e').expect("last field"));
    switch(&mut p);
    let grid = p.table(id).expect("table");
    assert_eq!(grid.selected, Some((1, 1)));
    assert_eq!(grid.decoded_offset, Some(0));
    assert_eq!(p.draft().expect("draft").text(), text);
}
