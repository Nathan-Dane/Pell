use pell_format_core::Format;
use pell_format_tabular::Delimited;
use pell_views::{
    operations::{FileCompletion, FileLifecycle},
    presentation::{Content, Presenter, files::Files},
    surface::{Builtin, table::Accepted},
    window::{Screen, WindowSessions},
};
use std::{fs, path::PathBuf};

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

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn editor(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("expected editable file")
    };
    p
}

fn switch(p: &mut Presenter) {
    let destination = p.present().view_destination().expect("other view");
    p.activate(destination.activation.expect("switch enabled"));
}

fn rebuild(window: &mut WindowSessions) {
    let work = window.table_work().expect("capture").expect("rebuild");
    assert_eq!(window.deliver_table(work.execute()), Accepted::Visible);
}

fn check_source(p: &Presenter, expected: &str, modified: bool) {
    assert_eq!(
        p.source_input().expect("source").text,
        expected.strip_prefix('\u{feff}').expect("BOM")
    );
    assert_eq!(p.file_identity().expect("file").modified, modified);
}

#[test]
fn checked_save_preserves_record_bytes_across_table_and_source_history() {
    let path = std::env::temp_dir()
        .canonicalize()
        .expect("temporary folder")
        .join(format!("pell-table-save-{}", std::process::id()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .expect("fresh directory");
    }
    #[cfg(not(unix))]
    fs::create_dir(&path).expect("fresh directory");
    let folder = Folder(path);
    let files = Files::native(TYPES);

    // Record bodies move from last to first. Line endings stay in their slots.
    for (name, original, moved) in [
        (
            "rows.csv",
            "\u{feff}a,b\r\n1,2\n\"港,\r\n船\",3",
            "\u{feff}\"港,\r\n船\",3\r\na,b\n1,2",
        ),
        (
            "rows.tsv",
            "\u{feff}a\tb\r\n1\t2\n\"港\t\r\n船\"\t3",
            "\u{feff}\"港\t\r\n船\"\t3\r\na\tb\n1\t2",
        ),
    ] {
        let path = folder.0.join(name);
        fs::write(&path, original).expect("fixture");
        let opened = files.open(path.clone()).expect("open");
        let mut window = WindowSessions::new(opened.into());
        let id = window.active_id().expect("tab");
        let p = editor(&mut window);
        switch(p);
        check_source(p, original, false);
        switch(p);
        assert!(!p.file_identity().expect("file").modified);
        assert!(p.present().undo.activation.is_none());

        let mut grid = p.table_mut(id).expect("table");
        grid.set_selected(Some((2, 0)));
        let frame = grid.surface_key();
        let target = window.capture_table_move(frame).expect("capture");
        let work = window.start_table_move(target, 0).expect("drop");
        let reply = work.run(|| false).expect("plan");
        assert_eq!(window.deliver_table_move(reply), Ok(true));
        rebuild(&mut window);
        let p = editor(&mut window);
        switch(p);
        check_source(p, moved, true);
        p.activate(p.present().undo.activation.expect("undo in Source"));
        check_source(p, original, false);
        assert!(p.present().undo.activation.is_none());

        switch(p);
        rebuild(&mut window);
        let p = editor(&mut window);
        assert!(p.table(id).is_some());
        let Content::Source { redo, .. } = p.present().content else {
            panic!("expected document controls")
        };
        p.activate(redo.activation.expect("redo in Table"));
        rebuild(&mut window);
        let p = editor(&mut window);
        switch(p);
        check_source(p, moved, true);
        switch(p);
        assert!(p.table(id).is_some());
        assert_eq!(fs::read(&path).expect("before Save"), original.as_bytes());

        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = flow.start_save(window.file_source()).expect("save");
        let write = window.start_write(&mut flow, job).expect("writer");
        assert!(matches!(
            window.deliver_write(&mut flow, write.execute(files)),
            Some((owner, FileCompletion::Saved)) if owner == id
        ));
        assert_eq!(fs::read(&path).expect("saved file"), moved.as_bytes());
        assert!(!window.active().expect("saved tab").dirty());
    }
}
