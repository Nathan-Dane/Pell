use pell_views::{
    operations::{
        Continuation, CreateReceipt, Decision, FileDelivery, FileError, FileJob, FileOutcome,
        FileSource::{self, Document},
        Picker, Transition,
    },
    presentation::{
        CloseAnswer::{Cancel, Discard},
        Inspection, Presenter, ReadError, SourceCommand, SourcePage, SourceSpan,
        files::{Files, Opened, labels},
    },
};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};

const FILES: Files = Files {
    inspect: |path| {
        Inspection::new(move |_| {
            if path == Path::new("missing") {
                return Err(ReadError::Failed);
            }
            Ok(SourcePage {
                offset: 0,
                more: true,
                spans: vec![SourceSpan::Text(path.display().to_string())],
                editable: None,
            })
        })
    },
    save_new: |path, text| {
        assert_eq!(text, "original");
        if path == Path::new("taken") {
            return Err(ErrorKind::AlreadyExists.into());
        }
        assert_eq!(path, Path::new("fresh"));
        Ok(())
    },
};

fn job(id: u64, source: FileSource<'_>, save: bool, path: &str) -> FileJob {
    Picker::start(id, source, save)
        .expect("picker")
        .picked(id, source, Ok::<_, ()>(Some(path.into())))
        .expect("current")
        .expect("selection")
}

fn note(text: &str) -> Presenter {
    let mut p = Presenter::untitled();
    p.insert_source(&p.source_input().expect("input"), None, text)
        .expect("type");
    p
}

fn receipt(delivery: FileDelivery, id: u64, path: &str, p: &Presenter) -> CreateReceipt {
    let Some(Ok(FileOutcome::Written(receipt))) =
        delivery.finish(id, Some(Path::new(path)), Document(p))
    else {
        panic!("expected successful create")
    };
    receipt
}

fn open(p: &mut Presenter) -> Decision {
    let next = Continuation::Open(Opened::Editable(note("replacement")));
    let Transition::Confirm(decision) = Decision::start(p, next) else {
        panic!("dirty document must prompt");
    };
    assert_eq!(decision.warning(), labels::REPLACE);
    decision
}

#[test]
fn canceled_open_cannot_supply_a_later_new_at_the_same_revision() {
    let mut p = note("original");
    let decision = open(&mut p);
    let old = decision.request();
    assert!(matches!(
        decision.answer(&mut p, old, Cancel),
        Transition::Stay
    ));
    assert_eq!(p.source_input().expect("input").text, "original");
    let Transition::Confirm(new) = Decision::start(&mut p, Continuation::New) else {
        panic!("still dirty");
    };
    let request = new.request();
    let Transition::Confirm(new) = new.answer(&mut p, old, Discard) else {
        panic!("late discard must leave New pending");
    };
    assert!(matches!(
        new.answer(&mut p, request, Discard),
        Transition::Proceed(Continuation::New)
    ));
    assert!(!p.answer_new(&request, Discard));
}

#[test]
fn repeated_close_and_foreign_reply_preserve_open_until_save_succeeds() {
    let mut p = note("original");
    let mut other = note("other");
    let replacement = note("replacement");
    let expected = replacement.draft().expect("expected session");
    let other_copy = note("replacement").draft().expect("different session");
    let Transition::Confirm(decision) =
        Decision::start(&mut p, Continuation::Open(Opened::Editable(replacement)))
    else {
        panic!("dirty document must prompt");
    };
    let request = decision.request();
    assert!(matches!(
        Decision::start(&mut p, Continuation::Close),
        Transition::Stay
    ));
    assert!(p.pending_close() == Some(request));
    other.request_new().expect("other decision");
    let Transition::Confirm(decision) = decision.answer(&mut other, request, Discard) else {
        panic!("wrong session");
    };
    let wrong = other.draft().expect("other draft");
    let Transition::Confirm(decision) = decision.saved(&mut p, wrong, "wrong".into()) else {
        panic!("wrong draft");
    };
    assert!(p.destination().is_none());
    let draft = p.draft().expect("retry");
    let Transition::Proceed(Continuation::Open(Opened::Editable(next))) =
        decision.saved(&mut p, draft, "original.txt".into())
    else {
        panic!("save must resume Open");
    };
    assert!(next.accepts_draft(&expected));
    assert!(!next.accepts_draft(&other_copy));
    assert_eq!(next.source_input().expect("input").text, "replacement");
    assert!(p.pending_close().is_none());
}

#[test]
fn changed_source_refuses_discard() {
    let mut p = note("original");
    let decision = open(&mut p);
    let request = decision.request();
    p.source_command(&p.source_input().expect("input"), SourceCommand::Undo)
        .expect("undo");
    assert!(matches!(
        decision.answer(&mut p, request, Discard),
        Transition::Stay
    ));
    assert!(p.pending_close().is_none());
}

#[test]
fn an_open_cannot_be_rebuilt_as_new_or_close() {
    let mut p = note("original");
    let decision = open(&mut p);
    let request = decision.request();
    assert!(!p.answer_new(&request, Discard));
    assert!(!p.answer_close(&request, Discard));
    assert!(Decision::at_launch(&mut p).is_none());
    assert!(p.pending_close().is_none());
    assert_eq!(p.source_input().expect("current").text, "original");
    assert!(matches!(
        decision.answer(&mut p, request, Discard),
        Transition::Confirm(_)
    ));
    assert!(p.request_close().is_some());
}

#[test]
fn launch_preserves_the_presenters_pending_destination() {
    for new in [false, true] {
        let mut p = note("original");
        let request = if new {
            p.request_new()
        } else {
            p.request_close()
        }
        .expect("dirty");
        let decision = Decision::at_launch(&mut p).expect("launch prompt");
        assert!(matches!(
            (new, decision.answer(&mut p, request, Discard)),
            (true, Transition::Proceed(Continuation::New))
                | (false, Transition::Proceed(Continuation::Close))
        ));
    }
}

#[test]
fn canceled_superseded_and_foreign_pickers_cannot_dispatch() {
    let p = note("original");
    let other = note("original");
    let selected = Ok::<_, ()>(Some(PathBuf::from("fresh")));
    for save in [false, true] {
        let start = || Picker::start(1, Document(&p), save).expect("picker");
        assert!(start().picked(1, Document(&p), Ok::<_, ()>(None)).is_none());
        assert!(start().picked(2, Document(&p), selected.clone()).is_none());
        assert!(
            start()
                .picked(1, Document(&other), selected.clone())
                .is_none()
        );
    }
}

#[test]
fn reverse_reads_keep_only_the_selected_destination_and_generation() {
    let p = note("original");
    let source = Document(&p);
    let old = job(1, source, false, "old");
    let new = job(2, source, false, "new");
    let path = Some(Path::new("new"));
    let Some(Ok(FileOutcome::Read(Opened::ReadOnly(i)))) =
        new.execute(FILES).finish(2, path, source)
    else {
        panic!("current read")
    };
    assert_eq!(i.present().spans, &[SourceSpan::Text("new".into())]);
    assert!(old.execute(FILES).finish(2, path, source).is_none());
    assert!(matches!(
        job(3, source, false, "old")
            .execute(FILES)
            .finish(3, path, source),
        Some(Err(FileError::Stale))
    ));
    assert!(matches!(
        job(4, source, false, "missing").execute(FILES).finish(
            4,
            Some(Path::new("missing")),
            source
        ),
        Some(Err(FileError::Read))
    ));
    assert!(p.pending_close().is_none());
}

#[test]
fn foreign_delivery_and_stale_picker_are_rejected_for_reads_and_creates() {
    for save in [false, true] {
        let mut p = note("original");
        let other = note("original");
        let path = Some(Path::new("fresh"));
        let foreign = job(1, Document(&p), save, "fresh").execute(FILES);
        assert!(matches!(
            foreign.finish(1, path, Document(&other)),
            Some(Err(FileError::Stale))
        ));
        let picker = Picker::start(2, Document(&p), save).expect("picker");
        let late = job(3, Document(&p), save, "fresh").execute(FILES);
        p.insert_source(&p.source_input().expect("input"), None, "!")
            .expect("edit");
        assert!(
            picker
                .picked(2, Document(&p), Ok::<_, ()>(Some("fresh".into())))
                .is_none()
        );
        if save {
            let written = receipt(late, 3, "fresh", &p);
            let mut foreign = note("original!");
            assert!(!written.record(&mut foreign));
            assert!(foreign.destination().is_none());
        } else {
            assert!(matches!(
                late.finish(3, path, Document(&p)),
                Some(Err(FileError::Stale))
            ));
        }
        assert!(p.destination().is_none());
        assert!(p.file_identity().expect("note").modified);
    }
}

#[test]
fn paging_retires_both_picker_and_in_flight_read() {
    let mut i = (FILES.inspect)("first".into());
    let read = i.take_read().expect("initial").execute();
    assert!(i.deliver(read));
    let page = FileSource::Inspection(&i);
    assert!(Picker::start(1, page, true).is_none());
    let picker = Picker::start(1, page, false).expect("open");
    let read = job(2, page, false, "new").execute(FILES);
    let failed = job(3, page, false, "missing").execute(FILES);
    i.activate(i.present().navigation[1].activation.expect("next"));
    let next = FileSource::Inspection(&i);
    assert!(
        picker
            .picked(1, next, Ok::<_, ()>(Some("new".into())))
            .is_none()
    );
    assert!(matches!(
        failed.finish(3, Some(Path::new("missing")), next),
        Some(Err(FileError::Stale))
    ));
    assert!(matches!(
        read.finish(2, Some(Path::new("new")), next),
        Some(Err(FileError::Stale))
    ));
}

#[test]
fn replaced_open_at_the_same_revision_keeps_the_write_but_requires_a_new_answer() {
    let mut p = note("original");
    let decision = open(&mut p);
    let request = decision.request();
    let picker = Picker::start(1, Document(&p), true).expect("save");
    let written = job(2, Document(&p), true, "fresh").execute(FILES);
    assert!(matches!(
        decision.answer(&mut p, request, Cancel),
        Transition::Stay
    ));
    let next = open(&mut p);
    assert!(
        picker
            .picked(1, Document(&p), Ok::<_, ()>(Some("fresh".into())))
            .is_none()
    );
    let written = receipt(written, 2, "fresh", &p);
    let request = next.request();
    assert!(matches!(
        next.written(&mut p, written),
        Transition::Confirm(_)
    ));
    assert!(p.pending_close() == Some(request));
    assert_eq!(p.destination(), Some(Path::new("fresh")));
    assert!(!p.file_identity().expect("note").modified);
}

#[test]
fn revision_twelve_written_before_edit_thirteen_sets_only_the_body_baseline() {
    let files = Files {
        inspect: |_| {
            Inspection::new(|_| {
                Ok(SourcePage {
                    offset: 0,
                    more: false,
                    spans: vec![SourceSpan::Text("\u{feff}start".into())],
                    editable: Some(("\u{feff}".as_bytes(), "start".into())),
                })
            })
        },
        save_new: |path, text| {
            assert_eq!(path, Path::new("fresh"));
            assert_eq!(text, "\u{feff}\u{feff}123456789ab");
            Ok(())
        },
    };
    for next in [
        Continuation::Close,
        Continuation::New,
        Continuation::Open(Opened::Editable(note("replacement"))),
    ] {
        let Some(Opened::Editable(mut p)) = files.open("source".into()) else {
            panic!("editable BOM source")
        };
        p.source_command(&p.source_input().expect("input"), SourceCommand::SelectAll)
            .expect("select");
        for ch in "\u{feff}123456789ab".chars() {
            p.insert_source(&p.source_input().expect("input"), None, &ch.to_string())
                .expect("type");
        }
        let Transition::Confirm(decision) = Decision::start(&mut p, next) else {
            panic!("dirty document")
        };
        let request = decision.request();
        let delivery = job(1, Document(&p), true, "fresh").execute(files);
        p.insert_source(&p.source_input().expect("input"), None, "!")
            .expect("later edit");
        let written = receipt(delivery, 1, "fresh", &p);
        let Transition::Confirm(decision) = decision.written(&mut p, written) else {
            panic!("stale save cannot leave")
        };
        assert_eq!(p.destination(), Some(Path::new("fresh")));
        assert_eq!(
            p.source_input().expect("input").text,
            "\u{feff}123456789ab!"
        );
        assert!(p.file_identity().expect("note").modified);
        assert!(matches!(
            decision.answer(&mut p, request, Discard),
            Transition::Stay
        ));
        p.source_command(&p.source_input().expect("input"), SourceCommand::Undo)
            .expect("undo");
        assert_eq!(
            p.draft().expect("draft").text(),
            "\u{feff}\u{feff}123456789ab"
        );
        assert!(!p.file_identity().expect("note").modified);
        assert!(p.request_close().is_none());
    }
}

#[test]
fn dispatch_order_survives_reverse_execution_and_window_id_restart() {
    let mut p = note("original");
    let files = Files {
        save_new: |_, _| Ok(()),
        ..FILES
    };
    let stale = p.draft().expect("before first create");
    let old = job(90, Document(&p), true, "old");
    let first = job(91, Document(&p), true, "first");
    let first = receipt(first.execute(files), 91, "first", &p);
    assert!(first.record(&mut p));
    assert!(!p.saved(stale, "stale".into()));
    assert_eq!(p.destination(), Some(Path::new("first")));
    p.insert_source(&p.source_input().expect("input"), None, "!")
        .expect("edit");
    let fresh = job(1, Document(&p), true, "new").execute(files);
    assert!(receipt(fresh, 1, "new", &p).record(&mut p));
    assert!(!receipt(old.execute(files), 90, "old", &p).record(&mut p));
    assert_eq!(p.destination(), Some(Path::new("new")));
    assert!(!p.file_identity().expect("note").modified);

    let pending = job(2, Document(&p), true, "pending").execute(files);
    let draft = p.draft().expect("current");
    assert!(p.saved(draft, "latest".into()));
    assert!(!receipt(pending, 2, "pending", &p).record(&mut p));
    assert_eq!(p.destination(), Some(Path::new("latest")));
}

#[test]
fn wrong_path_or_picker_generation_cannot_supply_a_receipt() {
    let p = note("original");
    let source = Document(&p);
    let wrong = job(1, source, true, "fresh").execute(FILES);
    assert!(matches!(
        wrong.finish(1, Some(Path::new("other")), source),
        Some(Err(FileError::Stale))
    ));
    let old = job(2, source, true, "fresh").execute(FILES);
    assert!(old.finish(3, Some(Path::new("fresh")), source).is_none());
    assert!(p.destination().is_none());
}

#[test]
fn failed_create_keeps_staged_open_for_a_fresh_retry() {
    let mut p = note("original");
    let decision = open(&mut p);
    let source = Document(&p);
    assert!(Picker::start(1, source, false).is_none());
    assert!(matches!(
        Picker::start(0, source, true)
            .expect("picker")
            .picked(0, source, Err(())),
        Some(Err(FileError::Write))
    ));
    let failed = job(1, source, true, "taken").execute(FILES);
    assert!(matches!(
        failed.finish(1, Some(Path::new("taken")), source),
        Some(Err(FileError::Exists))
    ));
    assert!(p.destination().is_none());
    assert!(p.pending_close() == Some(decision.request()));
    let retry = job(2, source, true, "fresh").execute(FILES);
    let written = receipt(retry, 2, "fresh", &p);
    assert!(matches!(
        decision.written(&mut p, written),
        Transition::Proceed(Continuation::Open(_))
    ));
    assert_eq!(p.destination(), Some(Path::new("fresh")));
}
