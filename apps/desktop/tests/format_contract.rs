use pell_actions::{OpenId, Rejection, files::Fixture};
use pell_views::{
    operations::{FileCompletion, FileLifecycle},
    presentation::{
        Content, Presenter, TableMoveReply,
        files::{CheckedFiles, Files, Opened, ReadOnlyReason},
    },
    surface::{Builtin, Display, DisplayReason, table::Accepted},
    window::{Screen, WindowSessions},
};
use std::{fs, io, path::PathBuf};

const CSV: Builtin = Builtin::Delimited(&pell_format_csv::DEFAULT);
const TSV: Builtin = Builtin::Delimited(&pell_format_tsv::DEFAULT);
const FORMATS: &[Builtin] = &[CSV, TSV];

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check_read_only(path: PathBuf, expected: Display) {
    let mut files = Files::native(FORMATS);
    files.checked = CheckedFiles::Fixture(Fixture {
        same_destination: |_, _| unreachable!(),
        same_object: |_, _| unreachable!(),
        probe: |_| Err(io::ErrorKind::PermissionDenied.into()),
        create: |_, _| unreachable!(),
        replace: |_, _, _| unreachable!(),
    });
    let Opened::ReadOnly(item) = files.open(path).expect("open") else {
        panic!("expected inspection")
    };
    assert_eq!(item.access_reason(), Some(ReadOnlyReason::NotWritable));
    let shown = item.shown().expect("display");
    assert_eq!(shown.display, expected);
    assert_eq!(shown.offered, &[expected]);
    assert_eq!(
        item.table(OpenId::new()).is_some(),
        expected == Display::Table
    );
}

fn editor(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("expected editable file")
    };
    p
}

fn switch(p: &mut Presenter, expected: Display) {
    let control = p.present().view_destination().expect("other view");
    p.activate(control.activation.expect("switch enabled"));
    assert_eq!(p.shown().expect("display").display, expected);
}

fn check_document(p: &Presenter, text: &str, modified: bool) {
    assert_eq!(p.draft().expect("draft").text(), text);
    assert_eq!(p.file_identity().expect("file").modified, modified);
    assert_eq!(p.present().undo.activation.is_some(), modified);
}

fn move_last_to_first(window: &mut WindowSessions) -> TableMoveReply {
    let id = window.active_id().expect("tab");
    let mut grid = editor(window).table_mut(id).expect("table");
    grid.set_selected(Some((2, 0)));
    let frame = grid.surface_key();
    let target = window.capture_table_move(frame).expect("capture");
    let work = window.start_table_move(target, 0).expect("drop");
    work.run(|| false).expect("plan")
}

fn rebuild(window: &mut WindowSessions) -> &mut Presenter {
    let work = window.table_work().expect("capture").expect("rebuild");
    assert_eq!(window.deliver_table(work.execute()), Accepted::Visible);
    editor(window)
}

#[test]
fn delimited_adapters_share_display_history_and_checked_save() -> io::Result<()> {
    let path = std::env::temp_dir()
        .canonicalize()?
        .join(format!("pell-format-contract-{}", std::process::id()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(&path)?;
    let folder = Folder(path);
    let files = Files::native(FORMATS);

    for (name, adapter, sep) in [("rows.csv", CSV, ','), ("rows.tsv", TSV, '\t')] {
        let path = folder.0.join(name);
        fs::write(&path, "one")?;
        check_read_only(path.clone(), Display::Text);
        {
            let Opened::Editable(p) = files.open(path.clone()).expect("weak sample") else {
                panic!("expected editable Source")
            };
            let shown = p.shown().expect("display");
            assert_eq!(shown.recognized, Some(adapter));
            assert_eq!(shown.display, Display::Text);
            assert!(matches!(shown.reason, Some(DisplayReason::Weak(_))));
            assert_eq!(shown.offered, &[Display::Text]);
            assert_eq!(p.source_input().expect("Source").text, "one");
            check_document(&p, "one", false);
        }
        assert_eq!(fs::read(&path)?, b"one");

        // The quoted record moves intact. The BOM and record endings stay in place.
        let original = format!("\u{feff}a{sep}b\r\n1{sep}2\n\"港{sep}\r\n船\"{sep}3");
        let moved = format!("\u{feff}\"港{sep}\r\n船\"{sep}3\r\na{sep}b\n1{sep}2");
        fs::write(&path, &original)?;
        check_read_only(path.clone(), Display::Table);
        let opened = files.open(path.clone()).expect("open");
        let mut window = WindowSessions::new(opened.into());
        let id = window.active_id().expect("tab");
        let p = editor(&mut window);
        let shown = p.shown().expect("display");
        assert_eq!(shown.recognized, Some(adapter));
        assert_eq!(shown.display, Display::Table);
        assert_eq!(shown.offered, &[Display::Table, Display::Text]);
        check_document(p, &original, false);
        switch(p, Display::Text);
        check_document(p, &original, false);
        switch(p, Display::Table);
        check_document(p, &original, false);
        let frame = p.surface_key(id).expect("table frame");

        let canceled = move_last_to_first(&mut window);
        window.cancel_table_move();
        assert_eq!(window.deliver_table_move(canceled), Err(Rejection::Stale));
        let p = editor(&mut window);
        assert_eq!(p.surface_key(id), Some(frame));
        check_document(p, &original, false);
        assert_eq!(fs::read(&path)?, original.as_bytes());

        let reply = move_last_to_first(&mut window);
        assert_eq!(window.deliver_table_move(reply), Ok(true));
        let p = rebuild(&mut window);
        switch(p, Display::Text);
        check_document(p, &moved, true);
        p.activate(p.present().undo.activation.expect("undo in Source"));
        check_document(p, &original, false);

        switch(p, Display::Table);
        let p = rebuild(&mut window);
        assert!(p.table(id).is_some());
        let Content::Source { redo, .. } = p.present().content else {
            panic!("expected document controls")
        };
        p.activate(redo.activation.expect("redo in Table"));
        let p = rebuild(&mut window);
        check_document(p, &moved, true);
        assert_eq!(fs::read(&path)?, original.as_bytes());

        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = flow.start_save(window.file_source()).expect("save");
        let write = window.start_write(&mut flow, job).expect("writer");
        assert!(matches!(
            window.deliver_write(&mut flow, write.execute(files)),
            Some((owner, FileCompletion::Saved)) if owner == id
        ));
        assert_eq!(fs::read(&path)?, moved.as_bytes());
        assert!(!window.active().expect("saved tab").dirty());
    }
    Ok(())
}
