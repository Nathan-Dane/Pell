#![cfg(any(target_os = "linux", target_os = "macos"))]

use pell_actions::draft::{DraftIdentity, DraftStore, RestoreError};
use pell_actions::{EDITABLE_LIMIT, Edit, Session};
use pell_views::{
    operations::{
        Continuation, Decision, FileCommand, FileCompletion, FileError, FileJob, FileKind,
        FileLifecycle, FilePhase, FileSource::Document, PickerCompletion, Transition,
    },
    presentation::{CloseAnswer, Content, Direction, Presenter, SourceCommand, files::Files},
};
use std::path::{Path, PathBuf};
use std::{fs, io::ErrorKind};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!(
                "pell-restore-session-{name}-{}",
                std::process::id()
            ));
        fs::create_dir(&path).expect("new folder");
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn original(store: &DraftStore, prefix: &'static str, body: &str) -> DraftIdentity {
    let mut session =
        Session::bounded(String::new(), EDITABLE_LIMIT - prefix.len()).expect("bounded session");
    let mut worker = session.protect(prefix).expect("attach capture");
    // A real empty recovery has a prior edit because capture starts on first edit.
    let first = if body.is_empty() { "temporary" } else { body };
    session
        .apply(
            session.snapshot(),
            Edit::Replace {
                range: 0..0,
                value: first,
            },
        )
        .expect("first edit");
    assert!(worker.serve_next(store));
    if body.is_empty() {
        session
            .apply(
                session.snapshot(),
                Edit::Replace {
                    range: 0..first.len(),
                    value: "",
                },
            )
            .expect("clear the text");
        assert!(worker.serve_next(store));
    }
    assert!(session.document().can_undo());
    worker.draft().expect("durable original")
}

fn choose_save_as(flow: &mut FileLifecycle, presenter: &Presenter, path: &Path) -> FileJob {
    flow.open_menu();
    let source = Document(presenter);
    let picker = flow
        .start_picker(FileKind::SaveAs, source)
        .expect("Save As");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, source, Ok::<_, ()>(Some(path.to_owned())))
    else {
        panic!("selected destination should start a job");
    };
    job
}

fn save_as(flow: &mut FileLifecycle, presenter: &mut Presenter, path: &Path) -> FileCompletion {
    let receipt = choose_save_as(flow, presenter, path).execute(Files::native(&[]));
    flow.deliver_document(receipt, presenter)
        .expect("deliver the current job")
}

fn first_checkpoint(drafts: &Path, id: DraftIdentity) -> PathBuf {
    drafts
        .join(format!("{:032x}", u128::from_be_bytes(*id.as_bytes())))
        .join("0000000000000001.draft")
}

fn assert_unsaved(presenter: &Presenter, exact: &str) {
    let details = presenter.file_details().expect("editable file details");
    assert!(details.identity.modified);
    assert_eq!(
        details.identity.name,
        Presenter::untitled()
            .file_identity()
            .expect("untitled")
            .name
    );
    assert!(details.path().is_none());
    assert!(details.open_target().is_none());
    assert!(!presenter.can_save());
    assert_eq!(
        presenter.draft().expect("Save As draft").text().as_bytes(),
        exact.as_bytes()
    );
}

fn assert_protected_close(presenter: &mut Presenter) {
    let request = presenter.request_close().expect("unsaved copy prompts");
    assert_eq!(
        Document(presenter).leave_save(request),
        Some(FileCommand::SaveAs)
    );
    let (_, _, path) = presenter.close_item(&request).expect("current request");
    assert!(path.is_none());
    assert!(!presenter.answer_close(&request, CloseAnswer::Cancel));
}

fn command(presenter: &mut Presenter, action: SourceCommand) {
    presenter
        .source_command(&presenter.source_input().expect("source"), action)
        .expect("source command");
}

fn verify_restored_save(name: &str, prefix: &'static str, body: &str, newline: &str) {
    let root = Folder::new(name);
    let drafts = root.0.join("drafts");
    let store = DraftStore::open(&drafts, 4).expect("draft store");
    let original = original(&store, prefix, body);
    let journal = first_checkpoint(&drafts, original);
    let before = fs::read(&journal).expect("original journal");
    let mtime = fs::metadata(&journal)
        .expect("journal metadata")
        .modified()
        .expect("mtime");
    let restored = store.restore(original).expect("restore");
    let mut worker = restored.worker;
    let copy_id = worker.draft().expect("durable recovered checkpoint");
    assert_ne!(copy_id, original);
    let mut presenter = Presenter::restored(restored.session);
    let exact = format!("{prefix}{body}");

    let other = DraftStore::open(&drafts, 4).expect("independent store handle");
    assert!(matches!(
        other.restore(copy_id),
        Err(RestoreError::Read(error)) if error.kind() == ErrorKind::WouldBlock
    ));
    let concurrent = other
        .restore(original)
        .expect("original lease is available");
    assert_eq!(concurrent.source, restored.source);
    assert_unsaved(&Presenter::restored(concurrent.session), &exact);
    drop(concurrent.worker);

    assert_unsaved(&presenter, &exact);
    let initial = presenter.present();
    assert!(initial.undo.activation.is_none());
    let Content::Source { redo, .. } = initial.content else {
        panic!("restored document should be editable Source");
    };
    assert!(redo.activation.is_none());
    assert_protected_close(&mut presenter);

    command(
        &mut presenter,
        SourceCommand::DocumentEdge(Direction::Next, false),
    );
    command(&mut presenter, SourceCommand::Newline);
    assert!(
        worker.serve_next(&store),
        "Presenter edits reach the recovered capture worker"
    );
    let edited = format!("{exact}{newline}");
    assert_unsaved(&presenter, &edited);
    command(&mut presenter, SourceCommand::Undo);
    assert!(
        worker.serve_next(&store),
        "Presenter Undo reaches the same worker"
    );
    assert_unsaved(&presenter, &exact);
    assert_protected_close(&mut presenter);

    let mut flow = FileLifecycle::default();
    assert!(matches!(
        flow.start_save(Document(&presenter)),
        Err(FileError::Stale)
    ));
    flow.open_menu();
    let source = Document(&presenter);
    let picker = flow
        .start_picker(FileKind::SaveAs, source)
        .expect("Save As");
    assert!(flow.picked(picker, source, Ok::<_, ()>(None)).is_none());
    assert!(matches!(flow.phase(), FilePhase::Idle));
    assert_unsaved(&presenter, &exact);
    assert_eq!(
        fs::read(&journal).expect("original after cancellation"),
        before
    );

    let refused = root.0.join("absent").join("refused.txt");
    assert!(matches!(
        save_as(&mut flow, &mut presenter, &refused),
        FileCompletion::Failed
    ));
    assert!(!refused.exists());
    assert_unsaved(&presenter, &exact);
    assert_eq!(fs::read(&journal).expect("original after refusal"), before);
    assert_protected_close(&mut presenter);

    let path = root.0.join("saved.txt");
    assert!(!path.exists());
    assert!(matches!(
        save_as(&mut flow, &mut presenter, &path),
        FileCompletion::Saved
    ));
    assert_eq!(fs::read(&path).expect("saved bytes"), exact.as_bytes());
    assert_eq!(presenter.destination(), Some(path.as_path()));
    assert!(presenter.can_save());
    assert!(!presenter.file_identity().expect("saved file").modified);
    assert!(presenter.request_close().is_none());
    command(&mut presenter, SourceCommand::Newline);
    assert!(worker.serve_next(&store), "capture continues after Save As");
    assert!(presenter.file_identity().expect("edited file").modified);
    assert!(presenter.request_close().is_some());
    assert_eq!(fs::read(path).expect("last saved bytes"), exact.as_bytes());

    drop((presenter, worker));
    let replayed = other.restore(copy_id).expect("recover the edited copy");
    assert_eq!(replayed.source.sequence, 4);
    assert_eq!(replayed.source.stopped, None);
    assert_unsaved(&Presenter::restored(replayed.session), &edited);
    assert!(first_checkpoint(&drafts, copy_id).is_file());
    assert_eq!(fs::read(&journal).expect("original after Save As"), before);
    assert_eq!(
        fs::metadata(journal)
            .expect("original metadata")
            .modified()
            .expect("mtime"),
        mtime
    );
}

#[test]
fn restored_bom_and_crlf_use_checked_save_as() {
    verify_restored_save("bom-crlf", "\u{feff}", "é\r\nline\r\n", "\r\n");
}

#[test]
fn restored_empty_copy_requires_save_as_even_after_undo() {
    verify_restored_save("empty", "", "", "\n");
}

#[test]
fn restored_first_save_as_requires_review_before_replacing_an_existing_file() {
    let root = Folder::new("existing-destination");
    let store = DraftStore::open(&root.0.join("drafts"), 4).expect("draft store");
    let original = original(&store, "\u{feff}", "recovered\r\n");
    let restored = store.restore(original).expect("restore");
    let mut presenter = Presenter::restored(restored.session);
    let exact = "\u{feff}recovered\r\n";
    let path = root.0.join("existing.txt");
    fs::write(&path, "original destination\n").expect("existing destination fixture");

    let mut flow = FileLifecycle::default();
    assert!(matches!(
        save_as(&mut flow, &mut presenter, &path),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("replacement review");
    assert!(review.can_replace());
    assert_eq!(review.path(), path);
    assert_eq!(review.disk(), Some("original destination\n"));
    assert_eq!(review.proposed(), exact);
    assert_eq!(
        fs::read(&path).expect("destination before confirmation"),
        b"original destination\n"
    );
    assert_unsaved(&presenter, exact);

    let replace = flow
        .confirm_replace(Document(&presenter))
        .expect("explicit replacement");
    assert!(matches!(
        flow.deliver_document(replace.execute(Files::native(&[])), &mut presenter),
        Some(FileCompletion::Saved)
    ));
    assert_eq!(
        fs::read(&path).expect("confirmed replacement"),
        exact.as_bytes()
    );
    assert_eq!(presenter.destination(), Some(path.as_path()));
    assert!(presenter.can_save());
    assert!(presenter.request_close().is_none());
}

#[test]
fn late_first_save_as_receipt_sets_only_the_written_baseline() {
    let root = Folder::new("late-receipt");
    let store = DraftStore::open(&root.0.join("drafts"), 4).expect("draft store");
    let original = original(&store, "\u{feff}", "recovered\r");
    let restored = store.restore(original).expect("restore");
    let mut worker = restored.worker;
    let mut presenter = Presenter::restored(restored.session);
    let exact = "\u{feff}recovered\r";
    let path = root.0.join("saved.txt");
    let mut flow = FileLifecycle::default();
    let Transition::Confirm(decision) = Decision::start(&mut presenter, Continuation::Close) else {
        panic!("recovered copy needs a close decision");
    };
    let request = decision.request();
    assert_eq!(
        Document(&presenter).leave_save(request),
        Some(FileCommand::SaveAs)
    );
    flow.set_decision(decision);
    let receipt = choose_save_as(&mut flow, &presenter, &path).execute(Files::native(&[]));

    command(
        &mut presenter,
        SourceCommand::DocumentEdge(Direction::Next, false),
    );
    command(&mut presenter, SourceCommand::Newline);
    assert!(worker.serve_next(&store));
    let edited = "\u{feff}recovered\r\r";
    assert!(presenter.file_identity().expect("unsaved copy").modified);
    assert!(presenter.destination().is_none());
    assert!(!presenter.can_save());
    assert!(matches!(
        flow.deliver_document(receipt, &mut presenter),
        Some(FileCompletion::Failed)
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Stale,
            ..
        }
    ));
    assert_eq!(fs::read(&path).expect("written revision"), exact.as_bytes());
    assert_eq!(presenter.destination(), Some(path.as_path()));
    assert!(presenter.can_save());
    assert!(presenter.file_identity().expect("later edit").modified);
    let pending = flow.take_decision().expect("close did not proceed");
    assert!(matches!(
        pending.answer(&mut presenter, request, CloseAnswer::Cancel),
        Transition::Stay
    ));
    assert_eq!(presenter.draft().expect("newer draft").text(), edited);

    command(&mut presenter, SourceCommand::Undo);
    assert!(worker.serve_next(&store));
    assert_eq!(presenter.draft().expect("undone draft").text(), exact);
    assert!(!presenter.file_identity().expect("saved baseline").modified);
    assert!(presenter.request_close().is_none());
}
