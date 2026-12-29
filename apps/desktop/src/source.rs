use pell_views::{
    presentation::files::Files,
    surface::{Builtin, PLAIN_TEXT},
};

static FORMATS: &[Builtin] = &[
    Builtin::Plain(&PLAIN_TEXT),
    Builtin::Delimited(&pell_format_csv::DEFAULT),
    Builtin::Delimited(&pell_format_tsv::DEFAULT),
];

pub fn files() -> Files {
    register(FORMATS).expect("unique desktop formats with valid table style keys")
}

fn register(formats: &'static [Builtin]) -> Option<Files> {
    let mut ids = std::collections::BTreeSet::new();
    let mut extensions = std::collections::BTreeSet::new();
    for entry in formats {
        let format = entry.format();
        if !ids.insert(format.id.to_ascii_lowercase()) {
            return None;
        }
        if matches!(entry, Builtin::Delimited(_)) {
            pell_actions::styles::Key::new(format.id).ok()?;
        }
        if format.extensions.is_empty() {
            return None;
        }
        for ext in format.extensions {
            // No filename has a final extension with any of these characters.
            if ext.is_empty()
                || ext.contains(['.', '/', '\0'])
                || !extensions.insert(ext.to_ascii_lowercase())
            {
                return None;
            }
        }
    }
    Some(Files::native(formats))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_actions::{
        EDITABLE_LIMIT, OpenId, Session,
        browse::{BrowseFiles, FolderBatch, PinnedFile},
        files::{CheckedFiles, HeldOwner},
    };
    use pell_views::{
        operations::{
            Continuation, Decision, FileCommand, FileCompletion, FileError, FileKind,
            FileLifecycle, FilePhase, FileSource, OpenResult, PickerCompletion, Transition,
        },
        presentation::{
            Inspection, Presenter, SourceCommand, SourceSpan,
            files::{Opened, labels},
        },
        window::{Screen, WindowSessions},
    };
    use std::{
        fs,
        io::{self, Write},
        path::{Path, PathBuf},
    };

    #[test]
    fn desktop_registration_rejects_aliases_and_invalid_table_keys() {
        use pell_format_core::Format;
        const CSV: Builtin = Builtin::Delimited(&pell_format_csv::DEFAULT);
        const CONFLICT: Builtin = Builtin::Plain(&Format {
            id: "ledger",
            extensions: &["CsV"],
        });
        const DUPLICATE: Builtin = Builtin::Plain(&Format {
            id: "csv",
            extensions: &["ledger"],
        });
        const ALIAS: Builtin = Builtin::Plain(&Format {
            id: "CSV",
            extensions: &["ledger"],
        });
        assert!(register(&[CSV, CONFLICT]).is_none());
        assert!(register(&[CSV, DUPLICATE]).is_none());
        assert!(register(&[CSV, ALIAS]).is_none());
        const INVALID: Builtin = Builtin::Delimited(&{
            let mut table = pell_format_csv::DEFAULT;
            table.format.id = "invalid key";
            table
        });
        assert!(register(&[INVALID]).is_none());
    }

    #[test]
    fn desktop_registration_accepts_only_reachable_unique_extensions() {
        use pell_format_core::Format;
        const fn plain(id: &'static str, extensions: &'static [&'static str]) -> Format {
            Format { id, extensions }
        }
        const CSV: Builtin = Builtin::Delimited(&pell_format_csv::DEFAULT);
        const ALIASES: Builtin = Builtin::Plain(&plain("ledger", &["book", "ledger"]));
        const SHARED: Builtin = Builtin::Plain(&plain("ledger", &["book", "CSV"]));
        assert!(register(&[CSV, ALIASES]).is_some());
        assert!(register(&[CSV, SHARED]).is_none());
        const UNREACHABLE: [&[Builtin]; 7] = [
            &[Builtin::Plain(&plain("ledger", &[]))],
            &[Builtin::Plain(&plain("ledger", &["book", ""]))],
            &[Builtin::Plain(&plain("ledger", &["book", ".ledger"]))],
            &[Builtin::Plain(&plain("ledger", &["book", "tar.gz"]))],
            &[Builtin::Plain(&plain("ledger", &["book", "a/b"]))],
            &[Builtin::Plain(&plain("ledger", &["book", "a\0b"]))],
            &[Builtin::Plain(&plain("ledger", &["book", "BOOK"]))],
        ];
        for formats in UNREACHABLE {
            assert!(register(formats).is_none(), "{formats:?}");
        }
    }

    /// A folder that removes itself, so no test needs another dependency.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> io::Result<Self> {
            let path = std::env::temp_dir()
                .canonicalize()?
                .join(format!("pell-{name}-{}", std::process::id()));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const NOTE: &str = "\u{feff}港\r\n🌱\re\u{301}\n";

    fn edit(p: &mut Presenter, command: SourceCommand) {
        p.source_command(&p.source_input().expect("source"), command)
            .expect("edit");
    }

    fn save_as(flow: &mut FileLifecycle, p: &mut Presenter, path: &Path) -> FileCompletion {
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, FileSource::Document(p))
            .expect("Save As");
        let Some(PickerCompletion::Job(job)) = flow.picked(
            picker,
            FileSource::Document(p),
            Ok::<_, ()>(Some(path.to_owned())),
        ) else {
            panic!("chosen destination")
        };
        flow.deliver_document(job.execute(files()), p)
            .expect("matching delivery")
    }

    fn save(flow: &mut FileLifecycle, p: &mut Presenter) -> FileCompletion {
        flow.open_menu();
        let job = flow.start_save(FileSource::Document(p)).expect("save");
        flow.deliver_document(job.execute(files()), p)
            .expect("matching delivery")
    }

    fn failure(flow: &FileLifecycle) -> Option<FileError> {
        match flow.phase() {
            FilePhase::Failed { error, .. } => Some(*error),
            _ => None,
        }
    }

    #[test]
    fn save_as_leaves_a_file_it_cannot_compare_alone() -> io::Result<()> {
        let folder = Folder::new("incomparable")?;
        let path = folder.0.join("note");
        let mut p = Presenter::untitled();
        edit(&mut p, SourceCommand::Newline);
        let draft = p.draft().expect("draft").text().to_owned();
        let mut flow = FileLifecycle::default();
        for bytes in [
            b"\xff".to_vec(),
            b"a\0b".to_vec(),
            vec![b'a'; EDITABLE_LIMIT + 1],
        ] {
            fs::write(&path, &bytes)?;
            assert!(matches!(
                save_as(&mut flow, &mut p, &path),
                FileCompletion::Failed
            ));
            assert_eq!(failure(&flow), Some(FileError::Unreadable));
            assert!(flow.review().is_none());
            assert!(p.destination().is_none());
            assert_eq!(p.draft().expect("kept").text(), draft);
            assert_eq!(fs::read(&path)?, bytes);
        }
        assert_eq!(folder.0.read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn a_moved_original_saves_again_once_it_is_back_or_created_again() -> io::Result<()> {
        for restore in [false, true] {
            let folder = Folder::new("moved")?;
            let path = folder.0.join("note");
            let moved = folder.0.join("moved");
            fs::write(&path, NOTE)?;
            let Some(Opened::Editable(mut p)) = files().open(path.clone()) else {
                panic!("expected editable file")
            };
            edit(&mut p, SourceCommand::Newline);
            let draft = p.draft().expect("draft").text().to_owned();
            let mut flow = FileLifecycle::default();
            fs::rename(&path, &moved)?;
            assert!(matches!(save(&mut flow, &mut p), FileCompletion::Failed));
            assert_eq!(failure(&flow), Some(FileError::Missing));
            assert!(p.disk_warning().is_some());
            assert!(!path.exists());
            // The moved file is still this tab's own, but not its destination.
            assert_eq!(fs::read(&moved)?, NOTE.as_bytes());

            let saved = if restore {
                fs::rename(&moved, &path)?;
                save(&mut flow, &mut p)
            } else {
                save_as(&mut flow, &mut p, &path)
            };
            assert!(matches!(saved, FileCompletion::Saved));
            assert!(p.disk_warning().is_none());
            assert_eq!(p.destination(), Some(path.as_path()));
            assert_eq!(fs::read_to_string(&path)?, draft);
            if !restore {
                assert_eq!(fs::read(&moved)?, NOTE.as_bytes());
            }
        }
        Ok(())
    }

    #[test]
    fn closing_can_save_an_original_that_was_moved_back() -> io::Result<()> {
        let folder = Folder::new("closing")?;
        let path = folder.0.join("note");
        let moved = folder.0.join("moved");
        fs::write(&path, NOTE)?;
        let Some(Opened::Editable(mut p)) = files().open(path.clone()) else {
            panic!("expected editable file")
        };
        edit(&mut p, SourceCommand::Newline);
        let draft = p.draft().expect("draft").text().to_owned();
        let mut flow = FileLifecycle::default();
        fs::rename(&path, &moved)?;
        assert!(matches!(save(&mut flow, &mut p), FileCompletion::Failed));
        assert_eq!(failure(&flow), Some(FileError::Missing));
        flow.dismiss();
        let Transition::Confirm(decision) = Decision::start(&mut p, Continuation::Close) else {
            panic!("unsaved edits")
        };
        let offered = FileSource::Document(&p).leave_save(decision.request());
        assert_eq!(offered, Some(FileCommand::Save));
        flow.set_decision(decision);
        fs::rename(&moved, &path)?;
        assert!(matches!(
            save(&mut flow, &mut p),
            FileCompletion::Proceed(Continuation::Close)
        ));
        assert_eq!(fs::read_to_string(&path)?, draft);
        Ok(())
    }

    #[test]
    fn a_target_that_cannot_be_replaced_is_not_blamed_on_open_tabs() -> io::Result<()> {
        let folder = Folder::new("targets")?;
        let path = folder.0.join("note");
        let other = folder.0.join("other");
        fs::write(&path, NOTE)?;
        fs::write(&other, "kept")?;
        let Some(Opened::Editable(mut p)) = files().open(path.clone()) else {
            panic!("expected editable file")
        };
        edit(&mut p, SourceCommand::Newline);
        let id = OpenId::new();
        let tab = |p: &Presenter| p.file_details()?.open_target();
        let tabs = [(id, tab(&p).expect("saved note"))];
        let choose = |p: &mut Presenter, tabs: &[_], path: &Path| {
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let source = FileSource::Document(p);
            let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
            let Some(PickerCompletion::Job(job)) =
                flow.picked(picker, source, Ok::<_, ()>(Some(path.to_owned())))
            else {
                panic!("chosen destination")
            };
            let delivery = job.execute_with_tabs(files(), id, tabs);
            assert!(matches!(
                flow.deliver_document(delivery, p),
                Some(FileCompletion::Failed)
            ));
            assert!(flow.review().is_none());
            failure(&flow)
        };

        let directory = folder.0.join("directory");
        fs::create_dir(&directory)?;
        #[cfg(unix)]
        let links = {
            use std::os::unix::fs::symlink;
            let [link, dangling] = ["link", "dangling"].map(|name| folder.0.join(name));
            symlink(&other, &link)?;
            symlink(folder.0.join("absent"), &dangling)?;
            vec![link, dangling]
        };
        #[cfg(not(unix))]
        let links: Vec<PathBuf> = Vec::new();
        let mut untitled = Presenter::untitled();
        edit(&mut untitled, SourceCommand::Newline);
        for target in links.iter().chain([&directory]) {
            let refused = Some(FileError::UnsupportedTarget);
            assert_eq!(choose(&mut p, &tabs, target), refused);
            // The reason does not depend on what else is open.
            assert_eq!(choose(&mut untitled, &[], target), refused);
        }
        // A place Pell does not write to is a fault of the location instead.
        let relative = choose(&mut p, &tabs, Path::new("relative"));
        assert_eq!(relative, Some(FileError::Write));
        #[cfg(unix)]
        {
            assert!(links.iter().all(|link| link.is_symlink()));
            assert!(!folder.0.join("absent").exists());
            // Here the choice is ordinary, and another tab's path is in doubt.
            let elsewhere = folder.0.join("elsewhere");
            fs::write(&elsewhere, NOTE)?;
            let Some(Opened::Editable(peer)) = files().open(elsewhere.clone()) else {
                panic!("expected editable file")
            };
            let peers = [(OpenId::new(), tab(&peer).expect("saved peer"))];
            fs::remove_file(&elsewhere)?;
            std::os::unix::fs::symlink(&path, &elsewhere)?;
            let unverified = choose(&mut untitled, &peers, &other);
            assert_eq!(unverified, Some(FileError::Unverified));
        }
        assert_eq!(fs::read(&path)?, NOTE.as_bytes());
        assert_eq!(fs::read(&other)?, b"kept");
        assert!(p.disk_warning().is_none());
        Ok(())
    }

    fn open_path(w: &mut WindowSessions, path: &Path) -> OpenResult {
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let source = w.file_source();
        let picker = flow.start_picker(FileKind::Open, source).expect("Open");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, source, Ok::<_, ()>(Some(path.to_owned())))
        else {
            panic!("chosen file")
        };
        let work = w.start_open(&mut flow, job).expect("room to open");
        w.finish_open(work.execute(files()))
    }

    fn opened_by(w: &mut WindowSessions, path: &Path) -> Option<OpenId> {
        match open_path(w, path) {
            OpenResult::Activate(id, _) => Some(id),
            _ => None,
        }
    }

    fn pin(folder: &Path, name: &str) -> PinnedFile {
        let root = BrowseFiles::Native
            .open(folder.to_owned())
            .expect("picked folder");
        let FolderBatch::Complete(entries) =
            root.folder().list().expect("listing").next_batch(|| false)
        else {
            panic!("a small folder completes in one batch")
        };
        let entry = entries.iter().find(|entry| entry.name() == name);
        let file = entry.expect("listed entry").file().expect("listed file");
        file.open().expect("pinned file")
    }

    fn owner(w: &WindowSessions, pin: &PinnedFile) -> HeldOwner {
        let targets: Vec<_> = w
            .items()
            .filter_map(|(id, screen)| Some((id, screen.details()?.open_target()?)))
            .collect();
        let held = targets
            .iter()
            .filter_map(|(id, target)| Some((*id, target.held()?)));
        HeldOwner::find(pin, held)
    }

    fn editor(w: &mut WindowSessions) -> &mut Presenter {
        let Some(Screen::Example(p)) = w.active_mut() else {
            panic!("an open note")
        };
        p
    }

    #[test]
    fn every_route_to_an_open_file_reaches_its_one_history() -> io::Result<()> {
        let folder = Folder::new("routes")?;
        let notes = folder.0.join("notes");
        fs::create_dir(&notes)?;
        let path = notes.join("note");
        fs::write(&path, NOTE)?;
        let Some(Opened::Editable(p)) = files().open(path.clone()) else {
            panic!("expected editable file")
        };
        let mut w = WindowSessions::new(Screen::Example(p));
        let id = w.active_id().expect("the open note");
        edit(editor(&mut w), SourceCommand::Newline);
        let draft = editor(&mut w).draft().expect("draft").text().to_owned();

        assert_eq!(opened_by(&mut w, &path), Some(id));
        assert_eq!(owner(&w, &pin(&notes, "note")), HeldOwner::One(id));
        let hard = folder.0.join("hard");
        fs::hard_link(&path, &hard)?;
        assert_eq!(opened_by(&mut w, &hard), Some(id));
        assert_eq!(owner(&w, &pin(&folder.0, "hard")), HeldOwner::One(id));
        fs::remove_file(&hard)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&path, folder.0.join("link"))?;
            symlink(&notes, folder.0.join("linked"))?;
            assert_eq!(opened_by(&mut w, &folder.0.join("link")), Some(id));
            assert_eq!(opened_by(&mut w, &folder.0.join("linked/note")), Some(id));
        }

        // The open file is renamed, and an identical file takes its name.
        let moved = notes.join("moved");
        fs::rename(&path, &moved)?;
        fs::write(&path, NOTE)?;
        assert_eq!(opened_by(&mut w, &moved), Some(id));
        assert_eq!(owner(&w, &pin(&notes, "moved")), HeldOwner::One(id));
        assert_eq!(owner(&w, &pin(&notes, "note")), HeldOwner::Unmatched);

        // No route added a tab, touched the draft or its history, or wrote.
        assert_eq!(w.count(), 1);
        assert_eq!(editor(&mut w).draft().expect("draft").text(), draft);
        edit(editor(&mut w), SourceCommand::Undo);
        assert_eq!(editor(&mut w).draft().expect("draft").text(), NOTE);
        assert!(!editor(&mut w).file_identity().expect("note").modified);
        for file in [&path, &moved] {
            assert_eq!(fs::read(file)?, NOTE.as_bytes());
        }
        // The replacement never receives the draft.
        edit(editor(&mut w), SourceCommand::Redo);
        let mut flow = FileLifecycle::default();
        assert!(matches!(
            save(&mut flow, editor(&mut w)),
            FileCompletion::Failed
        ));
        assert_eq!(fs::read(&path)?, NOTE.as_bytes());
        Ok(())
    }

    /// Open a file that must stay read-only, check why, then edit a copy of it.
    fn refuses(files: Files, path: &Path, reason: &str) {
        let Some(Opened::ReadOnly(mut inspection)) = files.open(path.to_owned()) else {
            panic!("expected a read-only file: {reason}")
        };
        let [.., writing] = inspection.file_facts();
        assert!(writing.value.starts_with(reason), "{}", writing.value);
        let (offer, _) = inspection.present().edit_copy.expect("complete text");
        let mut copy = inspection
            .promote(offer.activation.expect("offer"))
            .expect("current page");
        assert_eq!(copy.draft().expect("shown bytes").text(), NOTE);
        edit(&mut copy, SourceCommand::Newline);
        assert!(copy.destination().is_none() && !copy.can_save());
    }

    #[test]
    fn a_read_only_file_says_why_and_its_copy_writes_nothing() -> io::Result<()> {
        const NOT_WRITABLE: &str = "Read-only. This file is not writable now.";
        const UNSUPPORTED: &str = "Read-only. The path may use a link, or the file may have";
        const CHANGED: &str = "Read-only. The file changed or moved while it was opening.";
        let folder = Folder::new("reasons")?;
        let path = folder.0.join("note");
        fs::write(&path, NOTE)?;

        let writable = fs::metadata(&path)?.permissions();
        let mut protected = writable.clone();
        protected.set_readonly(true);
        fs::set_permissions(&path, protected)?;
        refuses(files(), &path, NOT_WRITABLE);
        fs::set_permissions(&path, writable)?;

        let hard = folder.0.join("hard");
        fs::hard_link(&path, &hard)?;
        refuses(files(), &path, UNSUPPORTED);
        refuses(files(), &hard, UNSUPPORTED);
        fs::remove_file(&hard)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            const LOCATION: &str = "Read-only. Pell cannot save to this kind of path.";
            let real = folder.0.join("real");
            fs::create_dir(&real)?;
            fs::write(real.join("note"), NOTE)?;
            symlink(&path, folder.0.join("link"))?;
            symlink(&real, folder.0.join("linked"))?;
            refuses(files(), &folder.0.join("link"), UNSUPPORTED);
            refuses(files(), &folder.0.join("linked/note"), UNSUPPORTED);
            refuses(files(), &real.join("../note"), LOCATION);
            assert_eq!(fs::read(real.join("note"))?, NOTE.as_bytes());
        }
        assert_eq!(fs::read(&path)?, NOTE.as_bytes());

        // Another program writes between the read and the check.
        let mut changing = files();
        changing.inspect = |path| {
            let mut reader = pell_actions::files::PageReader::new(path.clone());
            Inspection::new(move |index| {
                let page = reader.page(index);
                fs::write(&path, "outside").expect("outside edit");
                page
            })
        };
        refuses(changing, &path, CHANGED);
        assert_eq!(fs::read(&path)?, b"outside");

        // Nothing keeps the file read-only once the cause is gone.
        assert!(matches!(files().open(path), Some(Opened::Editable(_))));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_permission_change_is_compared_as_the_same_text() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("mode")?;
        let path = folder.0.join("note");
        fs::write(&path, NOTE)?;
        let original = fs::metadata(&path)?.permissions();
        let Some(Opened::Editable(mut p)) = files().open(path.clone()) else {
            panic!("expected editable file")
        };
        let mode = if original.mode() & 0o777 == 0o600 {
            0o640
        } else {
            0o600
        };
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        let mut flow = FileLifecycle::default();
        assert!(matches!(save(&mut flow, &mut p), FileCompletion::Failed));
        let review = flow.review().expect("comparison");
        assert_eq!(review.disk(), Some(review.proposed()));
        assert_eq!(review.summary(), labels::CONFLICT_SAME_TEXT);
        assert!(!review.can_replace());
        assert_eq!(fs::read(&path)?, NOTE.as_bytes());
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, mode);

        flow.dismiss();
        assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
        fs::set_permissions(&path, original)?;
        assert!(matches!(save(&mut flow, &mut p), FileCompletion::Saved));
        assert_eq!(p.disk_warning(), None);
        Ok(())
    }

    #[test]
    fn a_recheck_warns_about_a_real_file_and_leaves_it_alone() -> io::Result<()> {
        let folder = Folder::new("recheck")?;
        let path = folder.0.join("note");
        let moved = folder.0.join("moved");
        fs::write(&path, NOTE)?;
        let Some(Opened::Editable(p)) = files().open(path.clone()) else {
            panic!("expected editable file")
        };
        let mut w = WindowSessions::new(Screen::Example(p));
        edit(editor(&mut w), SourceCommand::Newline);
        let draft = editor(&mut w).draft().expect("draft").text().to_owned();
        let recheck = |w: &mut WindowSessions| {
            w.window_returned();
            let work = w.start_recheck().expect("a free slot");
            let _ = w.finish_recheck(work.execute(files()));
            let p = editor(w);
            assert_eq!(p.draft().expect("draft").text(), draft);
            p.disk_warning()
        };
        assert_eq!(recheck(&mut w), None);
        fs::rename(&path, &moved)?;
        assert_eq!(recheck(&mut w), Some(labels::DISK_MISSING));
        fs::write(&path, NOTE)?;
        assert_eq!(recheck(&mut w), Some(labels::DISK_CHANGED));
        fs::remove_file(&path)?;
        fs::rename(&moved, &path)?;
        assert_eq!(recheck(&mut w), None);
        fs::write(&path, "outside")?;
        assert_eq!(recheck(&mut w), Some(labels::DISK_CHANGED));
        assert_eq!(fs::read(&path)?, b"outside");
        assert_eq!(folder.0.read_dir()?.count(), 1);

        // The warning grants and withholds nothing. Save still decides itself.
        fs::write(&path, NOTE)?;
        let mut flow = FileLifecycle::default();
        assert!(matches!(
            save(&mut flow, editor(&mut w)),
            FileCompletion::Saved
        ));
        assert_eq!(editor(&mut w).disk_warning(), None);
        assert_eq!(fs::read_to_string(&path)?, draft);
        assert_eq!(recheck(&mut w), None);
        Ok(())
    }

    fn open_listed(w: &mut WindowSessions, folder: &Path, name: &str) -> OpenId {
        let browser = w.browser_mut();
        let choice = browser.begin_choice();
        assert!(browser.finish_choice(choice, Some(folder.to_owned())));
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
        let target = browser
            .rows(0..browser.count())
            .find(|row| row.label == name)
            .expect("displayed file")
            .target;
        let work = w.start_listed_open(&target, true).expect("listed open");
        match w.finish_open(work.execute(files())) {
            OpenResult::Opened(opened, true) => w.add(opened.into()),
            OpenResult::Activate(id, true) => id,
            _ => panic!("foreground listed open"),
        }
    }

    #[test]
    fn a_listed_file_and_its_path_share_one_session_and_baseline() -> io::Result<()> {
        let folder = Folder::new("listed")?;
        let path = folder.0.join("note");
        fs::write(&path, NOTE)?;
        let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let id = open_listed(&mut w, &folder.0, "note");
        assert!(w.activate(id));
        edit(editor(&mut w), SourceCommand::Newline);
        assert_eq!(opened_by(&mut w, &path), Some(id));
        edit(editor(&mut w), SourceCommand::Newline);
        edit(editor(&mut w), SourceCommand::Undo);
        let draft = editor(&mut w).draft().expect("draft").text().to_owned();
        assert_ne!(draft, NOTE);

        let mut flow = FileLifecycle::default();
        assert!(matches!(
            save(&mut flow, editor(&mut w)),
            FileCompletion::Saved
        ));
        assert_eq!(fs::read_to_string(&path)?, draft);
        // The save published a new file object. Both routes find the new baseline.
        assert_eq!(open_listed(&mut w, &folder.0, "note"), id);
        assert_eq!(opened_by(&mut w, &path), Some(id));
        assert_eq!(w.count(), 2);
        assert!(!editor(&mut w).file_identity().expect("note").modified);
        edit(editor(&mut w), SourceCommand::Undo);
        assert_eq!(editor(&mut w).draft().expect("draft").text(), NOTE);
        assert_eq!(fs::read_to_string(&path)?, draft);
        Ok(())
    }

    #[test]
    fn picker_round_trip_and_failed_replacement() -> io::Result<()> {
        let files = files();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-new-{}", std::process::id()));
        assert!(files.open(path.clone()).is_none());
        let ordinary = format!("\u{feff}{}", "Row 🌱\r\n".repeat(10 * 1024));
        assert_eq!(ordinary.len(), 100 * 1024 + "\u{feff}".len());
        let limit = "🌱".repeat(EDITABLE_LIMIT / "🌱".len());
        for text in ["", "\u{feff}日本\r\næ\rc\nz", &ordinary, &limit] {
            let content = Session::new(text.to_owned());
            CheckedFiles::Native
                .publish(&path, None, ("", content.document().content()))
                .execute()?;
            let Some(Opened::Editable(mut editor)) = files.open(path.clone()) else {
                panic!("expected editable file")
            };
            assert_eq!(editor.destination(), Some(path.as_path()));
            assert!(editor.request_close().is_none());
            assert_eq!(editor.draft().expect("reopened").text(), text);
            let other = Session::new("other".to_owned());
            assert!(
                CheckedFiles::Native
                    .publish(&path, None, ("", other.document().content()))
                    .execute()
                    .is_err()
            );
            assert_eq!(fs::read(&path)?, text.as_bytes());
            fs::remove_file(&path)?;
        }
        for (bytes, paged) in [(vec![0xff], false), (vec![b'a'; EDITABLE_LIMIT + 1], true)] {
            fs::File::create_new(&path)?.write_all(&bytes)?;
            let Some(Opened::ReadOnly(reader)) = files.open(path.clone()) else {
                panic!("expected read-only file")
            };
            assert_eq!(reader.present().navigation[1].activation.is_some(), paged);
            drop(reader);
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    #[test]
    fn checked_save_records_only_the_written_revision_and_refuses_external_edits() -> io::Result<()>
    {
        let files = files();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-update-{}", std::process::id()));
        let original = "\u{feff}港\r\n🌱\re\u{301}\n";
        fs::File::create_new(&path)?.write_all(original.as_bytes())?;
        let Some(Opened::Editable(mut editor)) = files.open(path.clone()) else {
            panic!("expected editable file")
        };
        let mut lifecycle = FileLifecycle::default();
        let input = editor.source_input().expect("loaded");
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("edit");
        lifecycle.open_menu();
        let save = lifecycle
            .start_save(FileSource::Document(&editor))
            .expect("save");
        let input = editor.source_input().expect("saving");
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("later edit");
        let delivery = save.execute(files);
        assert!(matches!(
            lifecycle.deliver_document(delivery, &mut editor),
            Some(FileCompletion::Saved)
        ));
        assert_eq!(
            fs::read_to_string(&path)?,
            format!("\u{feff}\r\n{}", &original[3..])
        );
        assert!(editor.file_identity().expect("identity").modified);
        editor.activate(editor.present().undo.activation.expect("undo"));
        assert!(!editor.file_identity().expect("saved").modified);
        editor
            .source_command(
                &editor.source_input().expect("after undo"),
                SourceCommand::Redo,
            )
            .expect("redo");
        lifecycle.open_menu();
        let save = lifecycle
            .start_save(FileSource::Document(&editor))
            .expect("second save");
        fs::write(&path, "outside change")?;
        assert!(matches!(
            lifecycle.deliver_document(save.execute(files), &mut editor),
            Some(FileCompletion::Failed)
        ));
        let review = lifecycle.review().expect("compare");
        assert_eq!(review.disk(), Some("outside change"));
        assert!(!review.can_replace());
        lifecycle.dismiss();
        assert!(editor.disk_warning().is_some());
        assert_eq!(fs::read_to_string(&path)?, "outside change");
        fs::remove_file(path)
    }

    #[test]
    fn save_as_requires_a_fresh_choice_for_each_occupied_version() -> io::Result<()> {
        use pell_views::operations::FileSource::Document;

        let files = files();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-occupied-{}", std::process::id()));
        fs::File::create_new(&path)?.write_all(b"first")?;
        let mut editor = Presenter::untitled();
        let input = editor.source_input().expect("new note");
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("edit");
        let proposed = editor.draft().expect("draft").text().to_owned();
        let mut lifecycle = FileLifecycle::default();
        for expected in ["first", "second"] {
            lifecycle.open_menu();
            let picker = lifecycle
                .start_picker(FileKind::SaveAs, Document(&editor))
                .expect("Save As");
            let PickerCompletion::Job(job) = lifecycle
                .picked(picker, Document(&editor), Ok::<_, ()>(Some(path.clone())))
                .expect("picker result")
            else {
                panic!("expected create attempt");
            };
            assert!(matches!(
                lifecycle.deliver_document(job.execute(files), &mut editor),
                Some(FileCompletion::Failed)
            ));
            let review = lifecycle.review().expect("replacement choice");
            assert!(review.can_replace());
            assert_eq!(review.disk(), Some(expected));
            assert_eq!(review.proposed(), proposed);
            assert_eq!(fs::read_to_string(&path)?, expected);
            let replace = lifecycle
                .confirm_replace(Document(&editor))
                .expect("confirmed replacement");
            if expected == "first" {
                fs::write(&path, "second")?;
                assert!(matches!(
                    lifecycle.deliver_document(replace.execute(files), &mut editor),
                    Some(FileCompletion::Failed)
                ));
                assert_eq!(fs::read_to_string(&path)?, "second");
                assert!(editor.destination().is_none());
                lifecycle.dismiss();
            } else {
                assert!(matches!(
                    lifecycle.deliver_document(replace.execute(files), &mut editor),
                    Some(FileCompletion::Saved)
                ));
                assert_eq!(editor.destination(), Some(path.as_path()));
                assert!(editor.can_save());
                assert_eq!(fs::read_to_string(&path)?, proposed);
            }
        }
        fs::remove_file(path)
    }

    fn inspect(path: PathBuf) -> Inspection {
        Inspection::from_path(path).with_formats(FORMATS)
    }

    #[test]
    fn desktop_registration_labels_tables_and_keeps_weak_samples_in_source() -> io::Result<()> {
        use pell_views::surface::{Display, DisplayReason};
        type Reason = Option<DisplayReason>;
        let settled = |reason: Reason| reason.is_none();
        let weak = |reason: Reason| matches!(reason, Some(DisplayReason::Weak(_)));
        let ambiguous = |reason: Reason| reason == Some(DisplayReason::Ambiguous);
        let folder = Folder::new("formats")?;
        let cases: [(_, _, _, _, &dyn Fn(Reason) -> bool); 6] = [
            (
                "note.TXT",
                "a,b\nc,d",
                "Plain text",
                Display::Text,
                &settled,
            ),
            (
                "note.csv",
                "a,b\nc,d",
                "CSV table",
                Display::Table,
                &settled,
            ),
            (
                "note.TsV",
                "a\tb\nc\td",
                "TSV table",
                Display::Table,
                &settled,
            ),
            (
                "note.tsv",
                "a,b\nc,d",
                "Plain text · TSV by extension only",
                Display::Text,
                &weak,
            ),
            (
                "note.csv",
                "a;b\n1,5;2,5",
                "Plain text · CSV by extension only",
                Display::Text,
                &ambiguous,
            ),
            (
                "note.csv.md",
                "a,b\nc,d",
                "Unknown file type",
                Display::Text,
                &settled,
            ),
        ];
        for (name, text, expected, display, reason) in cases {
            let path = folder.0.join(name);
            fs::write(&path, text)?;
            let Some(Opened::Editable(p)) = files().open(path.clone()) else {
                panic!("expected editable {name}")
            };
            assert_eq!(p.file_facts().expect("file")[0].value, expected, "{name}");
            let shown = p.shown().expect("display");
            assert_eq!(shown.display, display, "{name}");
            assert!(reason(shown.reason), "{name}: {:?}", shown.reason);
            assert_eq!(p.draft().expect("draft").text(), text);
            assert_eq!(fs::read(path)?, text.as_bytes());
        }
        Ok(())
    }

    fn load(session: &mut Inspection) {
        let response = session.take_read().expect("request").execute();
        assert!(session.deliver(response));
    }

    #[test]
    fn path_inspection_separates_bytes_and_navigates_split_text() -> io::Result<()> {
        let name = format!("pell source 🌱 {}", std::process::id());
        #[cfg(target_os = "linux")]
        let name = {
            use std::os::unix::ffi::OsStrExt;
            let mut name = std::ffi::OsString::from(name);
            name.push(std::ffi::OsStr::from_bytes(b"\xff"));
            name
        };
        let path = std::env::temp_dir().join(name).with_extension("CSV");
        let mut writer = fs::File::create_new(&path)?;
        writer.write_all(&[b'a'; 8191])?;
        writer.write_all("🌱\\xFF".as_bytes())?;
        writer.write_all(b"\xff\0")?;
        drop(writer);
        let mut session = inspect(path.clone());
        load(&mut session);
        let first = [SourceSpan::Text("a".repeat(8191))];
        assert_eq!(session.present().spans, first);
        assert!(session.present().edit_copy.is_none());
        assert_eq!(
            session.present().status,
            "Byte offsets 0–8190 · CSV by extension only"
        );
        session.activate(session.present().navigation[1].activation.expect("next"));
        load(&mut session);
        assert_eq!(
            session.present().spans,
            [
                SourceSpan::Text("🌱\\xFF".into()),
                SourceSpan::Raw(vec![255, 0])
            ]
        );
        assert_eq!(session.present().status, "Byte offsets 8191–8200");
        assert!(session.present().edit_copy.is_none());
        session.activate(
            session.present().navigation[0]
                .activation
                .expect("previous"),
        );
        load(&mut session);
        assert_eq!(session.present().spans, first);
        drop(session);
        fs::remove_file(path)
    }

    #[test]
    fn desktop_registration_preserves_filename_icons() {
        use pell_views::{file_type::FileType, icon::Icon};
        assert!(FORMATS.contains(&Builtin::Plain(&PLAIN_TEXT)));
        for entry in FORMATS {
            if let Builtin::Plain(format) = entry {
                for extension in format.extensions {
                    let name = format!("note.{extension}");
                    assert_eq!(FileType::of(&name).icon(), Icon::File, "{name}");
                }
            }
        }
        let mut extensions: Vec<_> = FORMATS
            .iter()
            .filter(|entry| matches!(entry, Builtin::Delimited(_)))
            .flat_map(|entry| entry.format().extensions)
            .copied()
            .collect();
        for extension in &extensions {
            let name = format!("note.{extension}");
            assert_eq!(FileType::of(&name).icon(), Icon::Table, "{name}");
        }
        let mut table = FileType::Table.extensions().to_vec();
        extensions.sort_unstable();
        table.sort_unstable();
        assert_eq!(extensions, table);
    }

    #[test]
    fn misleading_tsv_extension_preserves_source_and_bytes() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("pell hint {}.tsv", std::process::id()));
        let source = "\"unterminated,🌱\r\n";
        let mut writer = fs::File::create_new(&path)?;
        writer.write_all(source.as_bytes())?;
        drop(writer);
        let mut session = inspect(path.clone());
        load(&mut session);
        assert_eq!(session.present().spans, [SourceSpan::Text(source.into())]);
        assert_eq!(
            session.present().status,
            format!(
                "Byte offsets 0–{} · TSV by extension only",
                source.len() - 1
            )
        );
        drop(session);
        assert_eq!(fs::read(&path)?, source.as_bytes());
        fs::remove_file(path)
    }

    #[test]
    fn offer_uses_the_inspected_bytes_and_never_writes_back() -> io::Result<()> {
        use pell_views::presentation::CloseAnswer;
        let path = std::env::temp_dir().join(format!("pell-copy-{}", std::process::id()));
        let original = "\u{feff}Orø\r\n🌱\re\u{301}\n日本";
        fs::File::create_new(&path)?.write_all(original.as_bytes())?;
        let mut inspection = inspect(path.clone());
        assert!(inspection.present().edit_copy.is_none());
        load(&mut inspection);
        let (control, notice) = inspection.present().edit_copy.expect("complete UTF-8");
        assert_eq!(control.label, "Edit a copy");
        assert_eq!(notice, "Edits apply to a separate copy.");
        assert!(inspection.file_details().is_some());
        let intent = control.activation.expect("offer");
        // A later disk change must neither supply nor receive editor content.
        fs::write(&path, "other version")?;
        let mut editor = inspection.promote(intent).expect("current ticket");
        assert!(inspection.promote(intent).is_none());
        assert!(inspection.take_read().is_none());
        assert!(inspection.file_details().is_none());
        assert!(editor.destination().is_none());
        let input = editor.source_input().expect("body");
        assert_eq!(input.text, &original[3..]);
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("enter");
        assert_eq!(
            editor.source_input().expect("edited").text,
            format!("\r\n{}", &original[3..])
        );
        let request = editor.request_close().expect("dirty");
        assert!(!editor.answer_close(&request, CloseAnswer::Cancel));
        editor.activate(editor.present().undo.activation.expect("undo"));
        assert!(editor.request_close().is_none());
        assert_eq!(
            editor.source_input().expect("restored").text,
            &original[3..]
        );
        assert_eq!(fs::read(&path)?, b"other version");
        fs::remove_file(path)
    }

    #[test]
    fn only_complete_safe_first_pages_offer_editing() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("pell-offer-{}", std::process::id()));
        for (bytes, eligible) in [
            (vec![], true),
            ("\u{feff}".as_bytes().to_vec(), true),
            (vec![b'a'; EDITABLE_LIMIT], true),
            (vec![b'a'; EDITABLE_LIMIT + 1], false),
            (vec![0xff], false),
            (vec![0], false),
        ] {
            fs::File::create_new(&path)?.write_all(&bytes)?;
            let mut inspection = inspect(path.clone());
            load(&mut inspection);
            assert_eq!(inspection.present().edit_copy.is_some(), eligible);
            drop(inspection);
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    #[test]
    fn missing_path_is_a_read_failure() {
        let mut session = inspect(PathBuf::new());
        load(&mut session);
        assert_eq!(session.present().status, "Could not read the file.");
        assert!(session.present().edit_copy.is_none());
        assert!(
            session
                .present()
                .navigation
                .iter()
                .all(|item| item.activation.is_none())
        );
    }
}
