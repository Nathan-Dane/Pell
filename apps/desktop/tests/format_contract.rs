use pell_actions::{EDITABLE_LIMIT, OpenId, Rejection};
use pell_views::{
    operations::{FileCompletion, FileLifecycle},
    presentation::{
        Content, Presenter, TableMoveReply,
        files::{Files, Opened, ReadOnlyReason},
    },
    surface::{Builtin, Display, DisplayReason, table::Accepted},
    window::{Screen, WindowSessions},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const CSV: Builtin = Builtin::Delimited(&pell_format_csv::DEFAULT);
const TSV: Builtin = Builtin::Delimited(&pell_format_tsv::DEFAULT);

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check_read_only(files: Files, path: &Path, expected: Display) -> io::Result<()> {
    let permissions = fs::metadata(path)?.permissions();
    let mut read_only = permissions.clone();
    read_only.set_readonly(true);
    fs::set_permissions(path, read_only)?;
    let opened = files.open(path.to_owned());
    fs::set_permissions(path, permissions)?;
    let Opened::ReadOnly(item) = opened.expect("open") else {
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
    Ok(())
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

fn check_source_edit(window: &mut WindowSessions, original: &str) {
    let id = window.active_id().expect("tab");
    let p = editor(window);
    p.table_mut(id).expect("table").set_selected(Some((1, 1)));
    switch(p, Display::Text);
    let input = p.source_input().expect("Source");
    assert_eq!(&input.text[input.selected()], "2");
    p.replace_source(&input, "0042").expect("edit field");
    switch(p, Display::Table);
    let p = rebuild(window);
    check_document(p, &original.replace('2', "0042"), true);
    let grid = p.table(id).expect("rebuilt table");
    let cells = grid.visible(grid.surface_key(), 1..2, 1..2).expect("cells");
    assert_eq!(cells.cell(1, 1).expect("edited field").value, "0042");

    p.activate(p.present().undo.activation.expect("undo in Table"));
    let p = rebuild(window);
    check_document(p, original, false);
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
    let desktop = pell_desktop::files();
    let registered = [("rows.CSV", CSV, ',')];
    assert!(
        desktop
            .formats
            .iter()
            .copied()
            .filter(|entry| matches!(entry, Builtin::Delimited(_)))
            .eq(registered.map(|(_, adapter, _)| adapter)),
        "cover every registered delimited format"
    );

    // Exercise TSV defaults separately while Desktop still opens TSV as text.
    let tsv = ("rows.tsv", TSV, '\t', Files::native(&[TSV]));
    let cases = registered.map(|(name, adapter, sep)| (name, adapter, sep, desktop));
    for (name, adapter, sep, files) in cases.into_iter().chain([tsv]) {
        let path = folder.0.join(name);
        let raw = [b'a', sep as u8, b'b', b'\n', 0xff];
        fs::write(&path, raw)?;
        {
            let Opened::ReadOnly(item) = files.open(path.clone()).expect("unsafe input") else {
                panic!("expected byte inspection")
            };
            let shown = item.shown().expect("display");
            assert_eq!(shown.recognized, None);
            assert_eq!(shown.reason, Some(DisplayReason::UnsafeBytes));
            assert_eq!(shown.offered, &[Display::Bytes]);
            assert!(item.table(OpenId::new()).is_none());
        }
        assert_eq!(fs::read(&path)?, raw);

        let large = format!("a{sep}b\n").repeat(EDITABLE_LIMIT / 4 + 1);
        fs::write(&path, &large)?;
        {
            let Opened::ReadOnly(item) = files.open(path.clone()).expect("large file") else {
                panic!("expected paged inspection")
            };
            assert!(item.content_reasons().oversized);
            assert_eq!(item.shown().expect("display").offered, &[Display::Text]);
            assert!(item.table(OpenId::new()).is_none());
        }
        assert_eq!(fs::read(&path)?, large.as_bytes());

        fs::write(&path, "one")?;
        check_read_only(files, &path, Display::Text)?;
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
        check_read_only(files, &path, Display::Table)?;
        let opened = files.open(path.clone()).expect("open");
        let mut window = WindowSessions::new(opened.into());
        let id = window.active_id().expect("tab");
        let p = editor(&mut window);
        let shown = p.shown().expect("display");
        assert_eq!(shown.recognized, Some(adapter));
        assert_eq!(shown.display, Display::Table);
        assert_eq!(shown.offered, &[Display::Table, Display::Text]);
        check_document(p, &original, false);
        p.table_mut(id).expect("table").set_selected(Some((2, 0)));
        switch(p, Display::Text);
        let source = p.source_input().expect("Source");
        assert_eq!(
            &source.text[source.selected()],
            format!("\"港{sep}\r\n船\"")
        );
        check_document(p, &original, false);
        switch(p, Display::Table);
        check_document(p, &original, false);
        assert_eq!(p.table(id).expect("table").selected, Some((2, 0)));
        assert_eq!(fs::read(&path)?, original.as_bytes());
        check_source_edit(&mut window, &original);
        assert_eq!(fs::read(&path)?, original.as_bytes());
        let p = editor(&mut window);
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
