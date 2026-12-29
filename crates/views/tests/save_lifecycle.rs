use pell_views::{
    operations::{
        CloseCheck, ClosePoll, CloseRefusal, CloseScope, CloseWork, Continuation, Decision,
        FileCommand, FileCompletion, FileError, FileJob, FileKind, FileLifecycle, FilePhase,
        FileSource, FileSource::Document, OpenId, OpenResult, OpenWork, PickerCompletion,
        SaveCause, Transition,
    },
    presentation::{
        CloseAnswer, Inspection, Presenter, ReadError, SourceCommand, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files, Opened, labels},
    },
    window::{Screen, Shift, WindowSessions},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const BOM: &str = "\u{feff}";
const INITIAL: &str = "\u{feff}original\r\n";

#[derive(Default)]
struct Disk {
    files: HashMap<PathBuf, (u64, String)>,
    generation: u64,
    writes: usize,
    deny: bool,
    unsettled: bool,
    deny_probe: bool,
    deny_identity: bool,
}

impl Disk {
    fn install(&mut self, path: &Path, text: &str) -> DiskVersion {
        self.generation += 1;
        self.files
            .insert(path.to_owned(), (self.generation, text.into()));
        DiskVersion::fixture(text, self.generation)
    }

    fn receipt(&self, version: DiskVersion) -> DiskVersion {
        if self.unsettled {
            return version;
        }
        DiskVersion::settled_fixture(version.text(), *version.generation().expect("fixture"))
    }

    fn probe(&self, path: &Path) -> io::Result<DiskVersion> {
        if self.deny_probe {
            return Err(ErrorKind::PermissionDenied.into());
        }
        let (generation, text) = self.files.get(path).ok_or(ErrorKind::NotFound)?;
        Ok(DiskVersion::fixture(text.clone(), *generation))
    }
}

thread_local! {
    static DISK: RefCell<Disk> = RefCell::default();
}

fn disk_path(path: &Path) -> &Path {
    if path == Path::new("BOUND") {
        Path::new("bound")
    } else {
        path
    }
}

fn proposed_text((prefix, content): (&str, &pell_actions::TextSnapshot)) -> String {
    let mut text = prefix.to_owned();
    text.extend(content.chunks(0..content.len_bytes()).expect("full draft"));
    text
}

const FILES: Files = Files {
    formats: &[],
    inspect: |_| {
        Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                more: false,
                spans: vec![SourceSpan::Text(INITIAL.into())],
                editable: Some((BOM.as_bytes(), "original\r\n".into())),
            })
        })
    },
    checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
        same_object: |v, path| {
            DISK.with_borrow(|disk| {
                Ok(disk
                    .files
                    .get(path)
                    .is_some_and(|(id, _)| Some(id) == v.generation()))
            })
        },
        same_destination: |bound, selected| {
            DISK.with_borrow(|disk| {
                if disk.deny_identity {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                Ok(bound.as_os_str().eq_ignore_ascii_case(selected.as_os_str()))
            })
        },
        probe: |path| DISK.with_borrow(|disk| disk.probe(disk_path(path))),
        create: |path, parts| {
            let path = disk_path(path);
            DISK.with_borrow_mut(|disk| {
                if disk.files.contains_key(path) {
                    return Err(ErrorKind::AlreadyExists.into());
                }
                disk.writes += 1;
                let created = disk.install(path, &proposed_text(parts));
                Ok(disk.receipt(created))
            })
        },
        replace: |path, expected, parts| {
            let path = disk_path(path);
            DISK.with_borrow_mut(|disk| {
                let current = disk.probe(path)?;
                if disk.deny {
                    return Err(ErrorKind::PermissionDenied.into());
                }
                if current.generation() != expected.generation()
                    || current.text() != expected.text()
                {
                    return Err(ErrorKind::AlreadyExists.into());
                }
                let proposed = proposed_text(parts);
                if current.text() == proposed {
                    return Ok(disk.receipt(current));
                }
                disk.writes += 1;
                let replaced = disk.install(path, &proposed);
                Ok(disk.receipt(replaced))
            })
        },
    }),
};

fn install(path: &str, text: &str) {
    DISK.with_borrow_mut(|disk| {
        disk.install(Path::new(path), text);
    });
}

fn opened() -> Presenter {
    DISK.set(Disk::default());
    install("bound", INITIAL);
    let Some(Opened::Editable(p)) = FILES.open("bound".into()) else {
        panic!("matched inspection and probe should open editable");
    };
    assert!(p.can_save());
    p
}

fn insert(p: &mut Presenter, text: &str) {
    p.insert_source(&p.source_input().expect("source"), None, text)
        .expect("insert");
}

fn save(flow: &mut FileLifecycle, p: &Presenter) -> FileJob {
    flow.open_menu();
    flow.start_save(Document(p)).expect("authorized save")
}

fn select(flow: &mut FileLifecycle, p: &Presenter, path: &str) -> FileJob {
    let source = Document(p);
    let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, source, Ok::<_, ()>(Some(path.into())))
    else {
        panic!("expected save job");
    };
    job
}

fn failure(flow: &FileLifecycle) -> Option<FileError> {
    match flow.phase() {
        FilePhase::Failed { error, .. } => Some(*error),
        _ => None,
    }
}

fn on_disk(path: &str) -> Option<String> {
    DISK.with_borrow(|disk| Some(disk.files.get(Path::new(path))?.1.clone()))
}

fn finish(flow: &mut FileLifecycle, p: &mut Presenter, job: FileJob) -> FileCompletion {
    flow.deliver_document(job.execute(FILES), p)
        .expect("matching delivery")
}

#[test]
fn open_requires_exact_bytes_including_bom_and_keeps_edit_copy() {
    for version in [None, Some("original\r\n"), Some("\u{feff}changed\r\n")] {
        DISK.set(Disk::default());
        if let Some(text) = version {
            install("bound", text);
        }
        let Some(Opened::ReadOnly(mut inspection)) = FILES.open("bound".into()) else {
            panic!("uncertain versions must open in inspection");
        };
        let (offer, _) = inspection.present().edit_copy.expect("safe copy");
        let p = inspection
            .promote(offer.activation.expect("copy activation"))
            .expect("temporary copy");
        assert!(!p.can_save());
        assert_eq!(p.destination(), None);
        assert_eq!(p.draft().expect("copy bytes").text(), INITIAL);
    }
}

#[test]
fn a_refused_probe_says_why_and_still_offers_the_text_it_read() {
    type Probe = fn(&Path) -> io::Result<DiskVersion>;
    const NOT_WRITABLE: &str = "Read-only. This file is not writable now.";
    const UNSUPPORTED: &str = "Read-only. The path may use a link, or the file may have";
    const LOCATION: &str = "Read-only. Pell cannot save to this kind of path.";
    const CHANGED: &str = "Read-only. The file changed or moved while it was opening.";
    const UNCHECKED: &str = "Read-only. Pell could not check this file for saving.";
    let cases: [(Probe, &str); 10] = [
        (|_| Err(ErrorKind::PermissionDenied.into()), NOT_WRITABLE),
        (|_| Err(ErrorKind::ReadOnlyFilesystem.into()), NOT_WRITABLE),
        (|_| Err(ErrorKind::Unsupported.into()), UNSUPPORTED),
        (|_| Err(ErrorKind::InvalidInput.into()), LOCATION),
        (|_| Err(ErrorKind::AlreadyExists.into()), CHANGED),
        (|_| Err(ErrorKind::NotFound.into()), CHANGED),
        (|_| Ok(DiskVersion::fixture("original\r\n", 1)), CHANGED),
        // Unreadable text has more than one cause.
        (|_| Err(ErrorKind::InvalidData.into()), UNCHECKED),
        (|_| Err(io::Error::other("unknown")), UNCHECKED),
        // The system reports an invalid argument. No rule rejected the path.
        (
            |_| {
                let code = if cfg!(windows) { 87 } else { 22 };
                let error = io::Error::from_raw_os_error(code);
                assert_eq!(error.kind(), ErrorKind::InvalidInput);
                Err(error)
            },
            UNCHECKED,
        ),
    ];
    for (probe, reason) in cases {
        DISK.set(Disk::default());
        let mut files = FILES;
        let CheckedFiles::Fixture(ref mut checked) = files.checked else {
            unreachable!()
        };
        checked.probe = probe;
        let Some(Opened::ReadOnly(mut inspection)) = files.open("bound".into()) else {
            panic!("{reason}");
        };
        let [.., writing] = inspection.file_facts();
        assert_eq!(writing.label, "Writing");
        assert!(writing.value.starts_with(reason), "{}", writing.value);
        assert!(writing.value.contains("copy"), "{}", writing.value);
        let (offer, _) = inspection.present().edit_copy.expect("safe copy");
        let mut p = inspection
            .promote(offer.activation.expect("copy activation"))
            .expect("temporary copy");
        assert_eq!(p.draft().expect("shown bytes").text(), INITIAL);
        insert(&mut p, "edit ");
        assert!(!p.can_save());
        assert_eq!(p.destination(), None);
        assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
    }
}

#[test]
fn text_without_a_copy_keeps_its_own_reason_and_is_never_probed() {
    type Inspect = fn(PathBuf) -> Inspection;
    fn page(span: SourceSpan, more: bool) -> Inspection {
        let mut span = Some(span);
        Inspection::new(move |_| {
            Ok(SourcePage {
                offset: 0,
                more,
                spans: vec![span.take().expect("one read")],
                editable: None,
            })
        })
    }
    fn raw(_: PathBuf) -> Inspection {
        page(SourceSpan::Raw(vec![0xff]), false)
    }
    fn paged(_: PathBuf) -> Inspection {
        page(SourceSpan::Text("a".into()), true)
    }
    let cases: [(Inspect, &str); 2] = [
        (raw, "Read-only. This page contains raw bytes."),
        (
            paged,
            "Read-only. Editing needs complete, supported text within the limit.",
        ),
    ];
    for (inspect, reason) in cases {
        let mut files = Files { inspect, ..FILES };
        let CheckedFiles::Fixture(ref mut checked) = files.checked else {
            unreachable!()
        };
        checked.probe = |_| panic!("there is nothing to edit");
        let Some(Opened::ReadOnly(inspection)) = files.open("bound".into()) else {
            panic!("{reason}");
        };
        assert!(inspection.present().edit_copy.is_none());
        let [.., writing] = inspection.file_facts();
        assert_eq!(writing.value, reason);
    }
}

#[test]
fn a_comparison_of_matching_texts_says_so() {
    // The same bytes in another file, before any edit.
    let mut p = opened();
    let mut flow = FileLifecycle::default();
    install("bound", INITIAL);
    let job = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("comparison");
    assert_eq!(review.disk(), Some(review.proposed()));
    assert!(!review.can_replace());
    assert_eq!(review.summary(), labels::CONFLICT_SAME_TEXT);
    flow.dismiss();

    // An edit makes the texts differ, so the usual explanation returns.
    insert(&mut p, "edit ");
    let draft = p.draft().expect("draft").text().to_owned();
    let job = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("comparison");
    assert_eq!(review.summary(), labels::CONFLICT);
    flow.dismiss();

    install("other", &draft);
    install("different", "outside");
    for (path, summary) in [
        ("other", labels::REPLACE_SAME_TEXT),
        ("different", labels::REPLACE_MESSAGE),
    ] {
        flow.open_menu();
        let job = select(&mut flow, &p, path);
        assert!(matches!(
            finish(&mut flow, &mut p, job),
            FileCompletion::Failed
        ));
        let review = flow.review().expect("replacement");
        assert!(review.can_replace());
        assert_eq!(review.summary(), summary);
        flow.dismiss();
    }
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn multichunk_open_and_save_preserve_exact_bytes_across_later_edits() {
    fn body() -> String {
        "🌱\r\nø\rb\n".repeat(1024) + "tail"
    }

    let files = Files {
        inspect: |_| {
            Inspection::new(|_| {
                let body = body();
                Ok(SourcePage {
                    offset: 0,
                    more: false,
                    spans: vec![SourceSpan::Text(format!("{BOM}{body}"))],
                    editable: Some((BOM.as_bytes(), body)),
                })
            })
        },
        ..FILES
    };
    DISK.set(Disk::default());
    let body = body();
    let initial = format!("{BOM}{body}");
    install("bound", &initial.replace("tail", "tall"));
    assert!(matches!(
        files.open("bound".into()),
        Some(Opened::ReadOnly(_))
    ));

    install("bound", &initial);
    let Some(Opened::Editable(mut p)) = files.open("bound".into()) else {
        panic!("exact disk bytes should open editable");
    };
    insert(&mut p, "first ");
    let expected = format!("{BOM}first {body}");
    let mut flow = FileLifecycle::default();
    let frozen = p.draft().expect("capture before edit");
    let job = save(&mut flow, &p);
    insert(&mut p, "later ");
    let first_read = frozen.text();
    assert_eq!(first_read, expected);
    assert!(std::ptr::eq(first_read, frozen.text()));
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Saved
    ));
    let written = DISK.with_borrow(|disk| disk.probe(Path::new("bound")).expect("saved version"));
    assert_eq!(written.text(), expected);
    assert_eq!(p.save_status(), labels::MODIFIED);
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo later edit");
    assert_eq!(p.draft().expect("restored draft").text(), expected);
    assert_eq!(p.save_status(), labels::CLEAN);
}

#[test]
fn mismatched_write_result_cannot_replace_the_baseline() {
    let mut p = opened();
    insert(&mut p, &"a🌱".repeat(1024));
    let mut flow = FileLifecycle::default();
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut checked) = files.checked else {
        unreachable!()
    };
    checked.replace = |_, _, parts| {
        let mut text = proposed_text(parts);
        assert_eq!(text.pop(), Some('\n'));
        text.push('!');
        Ok(DiskVersion::fixture(text, 0))
    };
    checked.create = |path, parts| {
        let mut text = proposed_text(parts);
        if path == Path::new("suffix") {
            text.push('!');
        } else {
            assert_eq!(text.remove(0), '\u{feff}');
        }
        Ok(DiskVersion::fixture(text, 0))
    };
    for path in ["bound", "suffix", "missing-prefix"] {
        flow.open_menu();
        let job = if path == "bound" {
            flow.start_save(Document(&p)).expect("direct save")
        } else {
            select(&mut flow, &p, path)
        };
        assert!(matches!(
            flow.deliver_document(job.execute(files), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert!(matches!(
            flow.phase(),
            FilePhase::Failed {
                error: FileError::Unclear(SaveCause::Other(ErrorKind::InvalidData)),
                ..
            }
        ));
        assert_eq!(p.destination(), Some(Path::new("bound")));
        assert_eq!(p.save_status(), labels::MODIFIED);
    }
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("restore opening bytes");
    assert!(p.needs_confirmation());
    assert!(!p.file_identity().expect("text").modified);
}

#[test]
fn modified_tracks_disjoint_overwrites_through_restoration_and_history() {
    let mut p = opened();
    for (offset, value, status) in [
        (0, "O", labels::MODIFIED),
        (7, "L", labels::MODIFIED),
        (7, "l", labels::MODIFIED),
        (0, "o", labels::CLEAN),
    ] {
        p.insert_source(
            &p.source_capture().expect("source"),
            Some(offset..offset + 1),
            value,
        )
        .expect("overwrite");
        assert_eq!(p.save_status(), status);
    }
    p.source_command(&p.source_capture().expect("source"), SourceCommand::Undo)
        .expect("undo restoration");
    assert_eq!(p.save_status(), labels::MODIFIED);
    p.source_command(&p.source_capture().expect("source"), SourceCommand::Redo)
        .expect("redo restoration");
    assert_eq!(p.save_status(), labels::CLEAN);
    assert!(p.request_close().is_none());
}

#[test]
fn late_save_keeps_the_second_bom_and_detects_same_length_edits() {
    let mut p = opened();
    assert_eq!(p.save_status(), labels::CLEAN);
    insert(&mut p, BOM);
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, &p);
    p.insert_source(&p.source_input().expect("source"), Some(1..2), "O")
        .expect("replace the first letter after the editable BOM");
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Saved
    ));
    let written = DISK.with_borrow(|disk| disk.probe(Path::new("bound")).expect("saved version"));
    assert_eq!(written.text(), format!("{BOM}{INITIAL}"));
    assert_eq!(p.save_status(), labels::MODIFIED);
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo same-length edit");
    assert_eq!(p.save_status(), labels::CLEAN);
    assert_eq!(p.draft().expect("restored draft").text(), written.text());
}

#[test]
fn late_save_invalidates_clean_comparison_without_a_new_edit() {
    let mut p = opened();
    p.insert_source(&p.source_input().expect("source"), Some(0..1), "O")
        .expect("capitalize");
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, &p);
    p.insert_source(&p.source_input().expect("source"), Some(0..1), "o")
        .expect("restore opening bytes");
    assert_eq!(p.save_status(), labels::CLEAN);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Saved
    ));
    assert_eq!(p.save_status(), labels::MODIFIED);
    p.source_command(&p.source_input().expect("source"), SourceCommand::SelectAll)
        .expect("select all");
    assert!(p.file_identity().expect("identity").modified);

    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("restore saved bytes");
    assert_eq!(p.save_status(), labels::CLEAN);
    p.source_command(&p.source_input().expect("source"), SourceCommand::SelectAll)
        .expect("select all");
    assert!(!p.file_identity().expect("identity").modified);
    assert!(p.request_close().is_none());
}

#[test]
fn unversioned_save_keeps_a_typed_bom_without_granting_direct_save() {
    let mut p = Presenter::untitled();
    insert(&mut p, INITIAL);
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = select(&mut flow, &p, "new");
    let delivery = job.execute(Files {
        checked: pell_actions::files::CheckedFiles::CreateOnly(|_, text| {
            assert_eq!(text, INITIAL);
            Ok(())
        }),
        ..FILES
    });
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Saved)
    ));
    assert!(!p.can_save());
    assert_eq!(p.save_status(), labels::CLEAN);
    insert(&mut p, "later");
    assert_eq!(p.save_status(), labels::MODIFIED);
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo later edit");
    assert_eq!(p.save_status(), labels::CLEAN);
}

#[test]
fn unchanged_save_checks_identity_and_blocks_same_path_save_as_after_conflict() {
    let mut p = opened();
    assert_eq!(p.present().notice, Some("No recovery"));
    let mut flow = FileLifecycle::default();
    let unchanged = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, unchanged),
        FileCompletion::Saved
    ));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
    assert_eq!(FileCommand::shortcut("s", false), Some(FileCommand::Save));
    assert_eq!(FileCommand::shortcut("s", true), Some(FileCommand::SaveAs));

    let replaced = save(&mut flow, &p);
    flow.dismiss();
    flow.open_menu();
    assert!(flow.phase().is_busy());
    assert!(matches!(
        flow.start_save(Document(&p)),
        Err(FileError::Stale)
    ));
    assert!(flow.start_picker(FileKind::SaveAs, Document(&p)).is_none());
    install("bound", INITIAL);
    assert!(matches!(
        finish(&mut flow, &mut p, replaced),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("identity conflict");
    assert_eq!(review.disk(), Some(INITIAL));
    assert_eq!(review.proposed(), INITIAL);
    assert!(!review.can_replace());

    flow.dismiss();
    insert(&mut p, "new ");
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
    assert_eq!(p.save_status(), labels::DISK_CHANGED);
    // Document details reads the note and leaves the warning for its card.
    assert!(p.document_facts().is_some());
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
    flow.open_menu();
    let same = select(&mut flow, &p, "bound");
    assert!(matches!(
        finish(&mut flow, &mut p, same),
        FileCompletion::Failed
    ));
    assert!(flow.confirm_replace(Document(&p)).is_none());
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);

    let fresh = select(&mut flow, &p, "fresh");
    assert!(matches!(
        finish(&mut flow, &mut p, fresh),
        FileCompletion::Saved
    ));
    assert_eq!(p.disk_warning(), None);
    assert_eq!(p.destination(), Some(Path::new("fresh")));
    assert_eq!(p.save_status(), labels::CLEAN);
}

#[test]
fn confirmation_is_version_bound_and_cancel_restores_the_comparison() {
    let mut p = opened();
    insert(&mut p, "edit ");
    let mut flow = FileLifecycle::default();
    install("other", "other bytes");
    flow.open_menu();
    let existing = select(&mut flow, &p, "other");
    assert!(matches!(
        finish(&mut flow, &mut p, existing),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("existing destination");
    assert!(review.can_replace());
    assert_eq!(review.path(), Path::new("other"));
    assert_eq!(review.disk(), Some("other bytes"));
    assert_eq!(review.proposed(), p.draft().expect("draft").text());

    let previous_generation = flow.generation();
    let picker = flow
        .start_picker(FileKind::SaveAs, Document(&p))
        .expect("another path");
    assert!(
        flow.picked(picker, Document(&p), Ok::<_, ()>(None))
            .is_none()
    );
    assert_ne!(flow.generation(), previous_generation);
    let replace = flow
        .confirm_replace(Document(&p))
        .expect("explicit replacement");
    DISK.with_borrow_mut(|disk| disk.files.remove(Path::new("other")));
    assert!(matches!(
        finish(&mut flow, &mut p, replace),
        FileCompletion::Failed
    ));
    assert_eq!(failure(&flow), Some(FileError::Missing));
    let review = flow.review().expect("deletion comparison");
    assert!(review.is_missing());
    assert_eq!(review.disk(), None);
    assert_eq!(p.destination(), Some(Path::new("bound")));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);

    assert_eq!(p.disk_warning(), None);

    install("other", "a new file");
    let retry = select(&mut flow, &p, "other");
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Failed
    ));
    assert_eq!(
        flow.review().expect("new review").disk(),
        Some("a new file")
    );
    let replace = flow
        .confirm_replace(Document(&p))
        .expect("fresh confirmation");
    assert!(matches!(
        finish(&mut flow, &mut p, replace),
        FileCompletion::Saved
    ));
    assert_eq!(p.destination(), Some(Path::new("other")));
    assert_eq!(p.disk_warning(), None);
}

#[test]
fn late_receipt_during_composition_updates_the_baseline_without_closing() {
    for unsettled in [false, true] {
        let mut p = opened();
        DISK.with_borrow_mut(|d| d.unsettled = unsettled);
        let status = if unsettled {
            labels::CHECK_SAVE
        } else {
            labels::CLEAN
        };
        insert(&mut p, "X");
        let mut flow = FileLifecycle::default();
        let Transition::Confirm(decision) = Decision::start(&mut p, Continuation::Close) else {
            panic!("pending close");
        };
        let request = decision.request();
        flow.set_decision(decision);
        let receipt = save(&mut flow, &p).execute(FILES);
        let before = p.source_capture().expect("committed target");
        let counts = p.status_metrics().expect("committed counts");
        assert_eq!(counts.document.words, 1);
        assert_eq!(p.save_status(), labels::MODIFIED);

        // Only the mark changes. The committed revision still matches the receipt.
        p.mark_source(&before, Some(0..1), "日 ", None)
            .expect("start composition");
        let marked = p.source_capture().expect("composing target");
        assert!(matches!(
            flow.deliver_document(receipt, &mut p),
            Some(FileCompletion::Failed)
        ));
        let written =
            DISK.with_borrow(|disk| disk.probe(Path::new("bound")).expect("saved version"));
        assert_eq!(written.text(), format!("{BOM}Xoriginal\r\n"));
        assert_eq!(p.save_status(), status);
        assert_eq!(p.status_metrics(), Some(counts));
        assert!(matches!(p.draft(), Err(pell_actions::Rejection::Stale)));
        assert_eq!(p.source_input().expect("marked").text, "日 original\r\n");
        assert_eq!(
            p.cancel_source(&before),
            Err(pell_actions::Rejection::Stale)
        );

        assert!(flow.decision().is_none() && p.pending_close().is_none());
        assert!(!p.answer_close(&request, CloseAnswer::Discard));
        assert_eq!(failure(&flow), Some(FileError::Stale));
        assert_eq!(p.needs_confirmation(), unsettled);
        p.unmark_source(&marked).expect("commit preserved mark");
        assert_eq!(p.status_metrics().expect("edited").document.words, 2);
        assert_eq!(p.save_status(), labels::MODIFIED);
        p.source_command(&p.source_capture().expect("source"), SourceCommand::Undo)
            .expect("undo composition");
        assert_eq!(p.status_metrics(), Some(counts));
        assert_eq!(p.save_status(), status);
        assert_eq!(p.draft().expect("restored draft").text(), written.text());
    }
}

#[test]
fn permission_failure_keeps_new_but_late_success_ends_it_and_preserves_undo() {
    let mut p = opened();
    insert(&mut p, "first ");
    let mut flow = FileLifecycle::default();
    let Transition::Confirm(decision) = Decision::start(&mut p, Continuation::New) else {
        panic!("pending New");
    };
    let request = decision.request();
    flow.set_decision(decision);

    let denied = save(&mut flow, &p);
    DISK.with_borrow_mut(|disk| disk.deny = true);
    assert!(matches!(
        finish(&mut flow, &mut p, denied),
        FileCompletion::Failed
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Denied,
            ..
        }
    ));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
    assert_eq!(p.disk_warning(), None);
    assert!(flow.decision().expect("preserved New").request() == request);

    DISK.with_borrow_mut(|disk| disk.deny = false);
    let captured = p.draft().expect("captured bytes").text().to_owned();
    let retry = save(&mut flow, &p);
    insert(&mut p, "later ");
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Failed
    ));
    assert!(flow.decision().is_none() && p.pending_close().is_none());
    assert!(!p.answer_new(&request, CloseAnswer::Discard));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert_eq!(p.save_status(), labels::MODIFIED);
    assert!(p.needs_confirmation());
    let written = DISK.with_borrow(|disk| disk.probe(Path::new("bound")).expect("saved version"));
    assert_eq!(written.text(), captured);
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(p.save_status(), labels::CLEAN);
}
#[test]
fn replacing_a_review_requires_its_revision_and_session() {
    let mut p = opened();
    insert(&mut p, "before review ");
    let mut flow = FileLifecycle::default();
    install("other", "other bytes");
    flow.open_menu();
    let existing = select(&mut flow, &p, "other");
    assert!(matches!(
        finish(&mut flow, &mut p, existing),
        FileCompletion::Failed
    ));

    let other_session = Presenter::untitled();
    assert!(flow.confirm_replace(Document(&other_session)).is_none());
    let picker = flow
        .start_picker(FileKind::SaveAs, Document(&p))
        .expect("alternate destination");
    insert(&mut p, "after review ");
    assert!(
        flow.picked(picker, Document(&p), Ok::<_, ()>(None))
            .is_none()
    );
    assert!(flow.review().is_none());
    assert!(flow.confirm_replace(Document(&p)).is_none());
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn aliased_save_as_never_refreshes_bound_authority() {
    let mut p = opened();
    insert(&mut p, "pending ");
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    install("bound", INITIAL);
    let initial_alias = select(&mut flow, &p, "BOUND");
    assert!(matches!(
        finish(&mut flow, &mut p, initial_alias),
        FileCompletion::Failed
    ));
    let replace = flow
        .confirm_replace(Document(&p))
        .expect("compare matching bytes");
    assert_eq!(replace.path(), Path::new("bound"));
    assert!(matches!(
        finish(&mut flow, &mut p, replace),
        FileCompletion::Failed
    ));
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));

    install("bound", "external");
    let alias = select(&mut flow, &p, "BOUND");
    assert!(matches!(
        finish(&mut flow, &mut p, alias),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("alias conflict");
    assert_eq!(review.disk(), Some("external"));
    assert!(!review.can_replace());
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn uncertain_alias_check_and_inaccessible_same_path_probe_are_retryable() {
    let mut p = opened();
    let mut flow = FileLifecycle::default();
    insert(&mut p, "pending ");
    flow.open_menu();
    let uncertain = select(&mut flow, &p, "BOUND");
    DISK.with_borrow_mut(|disk| disk.deny_identity = true);
    assert!(matches!(
        finish(&mut flow, &mut p, uncertain),
        FileCompletion::Failed
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Denied,
            ..
        }
    ));
    assert_eq!(p.disk_warning(), None);

    let denied = select(&mut flow, &p, "bound");
    DISK.with_borrow_mut(|disk| {
        disk.deny_identity = false;
        disk.deny_probe = true;
    });
    assert!(matches!(
        finish(&mut flow, &mut p, denied),
        FileCompletion::Failed
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Denied,
            ..
        }
    ));
    assert_eq!(p.disk_warning(), None);
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);

    DISK.with_borrow_mut(|disk| disk.deny_probe = false);
    let retry = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Saved
    ));
}

#[test]
fn a_save_reports_what_happened_on_disk_while_typing_continued() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Outside {
        Nothing,
        Replaced,
        Deleted,
        Denied,
    }
    use Outside::{Deleted, Denied, Nothing, Replaced};

    for (outside, error, warning) in [
        (Nothing, None, None),
        (
            Replaced,
            Some(FileError::Conflict),
            Some(labels::DISK_CHANGED),
        ),
        (
            Deleted,
            Some(FileError::Missing),
            Some(labels::DISK_MISSING),
        ),
        (Denied, Some(FileError::Denied), None),
    ] {
        let mut p = opened();
        insert(&mut p, "first ");
        let captured = p.draft().expect("captured").text().to_owned();
        let mut flow = FileLifecycle::default();
        let job = save(&mut flow, &p);
        insert(&mut p, "later ");
        let typed = p.draft().expect("typed").text().to_owned();
        let original = DISK.with_borrow(|disk| disk.files[Path::new("bound")].clone());
        match outside {
            Nothing => {}
            Replaced => install("bound", "outside"),
            Deleted => DISK.with_borrow_mut(|disk| {
                disk.files.remove(Path::new("bound"));
            }),
            Denied => DISK.with_borrow_mut(|disk| disk.deny = true),
        }
        let completion = finish(&mut flow, &mut p, job);
        assert_eq!(
            matches!(completion, FileCompletion::Saved),
            error.is_none(),
            "{outside:?}"
        );
        assert_eq!(failure(&flow), error, "{outside:?}");
        assert_eq!(p.disk_warning(), warning, "{outside:?}");
        assert_eq!(p.destination(), Some(Path::new("bound")));
        let expected = match outside {
            Nothing => Some(captured.as_str()),
            Replaced => Some("outside"),
            Deleted => None,
            Denied => Some(INITIAL),
        };
        assert_eq!(on_disk("bound").as_deref(), expected, "{outside:?}");
        let writes = usize::from(outside == Nothing);
        assert_eq!(DISK.with_borrow(|disk| disk.writes), writes);
        match flow.review() {
            Some(review) => {
                assert!(warning.is_some());
                assert!(!review.can_replace());
                assert_eq!(review.is_missing(), outside == Deleted);
                assert_eq!(review.disk(), expected);
                assert_eq!(review.proposed(), captured);
            }
            None => assert!(warning.is_none(), "{outside:?}"),
        }

        // The failure is not in history, and one Undo removes only the later edit.
        p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
            .expect("undo later edit");
        assert_eq!(p.draft().expect("undone").text(), captured);
        assert_eq!(p.disk_warning(), warning);
        assert_eq!(
            p.file_identity().expect("identity").modified,
            error.is_some()
        );
        p.source_command(&p.source_input().expect("source"), SourceCommand::Redo)
            .expect("redo later edit");

        // Save works again once the exact original is back within reach.
        if outside != Nothing {
            DISK.with_borrow_mut(|disk| {
                disk.deny = false;
                disk.files.insert("bound".into(), original);
            });
        }
        let retry = save(&mut flow, &p);
        assert!(matches!(
            finish(&mut flow, &mut p, retry),
            FileCompletion::Saved
        ));
        assert_eq!(on_disk("bound"), Some(typed), "{outside:?}");
        assert_eq!(p.disk_warning(), None);
        assert_eq!(p.save_status(), labels::CLEAN);
    }
}

#[test]
fn a_missing_original_is_created_again_only_by_save_as() {
    for appears in [false, true] {
        let mut p = opened();
        insert(&mut p, "edit ");
        let mut flow = FileLifecycle::default();
        DISK.with_borrow_mut(|disk| {
            let original = disk.files.remove(Path::new("bound")).expect("original");
            disk.files.insert("moved".into(), original);
        });
        for _ in 0..2 {
            let missing = save(&mut flow, &p);
            assert!(matches!(
                finish(&mut flow, &mut p, missing),
                FileCompletion::Failed
            ));
            assert_eq!(failure(&flow), Some(FileError::Missing));
            assert!(flow.review().expect("missing file").is_missing());
            assert!(flow.confirm_replace(Document(&p)).is_none());
            assert_eq!(p.save_status(), labels::DISK_MISSING);
            assert_eq!(
                p.file_details().expect("details").state(),
                labels::DISK_MISSING
            );
            assert_eq!(on_disk("bound"), None);
            assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
        }

        let mut files = FILES;
        if appears {
            let CheckedFiles::Fixture(ref mut checked) = files.checked else {
                unreachable!()
            };
            // Another program takes the name after the check and before creation.
            checked.create = |path, _| {
                DISK.with_borrow_mut(|disk| disk.install(path, "appeared"));
                Err(ErrorKind::AlreadyExists.into())
            };
        }
        let again = select(&mut flow, &p, "bound");
        let completion = flow
            .deliver_document(again.execute(files), &mut p)
            .expect("matching delivery");
        if appears {
            assert!(matches!(completion, FileCompletion::Failed));
            assert_eq!(failure(&flow), Some(FileError::Exists));
            assert!(flow.review().is_none());
            assert!(p.original_unavailable());
            assert_eq!(on_disk("bound").as_deref(), Some("appeared"));
        } else {
            assert!(matches!(completion, FileCompletion::Saved));
            assert_eq!(p.destination(), Some(Path::new("bound")));
            assert_eq!(p.disk_warning(), None);
            assert_eq!(p.save_status(), labels::CLEAN);
            let draft = p.draft().expect("saved").text().to_owned();
            assert_eq!(on_disk("bound"), Some(draft));
        }
        assert_eq!(DISK.with_borrow(|disk| disk.writes), usize::from(!appears));
        assert_eq!(on_disk("moved").as_deref(), Some(INITIAL));
    }
}

#[test]
fn the_close_question_saves_a_restored_original_and_refuses_a_changed_one() {
    for restored in [true, false] {
        let mut p = opened();
        insert(&mut p, "edit ");
        let draft = p.draft().expect("draft").text().to_owned();
        let mut flow = FileLifecycle::default();
        let original = DISK
            .with_borrow_mut(|disk| disk.files.remove(Path::new("bound")))
            .expect("original");
        let missing = save(&mut flow, &p);
        assert!(matches!(
            finish(&mut flow, &mut p, missing),
            FileCompletion::Failed
        ));
        flow.dismiss();
        let Transition::Confirm(decision) = Decision::start(&mut p, Continuation::Close) else {
            panic!("unsaved edits")
        };
        let request = decision.request();
        flow.set_decision(decision);
        assert_eq!(p.disk_warning(), Some(labels::DISK_MISSING));
        assert_eq!(Document(&p).leave_save(request), Some(FileCommand::Save));
        if restored {
            DISK.with_borrow_mut(|disk| disk.files.insert("bound".into(), original));
        } else {
            install("bound", INITIAL);
        }
        let job = save(&mut flow, &p);
        let completion = finish(&mut flow, &mut p, job);
        if restored {
            assert!(matches!(
                completion,
                FileCompletion::Proceed(Continuation::Close)
            ));
            assert_eq!(p.disk_warning(), None);
            assert_eq!(on_disk("bound"), Some(draft));
        } else {
            // An identical file is still not the one this note was saved to.
            assert!(matches!(completion, FileCompletion::Failed));
            assert_eq!(failure(&flow), Some(FileError::Conflict));
            assert!(!flow.review().expect("comparison").can_replace());
            assert!(p.pending_close() == Some(request));
            assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
            assert_eq!(on_disk("bound").as_deref(), Some(INITIAL));
        }
        assert_eq!(DISK.with_borrow(|disk| disk.writes), usize::from(restored));
    }
}

#[test]
fn a_file_without_comparable_text_is_not_reported_as_a_fault_in_the_draft() {
    let mut p = opened();
    insert(&mut p, "edit ");
    install("binary", "kept");
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut checked) = files.checked else {
        unreachable!()
    };
    checked.probe = |_| Err(ErrorKind::InvalidData.into());
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = select(&mut flow, &p, "binary");
    assert!(matches!(
        flow.deliver_document(job.execute(files), &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Unreadable));
    assert!(flow.review().is_none());
    assert_eq!(p.disk_warning(), None);
    assert_eq!(on_disk("binary").as_deref(), Some("kept"));

    // A draft that cannot be saved still says so.
    let mut invalid = FILES;
    let CheckedFiles::Fixture(ref mut checked) = invalid.checked else {
        unreachable!()
    };
    checked.create = |_, _| Err(ErrorKind::InvalidData.into());
    let job = select(&mut flow, &p, "fresh");
    assert!(matches!(
        flow.deliver_document(job.execute(invalid), &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Invalid));

    // The bound file had text when it opened, so this is a change to it.
    install("bound", "no longer text");
    let job = save(&mut flow, &p);
    assert!(matches!(
        flow.deliver_document(job.execute(files), &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Conflict));
    let review = flow.review().expect("changed file");
    assert_eq!(review.disk(), None);
    assert!(!review.is_missing() && !review.can_replace());
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
    assert_eq!(on_disk("bound").as_deref(), Some("no longer text"));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn a_destination_is_checked_when_the_picker_answers_and_not_when_it_opened() {
    // The open file is renamed while the picker is up, then a new name is chosen.
    let mut p = opened();
    insert(&mut p, "edit ");
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let start = |flow: &mut FileLifecycle, p: &Presenter| {
        flow.start_picker(FileKind::SaveAs, Document(p))
            .expect("picker")
    };
    let choose = |flow: &mut FileLifecycle, p: &mut Presenter, picker, path: &str| {
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, Document(p), Ok::<_, ()>(Some(path.into())))
        else {
            panic!("the draft has not changed")
        };
        finish(flow, p, job)
    };
    let picker = start(&mut flow, &p);
    DISK.with_borrow_mut(|disk| {
        let original = disk.files.remove(Path::new("bound")).expect("original");
        disk.files.insert("renamed".into(), original);
    });
    assert!(matches!(
        choose(&mut flow, &mut p, picker, "fresh"),
        FileCompletion::Saved
    ));
    assert_eq!(p.destination(), Some(Path::new("fresh")));
    assert_eq!(on_disk("renamed").as_deref(), Some(INITIAL));
    assert_eq!(on_disk("bound"), None);

    // The open file is replaced while the picker is up, then its name is chosen.
    insert(&mut p, "more ");
    flow.open_menu();
    let picker = start(&mut flow, &p);
    install("fresh", "outside");
    assert!(matches!(
        choose(&mut flow, &mut p, picker, "fresh"),
        FileCompletion::Failed
    ));
    let review = flow.review().expect("comparison");
    assert_eq!(review.disk(), Some("outside"));
    assert!(!review.can_replace());
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
    assert_eq!(on_disk("fresh").as_deref(), Some("outside"));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 1);
}

#[test]
fn a_late_choice_from_a_conflict_keeps_its_comparison() {
    let mut p = opened();
    insert(&mut p, "edit ");
    let mut flow = FileLifecycle::default();
    let conflict = save(&mut flow, &p);
    install("bound", "outside");
    assert!(matches!(
        finish(&mut flow, &mut p, conflict),
        FileCompletion::Failed
    ));
    let picker = flow
        .start_picker(FileKind::SaveAs, Document(&p))
        .expect("another path");
    insert(&mut p, "later ");
    assert!(matches!(
        flow.picked(picker, Document(&p), Ok::<_, ()>(Some("fresh".into()))),
        Some(PickerCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert_eq!(
        flow.review().expect("same comparison").disk(),
        Some("outside")
    );
    assert_eq!(p.disk_warning(), Some(labels::DISK_CHANGED));
    assert_eq!(on_disk("fresh"), None);
    let retry = select(&mut flow, &p, "fresh");
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Saved
    ));
    assert_eq!(p.disk_warning(), None);
}

#[test]
fn lifecycle_and_public_picker_share_the_write_gate() {
    use pell_views::operations::Picker;

    let mut p = opened();
    let mut flow = FileLifecycle::default();
    insert(&mut p, "pending ");
    let save_as = |id, p: &Presenter| {
        Picker::start(id, Document(p), true)
            .expect("picker")
            .picked(id, Document(p), Ok::<_, ()>(Some("separate".into())))
            .expect("selection")
            .expect("job")
    };
    let competing = save_as(1, &p);
    let stale = save_as(2, &p);
    let attempt = save(&mut flow, &p).execute(FILES);
    let rejected = competing.execute(FILES);
    assert!(matches!(
        rejected.finish(1, Some(Path::new("separate")), Document(&p)),
        Some(Err(FileError::Stale))
    ));
    assert!(matches!(
        flow.deliver_document(attempt, &mut p),
        Some(FileCompletion::Saved)
    ));
    let rejected = stale.execute(FILES);
    assert!(matches!(
        rejected.finish(2, Some(Path::new("separate")), Document(&p)),
        Some(Err(FileError::Stale))
    ));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 1);
}

#[test]
fn alias_of_another_open_tab_cannot_receive_a_write() {
    let mut p = opened();
    insert(&mut p, "edit");
    let active = OpenId::new();
    let tabs = [
        (OpenId::new(), PathBuf::from("other").into()),
        (
            active,
            p.file_details()
                .expect("details")
                .open_target()
                .expect("bound"),
        ),
    ];
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = select(&mut flow, &p, "OTHER");
    let delivery = job.execute_with_tabs(FILES, active, &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert!(flow.review().is_none());
    assert_eq!(failure(&flow), Some(FileError::OpenElsewhere));
    DISK.with_borrow(|disk| assert_eq!(disk.writes, 0));
    flow.dismiss();
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::Open, Document(&p))
        .expect("open");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, Document(&p), Ok::<_, ()>(Some("BOUND".into())))
    else {
        panic!("selected")
    };
    DISK.with_borrow_mut(|d| d.files.clear());
    let delivery = job.execute_with_tabs(FILES, active, &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Activate(id)) if id == active
    ));
    assert!(p.draft().expect("still open").text().contains("edit"));
}

#[test]
fn open_identity_uses_held_object_and_rejects_competing_paths() {
    let mut p = opened();
    insert(&mut p, "edit");
    let active = OpenId::new();
    let target = p
        .file_details()
        .expect("details")
        .open_target()
        .expect("bound");
    DISK.with_borrow_mut(|d| {
        let saved = d.files.remove(Path::new("bound")).expect("original");
        d.files.insert("moved".into(), saved);
        d.install(Path::new("bound"), INITIAL);
    });
    let mut tabs = vec![(active, target)];
    let open = |p: &mut Presenter, tabs: &[_]| {
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::Open, Document(p))
            .expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, Document(p), Ok::<_, ()>(Some("moved".into())))
        else {
            panic!("open")
        };
        flow.deliver_document(job.execute_with_tabs(FILES, active, tabs), p)
    };
    assert!(matches!(open(&mut p,&tabs),Some(FileCompletion::Activate(id)) if id == active));
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let delivery = select(&mut flow, &p, "moved").execute_with_tabs(FILES, active, &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::OwnMoved));
    assert_eq!(p.disk_warning(), None);
    // The same file held by another tab is not this tab's own.
    let delivery = select(&mut flow, &p, "moved").execute_with_tabs(FILES, OpenId::new(), &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::OpenElsewhere));
    tabs.push((OpenId::new(), PathBuf::from("moved").into()));
    for _ in 0..2 {
        assert!(matches!(open(&mut p, &tabs), Some(FileCompletion::Failed)));
        tabs.reverse();
    }
    assert!(p.draft().expect("retained").text().contains("edit"));
    DISK.with_borrow(|d| assert_eq!(d.writes, 0));
}

#[test]
fn open_identity_error_cannot_authorize_an_unbound_save_as() {
    let mut p = Presenter::untitled();
    insert(&mut p, "private");
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let peer = opened();
    DISK.with_borrow_mut(|d| d.deny_identity = true);
    let tabs = [(
        OpenId::new(),
        peer.file_details()
            .expect("details")
            .open_target()
            .expect("bound"),
    )];
    let delivery = select(&mut flow, &p, "new").execute_with_tabs(FILES, OpenId::new(), &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Unverified));
    assert!(p.destination().is_none());
    DISK.with_borrow(|d| assert_eq!(d.writes, 0));
}

#[test]
fn open_identity_offline_inspection_does_not_block_unrelated_operations() {
    let mut p = opened();
    insert(&mut p, "edit");
    DISK.with_borrow_mut(|d| d.deny_identity = true);
    let tabs = [(OpenId::new(), PathBuf::from("offline").into())];
    let mut flow = FileLifecycle::default();
    let active = OpenId::new();
    let delivery = save(&mut flow, &p).execute_with_tabs(FILES, active, &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Saved)
    ));
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::Open, Document(&p))
        .expect("picker");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, Document(&p), Ok::<_, ()>(Some("inspect".into())))
    else {
        panic!("open")
    };
    let delivery = job.execute_with_tabs(FILES, active, &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Opened(_))
    ));
}

fn editor(item: Option<&mut Screen>) -> &mut Presenter {
    let Some(Screen::Example(p)) = item else {
        panic!("editor")
    };
    p
}

fn request(
    workspace: &mut WindowSessions,
    flow: &mut FileLifecycle,
    path: &str,
) -> Result<OpenWork, FileError> {
    let source = workspace.file_source();
    flow.open_menu();
    let picker = flow.start_picker(FileKind::Open, source).expect("picker");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, source, Ok::<_, ()>(Some(path.into())))
    else {
        panic!("open job")
    };
    workspace.start_open(flow, job)
}

fn tab_warning(w: &WindowSessions, id: OpenId) -> Option<&'static str> {
    match w.items().find(|(key, _)| *key == id) {
        Some((_, Screen::Example(p))) => p.disk_warning(),
        _ => panic!("an open note"),
    }
}

/// Return to the window and let the comparison finish before anything else.
fn recheck(w: &mut WindowSessions) -> bool {
    w.window_returned();
    let work = w.start_recheck().expect("a free slot");
    let changed = w.finish_recheck(work.execute(FILES));
    assert!(w.start_recheck().is_none(), "one return asks once");
    changed
}

fn take_file(path: &str) -> (u64, String) {
    DISK.with_borrow_mut(|disk| disk.files.remove(Path::new(path)).expect("a file"))
}

fn put_file(path: &str, file: (u64, String)) {
    DISK.with_borrow_mut(|disk| disk.files.insert(path.into(), file));
}

// These tests deliberately occupy the same process-wide close slots.
static CLOSE_READERS: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn close_work(w: &mut WindowSessions, check: CloseCheck, now: Instant) -> CloseWork {
    let ClosePoll::Work(work) = w.poll_close_check(check, now) else {
        panic!("one close read expected")
    };
    work
}

fn check_bound_file(w: &mut WindowSessions, scope: CloseScope) {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    checked_close(w, scope, 1);
}

fn checked_close(w: &mut WindowSessions, scope: CloseScope, reads: usize) {
    let now = Instant::now();
    let check = w.begin_close_check(scope, now).expect("close admitted");
    for i in 0..reads {
        let work = close_work(w, check, now);
        if i + 1 == reads {
            assert!(matches!(w.poll_close_check(check, now), ClosePoll::Wait));
        }
        assert!(w.deliver_close_check(work.execute(FILES), now));
    }
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Stale));
}

#[test]
fn window_close_checks_a_missing_parked_note_without_a_prior_comparison() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    install("parked", INITIAL);
    let parked = w.add_background(FILES.open("parked".into()).expect("second note").into());
    take_file("parked");
    assert_eq!(tab_warning(&w, parked), None);

    checked_close(&mut w, CloseScope::Window, 2);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Review(parked));
    assert!(w.activate(parked));
    let p = editor(w.active_mut());
    assert!(p.original_unavailable());
    let request = ask(p, Continuation::Close).request();
    assert!(request.has_protection());
    assert!(!request.has_edits());
}

#[test]
fn missing_unchanged_note_requires_front_question_and_parked_review() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let note = w.active_id().expect("opened note");
    take_file("bound");
    assert!(recheck(&mut w));
    assert!(!w.active().expect("unchanged").dirty());
    let p = editor(w.active_mut());
    let question = p.request_close();
    if let Some(request) = question {
        assert!(!p.answer_close(&request, CloseAnswer::Cancel));
    }

    w.add(Screen::Example(Presenter::untitled()));
    checked_close(&mut w, CloseScope::Window, 0);
    assert_eq!(
        (question.is_some(), w.finish_close()),
        (true, pell_views::CloseStep::Review(note))
    );
}

#[test]
fn recheck_changes_only_the_warning_of_an_editable_checked_note() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let id = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "edit ");
    let draft = editor(w.active_mut()).draft().expect("draft");
    let text = draft.text().to_owned();
    assert!(!recheck(&mut w));
    assert_eq!(tab_warning(&w, id), None);

    let original = take_file("bound");
    let copy = original.1.clone();
    let deny = |deny| DISK.with_borrow_mut(|disk| disk.deny_probe = deny);
    let steps: [(&dyn Fn(), Option<&str>); 6] = [
        (&|| (), Some(labels::DISK_MISSING)),
        // The same bytes in another file are still a replacement.
        (&|| install("bound", &copy), Some(labels::DISK_CHANGED)),
        (&|| install("bound", "outside"), Some(labels::DISK_CHANGED)),
        // A read without an answer keeps what is known.
        (&|| deny(true), Some(labels::DISK_CHANGED)),
        (
            &|| {
                deny(false);
                put_file("bound", original.clone());
            },
            None,
        ),
        (&|| deny(true), None),
    ];
    for (change, expected) in steps {
        change();
        let before = tab_warning(&w, id);
        assert_eq!(recheck(&mut w), before != expected);
        assert_eq!(tab_warning(&w, id), expected);
        let p = editor(w.active_mut());
        assert_eq!(p.save_status(), expected.unwrap_or(labels::MODIFIED));
        // The same revision, baseline and write gate as before.
        assert!(p.accepts_draft(&draft));
        assert_eq!(p.draft().expect("draft").text(), text);
        assert_eq!(p.destination(), Some(Path::new("bound")));
    }
    deny(false);
    let p = editor(w.active_mut());
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("one undo");
    assert_eq!(p.draft().expect("draft").text(), INITIAL);
    assert_eq!(p.save_status(), labels::CLEAN);
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn recheck_skips_tabs_without_an_editable_checked_file() {
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    assert!(w.start_recheck().is_none());
    DISK.set(Disk::default());
    install("bound", INITIAL);
    DISK.with_borrow_mut(|disk| disk.deny_probe = true);
    let read_only = FILES.open("bound".into()).expect("readable");
    assert!(matches!(read_only, Opened::ReadOnly(_)));
    w.add(read_only.into());
    assert!(w.start_recheck().is_none());
    w.window_returned();
    assert!(w.start_recheck().is_none());

    let mut empty = emptied();
    empty.window_returned();
    assert!(empty.start_recheck().is_none());
}

#[test]
fn recheck_runs_once_and_follows_up_for_the_tab_in_front() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let first = w.active_id().expect("active item");
    let [second, third] = ["second", "third"].map(|path| {
        install(path, INITIAL);
        w.add_background(FILES.open(path.into()).expect("peer").into())
    });
    let work = w.start_recheck().expect("the first tab came to the front");
    // The worker has read a change, but its answer is late.
    install("bound", "outside");
    let reply = work.execute(FILES);

    for id in [second, first, third, second, third] {
        assert!(w.activate(id));
        assert!(w.start_recheck().is_none());
        w.window_returned();
        assert!(w.start_recheck().is_none());
    }
    let p = editor(w.active_mut());
    insert(p, "typed ");
    let typed = p.draft().expect("draft").text().to_owned();
    p.mark_source(&p.source_input().expect("source"), None, "日", None)
        .expect("preedit");
    let input = p.source_input().expect("source");
    install("third", "outside");

    assert!(w.finish_recheck(reply));
    assert_eq!(tab_warning(&w, first), Some(labels::DISK_CHANGED));
    assert_eq!(tab_warning(&w, second), None);
    assert_eq!(tab_warning(&w, third), None);
    assert_eq!(w.active_id(), Some(third));

    let work = w.start_recheck().expect("one follow-up");
    assert!(w.finish_recheck(work.execute(FILES)));
    assert_eq!(tab_warning(&w, second), None);
    assert_eq!(tab_warning(&w, third), Some(labels::DISK_CHANGED));
    assert!(w.start_recheck().is_none());

    // The composition from before both answers still accepts its commit.
    let p = editor(w.active_mut());
    assert!(p.source_capture().is_some_and(|input| input.is_marked()));
    p.insert_source(&input, None, "日").expect("commit");
    assert_eq!(
        p.draft().expect("draft").text(),
        typed.replace("typed ", "typed 日")
    );
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn recheck_begun_before_a_save_is_withdrawn_but_keeps_its_slot() {
    for saved in [true, false] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let id = w.active_id().expect("active item");
        insert(editor(w.active_mut()), "edit ");
        let stalled = w.start_recheck().expect("comparison");
        let original = take_file("bound");
        let reply = stalled.execute(FILES);
        put_file("bound", original);

        // The stalled read does not hold up the save or typing.
        let mut flow = FileLifecycle::default();
        let job = save(&mut flow, editor(w.active_mut()));
        let work = w.start_write(&mut flow, job).expect("admitted");
        insert(editor(w.active_mut()), "more ");
        for _ in 0..2 {
            w.window_returned();
            assert!(w.start_recheck().is_none());
        }
        DISK.with_borrow_mut(|disk| disk.deny = !saved);
        let delivery = work.execute(FILES);
        let (_, result) = w.deliver_write(&mut flow, delivery).expect("settled");
        assert_eq!(matches!(result, FileCompletion::Saved), saved);
        assert_eq!(w.writer(), None);

        // A failed save keeps the same capture, yet the old answer stays out.
        assert!(w.start_recheck().is_none(), "the slot is still taken");
        assert!(!w.finish_recheck(reply));
        assert_eq!(tab_warning(&w, id), None);
        let work = w.start_recheck().expect("one follow-up after the save");
        assert!(!w.finish_recheck(work.execute(FILES)));
        assert_eq!(tab_warning(&w, id), None);
        assert!(w.start_recheck().is_none());
        assert_eq!(DISK.with_borrow(|disk| disk.writes), usize::from(saved));
        assert!(w.active().is_some_and(Screen::dirty));
    }
}

#[test]
fn recheck_waits_for_a_save_that_is_already_running() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let id = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "edit ");
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, job).expect("admitted");
    for _ in 0..2 {
        w.window_returned();
        assert!(w.start_recheck().is_none());
    }
    let delivery = work.execute(FILES);
    assert!(matches!(
        w.deliver_write(&mut flow, delivery),
        Some((_, FileCompletion::Saved))
    ));
    // The follow-up compares with what the save wrote.
    let work = w.start_recheck().expect("one follow-up");
    install("bound", "outside");
    assert!(w.finish_recheck(work.execute(FILES)));
    assert_eq!(tab_warning(&w, id), Some(labels::DISK_CHANGED));
    assert!(w.start_recheck().is_none());
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 1);
}

#[test]
fn recheck_never_clears_the_warning_of_a_refused_save() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let id = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "edit ");
    let original = take_file("bound");
    assert!(recheck(&mut w));
    assert_eq!(tab_warning(&w, id), Some(labels::DISK_MISSING));

    install("bound", "outside");
    let mut flow = FileLifecycle::default();
    let mut attempt = |w: &mut WindowSessions| {
        let job = save(&mut flow, editor(w.active_mut()));
        let work = w.start_write(&mut flow, job).expect("admitted");
        let delivery = work.execute(FILES);
        let (_, result) = w.deliver_write(&mut flow, delivery).expect("settled");
        let compared = flow.review().is_some();
        flow.dismiss();
        (matches!(result, FileCompletion::Saved), compared)
    };
    assert_eq!(attempt(&mut w), (false, true));
    assert_eq!(tab_warning(&w, id), Some(labels::DISK_CHANGED));

    // Protection changes even though neither finding replaces the warning.
    put_file("bound", original);
    assert!(recheck(&mut w));
    assert!(!editor(w.active_mut()).original_unavailable());
    assert_eq!(tab_warning(&w, id), Some(labels::DISK_CHANGED));
    let original = take_file("bound");
    assert!(recheck(&mut w));
    assert!(editor(w.active_mut()).original_unavailable());
    assert_eq!(tab_warning(&w, id), Some(labels::DISK_CHANGED));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);

    put_file("bound", original);
    assert_eq!(attempt(&mut w), (true, false));
    assert_eq!(tab_warning(&w, id), None);
    assert!(!recheck(&mut w));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 1);
}

#[test]
fn recheck_answers_reach_only_their_own_window_and_open_tab() {
    let mut peer = WindowSessions::new(Screen::Example(opened()));
    let work = peer.start_recheck().expect("comparison");
    take_file("bound");
    let foreign = work.execute(FILES);

    let mut w = WindowSessions::new(Screen::Example(opened()));
    let id = w.active_id().expect("active item");
    let work = w.start_recheck().expect("comparison");
    take_file("bound");
    assert!(!w.finish_recheck(foreign));
    assert_eq!(tab_warning(&w, id), None);
    w.window_returned();
    assert!(w.start_recheck().is_none(), "the slot is still taken");
    assert!(w.finish_recheck(work.execute(FILES)));
    assert_eq!(tab_warning(&w, id), Some(labels::DISK_MISSING));

    // Closing the tab does not wait for the read.
    let work = w.start_recheck().expect("the earlier return");
    checked_close(&mut w, CloseScope::Tab, 0);
    discard(&mut w);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Removed(id));
    assert!(!w.finish_recheck(work.execute(FILES)));
    assert_eq!(w.count(), 0);
}

#[test]
fn concurrent_open_routes_both_orders_and_coalesces_aliases() {
    for alias in [false, true] {
        for reverse in [false, true] {
            let mut workspace = WindowSessions::new(Screen::Example(opened()));
            let mut flow = FileLifecycle::default();
            install("first", INITIAL);
            if alias {
                DISK.with_borrow_mut(|d| {
                    let file = d.files[Path::new("first")].clone();
                    d.files.insert("second".into(), file);
                });
            } else {
                install("second", INITIAL);
            }
            let a = request(&mut workspace, &mut flow, "first").expect("first");
            let b = request(&mut workspace, &mut flow, "second").expect("second");
            let (early, late) = if reverse { (b, a) } else { (a, b) };
            let early = early.execute(FILES);
            let late = late.execute(FILES);
            let OpenResult::Opened(Opened::Editable(p), focus) = workspace.finish_open(early)
            else {
                panic!("first delivery")
            };
            assert_eq!(focus, reverse);
            let owner = if focus {
                workspace.add(Screen::Example(p))
            } else {
                workspace.add_background(Screen::Example(p))
            };
            let current = workspace.active_id().expect("active item");
            insert(editor(workspace.active_mut()), "typing");
            let OpenResult::Retry(work) = workspace.finish_open(late) else {
                panic!("recheck ownership")
            };
            let result = workspace.finish_open(work.execute(Files {
                inspect: |_| panic!("never reread"),
                ..FILES
            }));
            match result {
                OpenResult::Activate(id, false) if alias => assert_eq!(id, owner),
                OpenResult::Opened(Opened::Editable(p), false) if !alias => {
                    workspace.add_background(Screen::Example(p));
                }
                _ => panic!("late result must not take focus"),
            }
            assert_eq!(workspace.count(), if alias { 2 } else { 3 });
            assert_eq!(workspace.active_id(), Some(current));
            assert!(
                editor(workspace.active_mut())
                    .draft()
                    .expect("draft")
                    .text()
                    .contains("typing")
            );
            assert!(!workspace.opening());
        }
    }
}

#[test]
fn concurrent_open_names_an_ambiguous_request_without_retiring_its_peer() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    let first = request(&mut w, &mut flow, "bound").expect("first");
    let second = request(&mut w, &mut flow, "other").expect("second");
    install("other", INITIAL);
    let sibling = second.execute(FILES);
    let competing = FILES.open("BOUND".into()).expect("competing path");
    w.add_background(competing.into());
    let OpenResult::Retry(retry) = w.finish_open(first.execute(FILES)) else {
        panic!("recheck")
    };
    assert!(matches!(w.finish_open(retry.execute(FILES)),
        OpenResult::Failed(path, FileError::Ambiguous) if path == Path::new("bound")));
    assert!(w.opening());
    let OpenResult::Retry(retry) = w.finish_open(sibling) else {
        panic!("sibling recheck")
    };
    assert!(matches!(
        w.finish_open(retry.execute(FILES)),
        OpenResult::Opened(_, true)
    ));
}

#[test]
fn concurrent_open_bounds_pending_work_and_rejects_foreign_delivery() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    let mut pending = Vec::new();
    for _ in 0..8 {
        pending.push(request(&mut w, &mut flow, "bound").expect("room"));
    }
    assert!(matches!(
        request(&mut w, &mut flow, "bound"),
        Err(FileError::Busy)
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Busy,
            ..
        }
    ));
    for work in pending {
        assert!(matches!(
            w.finish_open(work.execute(FILES)),
            OpenResult::Activate(_, false)
        ));
    }
    assert!(!w.opening());
    let retry = request(&mut w, &mut flow, "bound").expect("slot returned");
    w.yield_focus();
    assert!(matches!(
        w.finish_open(retry.execute(FILES)),
        OpenResult::Activate(_, false)
    ));
    let abandoned = request(&mut w, &mut flow, "bound").expect("pending at quit");
    check_bound_file(&mut w, CloseScope::Window);
    assert!(!w.opening());
    assert_eq!(w.cancel_close(), w.active_id());
    let latest = request(&mut w, &mut flow, "bound").expect("after cancel");
    assert!(matches!(
        w.finish_open(abandoned.execute(FILES)),
        OpenResult::Ignore
    ));
    assert!(matches!(
        w.finish_open(latest.execute(FILES)),
        OpenResult::Activate(_, true)
    ));
    let mut other = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let foreign = request(&mut other, &mut flow, "bound").expect("another window");
    assert!(matches!(
        w.finish_open(foreign.execute(FILES)),
        OpenResult::Ignore
    ));
}

#[test]
fn concurrent_open_parked_save_only_updates_its_owner_with_offline_peer() {
    let mut workspace = WindowSessions::new(Screen::Example(opened()));
    let owner = workspace.active_id().expect("active item");
    install("peer", INITIAL);
    let peer = FILES.open("peer".into()).expect("peer");
    let other = workspace.add_background(peer.into());
    insert(editor(workspace.active_mut()), "A");
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(workspace.active_mut()));
    let work = workspace.start_write(&mut flow, job).expect("admitted");
    DISK.with_borrow_mut(|disk| disk.deny_identity = true);
    assert!(workspace.activate(other));
    insert(editor(workspace.active_mut()), "B");
    let delivery = work.execute(FILES);
    assert!(
        matches!(workspace.deliver_write(&mut flow,delivery),Some((id,FileCompletion::Saved)) if id == owner)
    );
    assert!(!workspace.at(0).expect("A").1.dirty());
    assert!(workspace.active().is_some_and(Screen::dirty));
    assert_eq!(workspace.active_id(), Some(other));
    DISK.with_borrow(|disk| assert_eq!(disk.writes, 1));
}

#[test]
fn parked_save_conflict_stays_with_its_tab_until_reviewed() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("active item");
    install("taken", "outside");
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = select(&mut flow, editor(w.active_mut()), "taken");
    let work = w.start_write(&mut flow, job).expect("admit save");
    let current = w.add(Screen::Example(Presenter::untitled()));
    assert_eq!(w.pending_review(), None);
    assert!(
        matches!(w.deliver_write(&mut flow,work.execute(FILES)),Some((id,FileCompletion::Failed)) if id == owner)
    );
    assert_eq!(w.active_id(), Some(current));
    assert!(matches!(flow.phase(), FilePhase::Idle));
    assert_eq!(w.pending_review(), Some(owner));
    assert!(w.take_review(owner).is_none());
    let now = Instant::now();
    assert!(w.begin_close_check(CloseScope::Window, now).is_err());
    assert_eq!(w.finish_close(), pell_views::CloseStep::Stale);
    checked_close(&mut w, CloseScope::Tab, 0);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Removed(current));
    assert_eq!(w.active_id(), Some(owner));
    assert!(w.begin_close_check(CloseScope::Tab, now).is_err());
    let mut review = w.take_review(owner).expect("parked comparison");
    assert_eq!(review.review().expect("comparison").disk(), Some("outside"));
    assert!(review.confirm_replace(w.file_source()).is_some());
    assert!(w.take_review(owner).is_none());
}

#[test]
fn workspace_rejects_foreign_save_and_busy_admission_before_io() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "mine");
    let mut flow = FileLifecycle::default();
    let work = request(&mut w, &mut flow, "bound").expect("pending");
    let job = save(&mut flow, editor(w.active_mut()));
    assert!(matches!(
        w.start_write(&mut flow, job),
        Err(FileError::Busy)
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Busy,
            ..
        }
    ));
    assert!(matches!(
        w.finish_open(work.execute(FILES)),
        OpenResult::Activate(_, _)
    ));
    let job = save(&mut flow, editor(w.active_mut()));
    let other = w.add(Screen::Example(Presenter::untitled()));
    assert!(matches!(
        w.start_write(&mut flow, job),
        Err(FileError::Stale)
    ));
    DISK.with_borrow(|disk| assert_eq!(disk.writes, 0));
    assert!(w.activate(owner));
    let job = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, job).expect("retry");
    assert!(w.activate(other));
    let mut foreign = FileLifecycle::default();
    foreign.open_menu();
    let unrelated = select(&mut foreign, editor(w.active_mut()), "taken");
    install("taken", "untouched");
    assert!(
        w.deliver_write(&mut flow, unrelated.execute(FILES))
            .is_none()
    );
    assert_eq!(w.writer(), Some(owner));
    assert!(
        matches!(w.deliver_write(&mut flow,work.execute(FILES)),Some((id,FileCompletion::Saved)) if id==owner)
    );
    assert_eq!(w.writer(), None);
}

#[test]
fn open_identity_move_over_bound_path_preserves_conflict_review() {
    let mut p = opened();
    insert(&mut p, "edit");
    install("backup", INITIAL);
    let Some(Opened::Editable(peer)) = FILES.open("backup".into()) else {
        panic!("backup")
    };
    DISK.with_borrow_mut(|d| {
        let moved = d.files.remove(Path::new("backup")).expect("backup");
        d.files.insert("bound".into(), moved);
    });
    let active = OpenId::new();
    let tabs = [
        (
            active,
            p.file_details()
                .expect("details")
                .open_target()
                .expect("bound"),
        ),
        (
            OpenId::new(),
            peer.file_details()
                .expect("details")
                .open_target()
                .expect("backup"),
        ),
    ];
    let mut flow = FileLifecycle::default();
    let delivery = save(&mut flow, &p).execute_with_tabs(FILES, active, &tabs);
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert!(flow.review().is_some());
    DISK.with_borrow(|d| assert_eq!(d.writes, 0));
}

#[test]
fn workspace_cancel_on_second_dirty_tab_restores_all_three_drafts() {
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    // Review starts at the active tab, then follows the remaining tab order.
    let first = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "first");
    w.add(Screen::Example(Presenter::untitled()));
    insert(editor(w.active_mut()), "second");
    let origin = w.add(Screen::Example(Presenter::untitled()));
    insert(editor(w.active_mut()), "third");
    let decide = |w: &mut WindowSessions, answer| {
        let p = editor(w.active_mut());
        let Transition::Confirm(d) = Decision::start(p, Continuation::Close) else {
            panic!("dirty")
        };
        let ticket = d.request();
        w.answer_decision(d, ticket, answer)
    };
    checked_close(&mut w, CloseScope::Window, 0);
    assert!(matches!(
        decide(&mut w, CloseAnswer::Discard),
        Transition::Proceed(Continuation::Close)
    ));
    assert_eq!(w.finish_close(), CloseStep::Review(first));
    assert!(w.activate(first));
    assert!(matches!(
        decide(&mut w, CloseAnswer::Cancel),
        Transition::Stay
    ));
    assert_eq!(w.cancel_close(), Some(origin));
    assert!(w.activate(origin));
    assert_eq!(w.finish_close(), CloseStep::Stale);
    assert_eq!(w.count(), 3);
    for ((_, screen), text) in w.items().zip(["first", "second", "third"]) {
        let Screen::Example(p) = screen else {
            panic!("editor")
        };
        assert_eq!(p.draft().expect("draft").text(), text);
        assert!(screen.dirty());
    }
}

#[test]
fn workspace_retired_writer_consumes_only_its_own_attempt() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    insert(editor(w.active_mut()), "original");
    let job = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, job).expect("save");
    let reply = work.execute(FILES);
    let replacement = w.replace_active(Screen::Example(Presenter::untitled()));
    insert(editor(w.active_mut()), "replacement");
    assert!(w.deliver_write(&mut flow, reply).is_none());
    assert_eq!(w.writer(), None);
    assert!(matches!(flow.phase(), FilePhase::Idle));
    assert_eq!(w.active_id(), Some(replacement));
    assert!(w.active().is_some_and(Screen::dirty));
    assert_eq!(
        editor(w.active_mut()).draft().expect("draft").text(),
        "replacement"
    );
}

#[test]
fn workspace_plain_failure_is_consumed_once_without_a_review() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("active item");
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, job).expect("save");
    w.add(Screen::Example(Presenter::untitled()));
    DISK.with_borrow_mut(|disk| disk.deny = true);
    assert!(
        matches!(w.deliver_write(&mut flow,work.execute(FILES)),Some((id,FileCompletion::Failed)) if id == owner)
    );
    assert!(matches!(
        w.take_parked_error(owner),
        Some((FileKind::Save, FileError::Denied))
    ));
    assert_eq!(w.take_parked_error(owner), None);
    assert_eq!(w.pending_review(), None);
    assert!(matches!(flow.phase(), FilePhase::Idle));
}

#[test]
fn moved_tabs_keep_saves_opens_and_history_with_their_documents() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "A");
    install("peer", INITIAL);
    let peer = FILES.open("peer".into()).expect("peer");
    let other = w.add_background(peer.into());
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, job).expect("admitted");
    assert!(!w.shift_tab(owner, Shift::Earlier));
    assert!(w.shift_tab(owner, Shift::Later));
    assert!(!w.shift_tab(owner, Shift::Later));
    assert_eq!((w.position(owner), w.active_id()), (Some(1), Some(owner)));

    // The save finds its tab although another now holds the old position.
    assert!(w.activate(other));
    insert(editor(w.active_mut()), "B");
    let delivery = work.execute(FILES);
    assert!(
        matches!(w.deliver_write(&mut flow, delivery), Some((id, FileCompletion::Saved)) if id == owner)
    );
    assert!(w.active().is_some_and(Screen::dirty));
    assert!(!w.at(1).expect("saved tab").1.dirty());

    // Move again while a file loads.
    install("second", INITIAL);
    let pending = request(&mut w, &mut flow, "second").expect("pending");
    let before = editor(w.active_mut()).source_capture().expect("source");
    assert!(w.move_tab(owner, other));
    assert_eq!(w.position(owner), Some(0));
    let settled = match w.finish_open(pending.execute(FILES)) {
        // A new order may recheck ownership, but never reads the file again.
        OpenResult::Retry(work) => w.finish_open(work.execute(Files {
            inspect: |_| panic!("never reread"),
            ..FILES
        })),
        settled => settled,
    };
    assert!(matches!(settled, OpenResult::Opened(_, true)));
    // Input captured before the move still belongs to the same document.
    editor(w.active_mut())
        .source_command(&before, SourceCommand::Undo)
        .expect("undo after the move");
    assert_eq!(w.active_id(), Some(other));
    assert!(!w.active().is_some_and(Screen::dirty));
}

#[test]
fn moved_tabs_refuse_closed_targets_and_an_undecided_close() {
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let first = w.active_id().expect("active item");
    let second = w.add(Screen::Example(Presenter::untitled()));
    checked_close(&mut w, CloseScope::Tab, 0);
    assert!(!w.move_tab(first, second));
    assert!(!w.shift_tab(first, Shift::Later));
    assert!(matches!(w.finish_close(), pell_views::CloseStep::Removed(id) if id == second));
    assert!(!w.move_tab(first, second) && !w.move_tab(second, first));
    assert!(!w.shift_tab(second, Shift::Earlier));
    assert_eq!((w.count(), w.active_id()), (1, Some(first)));
}

#[test]
fn workspace_last_tab_leaves_only_after_its_save_succeeds() {
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let only = w.active_id().expect("active item");
    insert(editor(w.active_mut()), "mine");
    let mut flow = FileLifecycle::default();
    checked_close(&mut w, CloseScope::Tab, 0);
    let Transition::Confirm(decision) =
        Decision::start(editor(w.active_mut()), Continuation::Close)
    else {
        panic!("dirty")
    };
    flow.set_decision(decision);

    // A running or failed write keeps the tab, its text and the decision.
    DISK.with_borrow_mut(|disk| disk.deny = true);
    let job = flow.start_save(w.file_source()).expect("save");
    let work = w.start_write(&mut flow, job).expect("admitted");
    let failed = w.deliver_write(&mut flow, work.execute(FILES));
    assert!(matches!(failed, Some((id, FileCompletion::Failed)) if id == only));
    assert_eq!((w.count(), w.active_id()), (1, Some(only)));
    assert!(w.active().is_some_and(Screen::dirty));
    assert!(flow.decision().is_some());

    DISK.with_borrow_mut(|disk| disk.deny = false);
    flow.open_menu();
    let job = flow.start_save(w.file_source()).expect("retry");
    let work = w.start_write(&mut flow, job).expect("admitted");
    let saved = w.deliver_write(&mut flow, work.execute(FILES));
    assert!(matches!(
        saved,
        Some((id, FileCompletion::Proceed(Continuation::Close))) if id == only
    ));
    assert_eq!(w.finish_close(), CloseStep::Removed(only));
    assert_eq!((w.count(), w.active_id()), (0, None));
}

#[test]
fn workspace_without_a_document_refuses_file_work_begun_for_one() {
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut opening = FileLifecycle::default();
    let abandoned = request(&mut w, &mut opening, "bound").expect("pending at quit");
    check_bound_file(&mut w, CloseScope::Window);
    assert!(w.cancel_close().is_some());

    // Both jobs were chosen while the document was open, then it closed.
    let mut saving = FileLifecycle::default();
    let write = save(&mut saving, editor(w.active_mut()));
    let source = w.file_source();
    opening.open_menu();
    let picker = opening
        .start_picker(FileKind::Open, source)
        .expect("picker");
    let Some(PickerCompletion::Job(read)) =
        opening.picked(picker, source, Ok::<_, ()>(Some("bound".into())))
    else {
        panic!("open job")
    };
    check_bound_file(&mut w, CloseScope::Tab);
    assert!(matches!(w.finish_close(), CloseStep::Removed(_)));
    assert!(w.active().is_none() && matches!(w.file_source(), FileSource::Empty));

    assert!(matches!(
        w.start_write(&mut saving, write),
        Err(FileError::Stale)
    ));
    assert!(matches!(
        w.start_open(&mut opening, read),
        Err(FileError::Stale)
    ));
    assert!(!w.opening() && w.writer().is_none());
    assert!(matches!(
        w.finish_open(abandoned.execute(FILES)),
        OpenResult::Ignore
    ));
    DISK.with_borrow(|disk| assert_eq!(disk.writes, 0));

    checked_close(&mut w, CloseScope::Window, 0);
    assert_eq!(w.finish_close(), CloseStep::Window);
}

/// A window whose only document has closed.
fn emptied() -> WindowSessions {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    check_bound_file(&mut w, CloseScope::Tab);
    assert!(matches!(
        w.finish_close(),
        pell_views::CloseStep::Removed(_)
    ));
    w
}

#[test]
fn empty_window_shows_the_first_open_and_keeps_the_rest_behind_it() {
    // The second request names another file, or the same one again.
    for second in ["second", "first"] {
        for reverse in [false, true] {
            let mut w = emptied();
            let mut flow = FileLifecycle::default();
            install("first", INITIAL);
            install("second", INITIAL);
            let a = request(&mut w, &mut flow, "first").expect("first");
            let b = request(&mut w, &mut flow, second).expect("second");
            let (early, late) = if reverse { (b, a) } else { (a, b) };
            let (early, late) = (early.execute(FILES), late.execute(FILES));
            let OpenResult::Opened(Opened::Editable(p), true) = w.finish_open(early) else {
                panic!("the first result has nothing to interrupt")
            };
            let shown = w.add(Screen::Example(p));
            insert(editor(w.active_mut()), "typing");

            let OpenResult::Retry(work) = w.finish_open(late) else {
                panic!("recheck ownership")
            };
            match w.finish_open(work.execute(FILES)) {
                OpenResult::Activate(id, false) if second == "first" => assert_eq!(id, shown),
                OpenResult::Opened(opened, false) if second == "second" => {
                    w.add_background(opened.into());
                }
                _ => panic!("a later result must stay behind"),
            }
            assert_eq!(w.active_id(), Some(shown));
            assert_eq!(w.count(), if second == "first" { 1 } else { 2 });
            assert!(w.active().is_some_and(Screen::dirty) && !w.opening());
        }
    }
}

#[test]
fn empty_window_picker_outlives_the_arrival_of_a_document() {
    let mut w = emptied();
    let mut flow = FileLifecycle::default();
    install("first", INITIAL);
    install("second", INITIAL);
    let first = request(&mut w, &mut flow, "first").expect("first");
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::Open, w.file_source())
        .expect("picker");
    let OpenResult::Opened(opened, true) = w.finish_open(first.execute(FILES)) else {
        panic!("first document")
    };
    let shown = w.add_background(opened.into());
    insert(editor(w.active_mut()), "typing");
    let before = editor(w.active_mut()).source_capture().expect("source");

    // The choice is still wanted, but it cannot interrupt the new document.
    assert!(flow.awaits(&picker));
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, w.file_source(), Ok::<_, ()>(Some("second".into())))
    else {
        panic!("the chosen file must not go stale")
    };
    let work = w.start_open(&mut flow, job).expect("admitted");
    assert!(matches!(
        w.finish_open(work.execute(FILES)),
        OpenResult::Opened(_, false)
    ));
    assert_eq!(w.active_id(), Some(shown));
    editor(w.active_mut())
        .source_command(&before, SourceCommand::Undo)
        .expect("the document kept its input");
}

#[test]
fn empty_window_picker_answers_leave_a_new_composition_alone() {
    for (selected, readable) in [
        (Ok(Some(PathBuf::from("second"))), true),
        (Ok(Some(PathBuf::from("second"))), false),
        // The file that arrived meanwhile.
        (Ok(Some(PathBuf::from("first"))), true),
        (Ok(None), true),
        (Err(()), true),
    ] {
        let mut w = emptied();
        let mut flow = FileLifecycle::default();
        install("first", INITIAL);
        install("second", INITIAL);
        let first = request(&mut w, &mut flow, "first").expect("first");
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::Open, w.file_source())
            .expect("picker");
        let OpenResult::Opened(opened, true) = w.finish_open(first.execute(FILES)) else {
            panic!("the first document takes focus behind the picker")
        };
        let shown = w.add(opened.into());
        assert!(flow.awaits(&picker));
        let p = editor(w.active_mut());
        let input = p.source_input().expect("input");
        p.mark_source(&input, None, "日本", None).expect("mark");
        let marked = p.source_input().expect("marked");

        let chosen = matches!(selected, Ok(Some(_)));
        let failed = selected.is_err();
        match flow.picked(picker, w.file_source(), selected) {
            Some(PickerCompletion::Job(job)) if chosen => {
                let work = w.start_open(&mut flow, job).expect("admitted");
                let files = Files {
                    inspect: if readable {
                        FILES.inspect
                    } else {
                        |_| Inspection::new(|_| Err(ReadError::Failed))
                    },
                    ..FILES
                };
                match w.finish_open(work.execute(files)) {
                    OpenResult::Opened(opened, false) if readable => {
                        w.add_background(opened.into());
                    }
                    OpenResult::Activate(id, false) if readable => assert_eq!(id, shown),
                    OpenResult::Failed(..) if !readable => {}
                    _ => panic!("a later answer must stay behind"),
                }
            }
            Some(PickerCompletion::Failed) if failed => flow.dismiss(),
            None if !chosen && !failed => {}
            _ => panic!("unexpected picker answer"),
        }
        assert!(matches!(flow.phase(), FilePhase::Idle));
        assert_eq!(w.active_id(), Some(shown));
        let now = editor(w.active_mut()).source_input().expect("input");
        assert!(now.is_marked());
        assert_eq!(now.text, marked.text);
        assert_eq!(now.selection(), marked.selection());
    }
}

#[test]
fn empty_window_ignores_replies_to_a_superseded_picker() {
    // The older picker began either for a document or while nothing was open.
    for from_document in [true, false] {
        for selected in [Ok(None), Ok(Some(PathBuf::from("first"))), Err(())] {
            let mut w = if from_document {
                WindowSessions::new(Screen::Example(opened()))
            } else {
                emptied()
            };
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let old = flow
                .start_picker(FileKind::Open, w.file_source())
                .expect("old picker");
            if from_document {
                check_bound_file(&mut w, CloseScope::Tab);
                assert!(matches!(
                    w.finish_close(),
                    pell_views::CloseStep::Removed(_)
                ));
            }
            flow.open_menu();
            let next = flow
                .start_picker(FileKind::Open, w.file_source())
                .expect("new picker");
            let generation = flow.generation();

            assert!(!flow.awaits(&old));
            assert!(flow.picked(old, w.file_source(), selected).is_none());
            assert!(flow.awaits(&next));
            assert_eq!(flow.generation(), generation);
            assert!(matches!(flow.phase(), FilePhase::Picking(FileKind::Open)));
            assert!(matches!(
                flow.picked(next, w.file_source(), Ok::<_, ()>(Some("bound".into()))),
                Some(PickerCompletion::Job(_))
            ));
        }
    }
}

#[test]
fn empty_window_recovers_from_a_cancelled_or_failed_open() {
    let mut w = emptied();
    let mut flow = FileLifecycle::default();
    let pick = |flow: &mut FileLifecycle, w: &WindowSessions, selected| {
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::Open, w.file_source())
            .expect("picker");
        flow.picked(picker, w.file_source(), selected)
    };
    assert!(pick(&mut flow, &w, Ok(None)).is_none());
    assert!(matches!(flow.phase(), FilePhase::Idle));
    assert!(matches!(
        pick(&mut flow, &w, Err(())),
        Some(PickerCompletion::Failed)
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            kind: FileKind::Open,
            error: FileError::Read,
            ..
        }
    ));

    let work = request(&mut w, &mut flow, "bound").expect("admitted");
    let failed = w.finish_open(work.execute(Files {
        inspect: |_| Inspection::new(|_| Err(ReadError::Failed)),
        ..FILES
    }));
    assert!(matches!(failed, OpenResult::Failed(path, FileError::Read)
        if path == Path::new("bound")));
    assert!(w.active().is_none() && !w.opening());
    let retry = request(&mut w, &mut flow, "bound").expect("retry");
    assert!(matches!(
        w.finish_open(retry.execute(FILES)),
        OpenResult::Opened(_, true)
    ));
}

#[test]
fn empty_window_drops_an_open_that_finishes_after_it_closes() {
    let mut w = emptied();
    let mut flow = FileLifecycle::default();
    let pending = request(&mut w, &mut flow, "bound").expect("pending");
    checked_close(&mut w, CloseScope::Window, 0);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
    assert!(matches!(
        w.finish_open(pending.execute(FILES)),
        OpenResult::Ignore
    ));
    assert_eq!(w.count(), 0);
}

#[test]
fn refusal_retry_cannot_replace_even_if_taken_after_the_picker() {
    let mut p = opened();
    insert(&mut p, "edits ");
    let mut flow = FileLifecycle::default();
    DISK.with_borrow_mut(|disk| disk.deny = true);
    let first = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, first),
        FileCompletion::Failed
    ));
    let source = Document(&p);
    let menu = pell_views::operations::FileMenu::File;
    assert_eq!(
        menu.commands(source.target(flow.scope()), source, flow.scope())
            .collect::<Vec<_>>(),
        [FileCommand::Save, FileCommand::SaveAs]
    );
    let copy = select(&mut flow, &p, "Note 2.md");
    install("Note 2.md", "other writer");
    assert!(matches!(
        finish(&mut flow, &mut p, copy),
        FileCompletion::Failed
    ));
    assert_eq!(failure(&flow), Some(FileError::Exists));
    assert!(flow.review().is_none());
    assert!(flow.confirm_replace(Document(&p)).is_none());
    assert_eq!(on_disk("Note 2.md").as_deref(), Some("other writer"));
    let copy = select(&mut flow, &p, "Note 3.md");
    let captured = p.draft().expect("draft").text().to_owned();
    insert(&mut p, "later ");
    assert!(matches!(
        finish(&mut flow, &mut p, copy),
        FileCompletion::Saved
    ));
    assert_eq!(p.destination(), Some(Path::new("Note 3.md")));
    assert_eq!(on_disk("Note 3.md"), Some(captured));
    assert_eq!(p.save_status(), labels::MODIFIED);
    assert_eq!(on_disk("bound").as_deref(), Some(INITIAL));
    assert!(p.save_refusal().is_none());
}

fn uncertain_files() -> Files {
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.replace = |_, _, _| {
        Err(pell_actions::files::SaveError::unclear(ErrorKind::StorageFull.into()).into())
    };
    files
}

#[test]
fn unclear_save_survives_cancel_stale_picker_retry_and_copy() {
    let mut p = opened();
    insert(&mut p, "first ");
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, &p);
    let owner = OpenId::new();
    let attempt = flow.generation();
    let reply = job.execute_with_tabs(uncertain_files(), owner, &[]);
    insert(&mut p, "later ");
    assert!(matches!(
        flow.deliver_document(reply, &mut p),
        Some(FileCompletion::Failed)
    ));
    let original = Document(&p).retry().expect("refusal").clone();
    assert_eq!(original.error, FileError::Unclear(SaveCause::NoSpace));
    assert_eq!(original.id, attempt);
    assert_eq!(original.owner, owner);
    assert_eq!(original.name(), "bound");
    let picker = flow
        .start_picker(FileKind::SaveAs, Document(&p))
        .expect("picker");
    assert!(
        flow.picked(picker, Document(&p), Ok::<_, ()>(None))
            .is_none()
    );
    flow.open_menu();
    let stale = flow
        .start_picker(FileKind::SaveAs, Document(&p))
        .expect("picker");
    insert(&mut p, "newest ");
    assert!(matches!(
        flow.picked(stale, Document(&p), Ok::<_, ()>(Some("late".into()))),
        Some(PickerCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert_eq!(
        p.save_refusal().expect("refusal").entries[0].id,
        original.id
    );
    DISK.with_borrow_mut(|disk| disk.deny = true);
    let retry = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Failed
    ));
    let refusal = p.save_refusal().expect("refusal");
    assert_eq!(refusal.entries[0].id, original.id);
    assert_ne!(
        refusal.latest.as_ref().expect("denied retry").snapshot,
        original.snapshot
    );
    let copy = select(&mut flow, &p, "fresh");
    assert!(matches!(
        finish(&mut flow, &mut p, copy),
        FileCompletion::Saved
    ));
    assert_eq!(p.destination(), Some(Path::new("fresh")));
    assert_eq!(
        on_disk("fresh").as_deref(),
        Some(p.draft().expect("draft").text())
    );
    let refusal = p.save_refusal().expect("refusal");
    assert_eq!(refusal.entries[0].id, original.id);
    assert_eq!(refusal.message(), labels::SAVED_UNCLEAR);
    assert!(!refusal.message().contains("unchanged"));
    assert!(Document(&p).retry().is_none());
}

#[test]
fn parked_uncertainty_stays_with_its_owner_through_repeated_close_and_cancel() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("owner");
    let mut flow = FileLifecycle::default();
    insert(editor(w.active_mut()), "mine ");
    let job = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, job).expect("write");
    let other = w.add(Screen::Example(Presenter::untitled()));
    assert!(
        matches!(w.deliver_write(&mut flow, work.execute(uncertain_files())), Some((id, FileCompletion::Failed)) if id == owner)
    );
    assert_eq!(
        w.take_parked_error(owner),
        Some((FileKind::Save, FileError::Unclear(SaveCause::NoSpace)))
    );
    assert_eq!(w.take_parked_error(owner), None);
    assert!(w.file_source().retry().is_none());
    assert!(w.activate(owner));
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::SaveAs, w.file_source())
        .expect("picker");
    assert!(w.activate(other));
    assert!(
        flow.picked(picker, w.file_source(), Ok::<_, ()>(Some("wrong".into())))
            .is_none()
    );
    assert!(w.activate(owner));
    let p = editor(w.active_mut());
    let original = Document(p).retry().expect("retry").clone();
    assert_eq!(original.owner, owner);
    for _ in 0..2 {
        let Transition::Confirm(d) = Decision::start(p, Continuation::Close) else {
            panic!("dirty")
        };
        let request = d.request();
        flow.set_decision(d);
        assert!(matches!(
            Decision::start(p, Continuation::Close),
            Transition::Stay
        ));
        assert_eq!(Document(p).leave_save(request), Some(FileCommand::Save));
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, Document(p))
            .expect("picker");
        assert!(
            flow.picked(picker, Document(p), Ok::<_, ()>(None))
                .is_none()
        );
        assert!(matches!(
            flow.take_decision()
                .expect("close decision")
                .answer(p, request, CloseAnswer::Cancel),
            Transition::Stay
        ));
        assert_eq!(Document(p).retry(), Some(&original));
        assert_eq!(p.save_status(), labels::MODIFIED);
    }
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn cancel_during_copy_restores_the_window_origin_and_keeps_the_parked_receipt() {
    for (first, copy) in [("original.md", "copy.md"), ("a/Note", "b/Note")] {
        parked_copy(first, copy);
    }
}

fn parked_copy(first: &str, saved: &str) {
    DISK.set(Disk::default());
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let owner = w.active_id().expect("owner");
    insert(editor(w.active_mut()), "draft");
    let origin = w.add(Screen::Example(Presenter::untitled()));
    insert(editor(w.active_mut()), "keep this too");
    checked_close(&mut w, CloseScope::Window, 0);
    let Transition::Confirm(initial) = Decision::start(editor(w.active_mut()), Continuation::Close)
    else {
        panic!("first decision")
    };
    let request = initial.request();
    assert!(matches!(
        w.answer_decision(initial, request, CloseAnswer::Discard),
        Transition::Proceed(_)
    ));
    assert_eq!(w.finish_close(), CloseStep::Review(owner));
    assert!(w.activate(owner));
    let mut flow = FileLifecycle::default();
    let Transition::Confirm(d) = Decision::start(editor(w.active_mut()), Continuation::Close)
    else {
        panic!("second decision")
    };
    let request = d.request();
    flow.set_decision(d);
    flow.open_menu();
    let job = select(&mut flow, editor(w.active_mut()), first);
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.create =
        |_, _| Err(pell_actions::files::SaveError::unclear(ErrorKind::AlreadyExists.into()).into());
    let work = w.start_write(&mut flow, job).expect("first attempt");
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(files)),
        Some((_, FileCompletion::Failed))
    ));
    assert_eq!(
        failure(&flow),
        Some(FileError::Unclear(SaveCause::NameTaken))
    );
    assert!(flow.review().is_none());
    let refreshed = flow.decision().expect("new evidence").request();
    assert!(refreshed != request);
    let request = refreshed;
    let copy = select(&mut flow, editor(w.active_mut()), saved);
    let work = w.start_write(&mut flow, copy).expect("admitted copy");
    assert!(
        flow.answer_leave(&mut w, request, CloseAnswer::Discard)
            .is_none()
    );
    assert_eq!(w.close_origin(), Some(origin));
    assert!(matches!(
        flow.answer_leave(&mut w, request, CloseAnswer::Cancel),
        Some(Transition::Stay)
    ));
    insert(editor(w.active_mut()), "later ");
    assert_eq!(w.cancel_close(), None);
    assert!(w.activate(origin));
    assert!(
        matches!(w.deliver_write(&mut flow, work.execute(FILES)), Some((id, FileCompletion::Saved)) if id == owner)
    );
    assert_eq!(w.active_id(), Some(origin));
    let (_, Screen::Example(parked)) = w.items().find(|(id, _)| *id == owner).expect("owner")
    else {
        panic!("editor")
    };
    assert_eq!(
        parked.save_refusal().expect("parked").notice_name(),
        labels::notice_with_earlier(saved, first)
    );
    assert_eq!(w.finish_close(), CloseStep::Stale);
    assert_eq!(
        editor(w.active_mut()).draft().expect("other draft").text(),
        "keep this too"
    );
    assert!(w.activate(owner));
    let p = editor(w.active_mut());
    assert_eq!(p.destination(), Some(Path::new(saved)));
    assert_eq!(on_disk(saved).as_deref(), Some("draft"));
    assert_eq!(p.save_status(), labels::MODIFIED);
    let refusal = p.save_refusal().expect("original remains unclear");
    assert_eq!(
        refusal.notice_name(),
        labels::notice_with_earlier(saved, first)
    );
    assert_eq!(
        refusal.detail(),
        labels::earlier_save(&labels::save_reason(saved, labels::SAVED_UNCLEAR), first)
    );
    assert_eq!(refusal.message(), labels::SAVED_UNCLEAR);
    assert!(matches!(
        Decision::start(p, Continuation::Close),
        Transition::Confirm(_)
    ));
}

#[test]
fn parked_save_as_keeps_both_unclear_destinations_after_denial_or_success() {
    for denied in [true, false] {
        let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let owner = w.active_id().expect("owner");
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        insert(editor(w.active_mut()), "mine");
        let mut flow = FileLifecycle::default();
        let mut files = FILES;
        let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
            unreachable!()
        };
        fixture.create = |_, _| {
            Err(pell_actions::files::SaveError::unclear(ErrorKind::ResourceBusy.into()).into())
        };
        for path in ["a/Note.md", "b/Note.md", "b/Note.md"] {
            flow.open_menu();
            let job = select(&mut flow, editor(w.active_mut()), path);
            let work = w.start_write(&mut flow, job).expect("admitted");
            let id = flow.generation();
            assert!(w.activate(other));
            assert!(
                matches!(w.deliver_write(&mut flow, work.execute(files)), Some((tab, FileCompletion::Failed)) if tab == owner)
            );
            let name = w.recorded_save(owner).expect("recorded").notice_name();
            let (kind, error) = w.take_parked_error(owner).expect("failure");
            assert_eq!(
                (kind, error),
                (FileKind::SaveAs, FileError::Unclear(SaveCause::InUse))
            );
            if path.starts_with("a/") {
                assert_eq!(name, "a/Note.md");
            } else {
                assert!(
                    name.starts_with("b/Note.md") && name.contains("a/Note.md"),
                    "{name}"
                );
            }
            assert!(w.take_parked_error(owner).is_none());
            assert!(w.file_source().retry().is_none());
            assert!(w.activate(owner));
            let retry = w.file_source().retry().expect("save retry");
            assert_eq!(retry.destination, Path::new(path));
            assert_eq!(retry.owner, owner);
            assert_eq!(retry.id, id);
            assert_eq!(
                editor(w.active_mut())
                    .save_refusal()
                    .expect("refusal")
                    .entries
                    .last()
                    .expect("latest")
                    .id,
                id
            );
        }
        let files = if denied { denied_create() } else { FILES };
        flow.open_menu();
        let job = select(&mut flow, editor(w.active_mut()), "c.md");
        let work = w.start_write(&mut flow, job).expect("third destination");
        let (_, result) = w
            .deliver_write(&mut flow, work.execute(files))
            .expect("receipt");
        assert_eq!(matches!(result, FileCompletion::Failed), denied);
        let refusal = editor(w.active_mut())
            .save_refusal()
            .expect("unclear saves");
        assert_eq!(refusal.entries.len(), 3);
        assert_ne!(refusal.entries[1].id, refusal.entries[2].id);
        assert_eq!(refusal.retry().is_some(), denied);
        let detail = refusal.detail().replace(std::path::MAIN_SEPARATOR, "/");
        assert!(
            detail.contains("a/Note.md") && detail.contains("b/Note.md"),
            "{detail}"
        );
        assert!(!detail.contains("not changed"));
    }
}

#[test]
fn failed_worker_delivers_a_ready_picker_hint_and_refreshes_it_on_collision() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let mut flow = FileLifecycle::default();
    let mut files = denied_create();
    for (chosen, suggested) in [("Note.md", "Note 2.md"), ("Other.md", "Other 2.md")] {
        flow.open_menu();
        let path = dir.join(chosen);
        let job = select(
            &mut flow,
            editor(w.active_mut()),
            path.to_str().expect("UTF-8 test path"),
        );
        let work = w.start_write(&mut flow, job).expect("admitted");
        assert!(matches!(
            w.deliver_write(&mut flow, work.execute(files)),
            Some((_, FileCompletion::Failed))
        ));
        assert!(flow.review().is_none());
        let attempt = w.file_source().retry().expect("copy retry");
        assert_eq!(
            attempt.suggestion,
            Some((dir.to_owned(), Some(suggested.to_owned())))
        );
        let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
            unreachable!()
        };
        fixture.create = |_, _| Err(ErrorKind::AlreadyExists.into());
    }
}

#[test]
fn cancel_close_ignores_a_late_save_as_answer() {
    DISK.set(Disk::default());
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    insert(editor(w.active_mut()), "draft");
    let Transition::Confirm(d) = Decision::start(editor(w.active_mut()), Continuation::Close)
    else {
        panic!("dirty")
    };
    let request = d.request();
    let mut flow = FileLifecycle::default();
    flow.set_decision(d);
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::SaveAs, w.file_source())
        .expect("picker");
    assert!(matches!(
        flow.answer_leave(&mut w, request, CloseAnswer::Cancel),
        Some(Transition::Stay)
    ));
    assert!(
        flow.picked(picker, w.file_source(), Ok::<_, ()>(Some("late".into())))
            .is_none()
    );
    let p = editor(w.active_mut());
    assert_eq!(p.destination(), None);
    assert_eq!(p.draft().expect("draft").text(), "draft");
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn refusal_during_save_as_invalidates_the_picker_even_without_an_edit() {
    let mut p = opened();
    insert(&mut p, "mine ");
    let mut pending = FileLifecycle::default();
    let job = save(&mut pending, &p);
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::SaveAs, Document(&p))
        .expect("picker");
    DISK.with_borrow_mut(|disk| disk.deny = true);
    assert!(matches!(
        finish(&mut pending, &mut p, job),
        FileCompletion::Failed
    ));
    install("taken", "other");
    assert!(matches!(
        flow.picked(picker, Document(&p), Ok::<_, ()>(Some("taken".into()))),
        Some(PickerCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert!(flow.confirm_replace(Document(&p)).is_none());
    assert_eq!(on_disk("taken").as_deref(), Some("other"));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
    assert!(Document(&p).retry().is_some());
}

#[test]
fn ordinary_save_verified_against_the_original_ends_uncertainty() {
    let mut p = opened();
    insert(&mut p, "mine ");
    let mut flow = FileLifecycle::default();
    let first = save(&mut flow, &p);
    assert!(matches!(
        flow.deliver_document(first.execute(uncertain_files()), &mut p),
        Some(FileCompletion::Failed)
    ));
    assert!(Document(&p).retry().is_some());
    let retry = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Saved
    ));
    assert!(p.save_refusal().is_none());
    assert!(!p.needs_confirmation());
}

fn denied_create() -> Files {
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.create = |_, _| Err(ErrorKind::PermissionDenied.into());
    files
}

#[test]
fn untitled_retry_has_no_original_at_either_name() {
    for name in ["first", "other"] {
        DISK.set(Disk::default());
        let mut p = Presenter::untitled();
        insert(&mut p, "draft");
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let first = select(&mut flow, &p, "first");
        assert!(matches!(
            flow.deliver_document(first.execute(denied_create()), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert_eq!(failure(&flow), Some(FileError::Denied));
        let retry = select(&mut flow, &p, name);
        assert!(matches!(
            finish(&mut flow, &mut p, retry),
            FileCompletion::Saved
        ));
        assert_eq!(p.destination(), Some(Path::new(name)));
        assert_eq!(on_disk(name).as_deref(), Some("draft"));
        assert!(p.save_refusal().is_none());
    }
}

#[test]
fn denied_save_as_distinguishes_the_bound_name_before_and_after_switching_tabs() {
    for parked in [false, true] {
        DISK.set(Disk::default());
        install("a/Note", INITIAL);
        let Some(Opened::Editable(p)) = FILES.open("a/Note".into()) else {
            panic!("editable")
        };
        let mut w = WindowSessions::new(Screen::Example(p));
        let owner = w.active_id().expect("owner");
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        insert(editor(w.active_mut()), "draft");
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let first = select(&mut flow, editor(w.active_mut()), "b/Note");
        let work = w.start_write(&mut flow, first).expect("write");
        if parked {
            assert!(w.activate(other));
        }
        assert!(matches!(
            w.deliver_write(&mut flow, work.execute(denied_create())),
            Some((_, FileCompletion::Failed))
        ));
        if parked {
            assert_eq!(
                w.take_parked_error(owner),
                Some((FileKind::SaveAs, FileError::Denied))
            );
            assert!(w.activate(owner));
        }
        for _ in 0..2 {
            let feedback = editor(w.active_mut()).save_refusal().expect("refusal");
            assert_eq!(feedback.notice_name(), "b/Note");
            assert_eq!(
                feedback.detail(),
                labels::save_reason("b/Note", labels::DENIED)
            );
            assert!(w.activate(other));
            assert!(w.activate(owner));
        }
    }
}

#[cfg(windows)]
#[test]
fn save_as_reports_busy_during_binding_and_review() {
    for review in [false, true] {
        let mut p = opened();
        insert(&mut p, "mine ");
        let mut files = FILES;
        let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
            unreachable!()
        };
        if review {
            fixture.probe = |_| Err(io::Error::from_raw_os_error(33));
        } else {
            fixture.same_destination = |_, _| Err(io::Error::from_raw_os_error(32));
        }
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = select(&mut flow, &p, if review { "bound" } else { "other" });
        assert!(matches!(
            flow.deliver_document(job.execute(files), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert_eq!(failure(&flow), Some(FileError::InUse));
        assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
    }
}

#[test]
fn refused_destination_replaces_saved_feedback_but_keeps_earlier_uncertainty() {
    for error in [FileError::OpenElsewhere, FileError::Unverified] {
        let mut p = opened();
        insert(&mut p, "mine ");
        let mut flow = FileLifecycle::default();
        let first = save(&mut flow, &p);
        assert!(matches!(
            flow.deliver_document(first.execute(uncertain_files()), &mut p),
            Some(FileCompletion::Failed)
        ));
        let copy = select(&mut flow, &p, "B");
        assert!(matches!(
            finish(&mut flow, &mut p, copy),
            FileCompletion::Saved
        ));
        flow.open_menu();
        let job = select(&mut flow, &p, "C");
        let target = if error == FileError::Unverified {
            DISK.with_borrow_mut(|d| d.deny_identity = true);
            p.file_details()
                .expect("details")
                .open_target()
                .expect("bound")
        } else {
            PathBuf::from("C").into()
        };
        let delivery = job.execute_with_tabs(FILES, OpenId::new(), &[(OpenId::new(), target)]);
        assert!(matches!(
            flow.deliver_document(delivery, &mut p),
            Some(FileCompletion::Failed)
        ));
        assert_eq!(failure(&flow), Some(error));
        flow.dismiss();
        let feedback = p.save_refusal().expect("feedback");
        assert_eq!(feedback.message(), error.message());
        assert_eq!(
            feedback.notice_name(),
            labels::notice_with_earlier("C", "bound")
        );
        assert_eq!(
            feedback.detail(),
            labels::earlier_save(&labels::save_reason("C", error.message()), "bound")
        );
        assert!(feedback.retry().is_none());
        assert_eq!(p.destination(), Some(Path::new("B")));
    }
}

#[test]
fn unrelated_refusal_does_not_end_create_only_retry() {
    let mut p = opened();
    insert(&mut p, "mine ");
    let mut flow = FileLifecycle::default();
    DISK.with_borrow_mut(|d| d.deny = true);
    let first = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, first),
        FileCompletion::Failed
    ));
    let denied = Document(&p).retry().expect("denial").clone();
    let job = select(&mut flow, &p, "other");
    let delivery = job.execute_with_tabs(
        FILES,
        OpenId::new(),
        &[(OpenId::new(), PathBuf::from("other").into())],
    );
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(
        p.save_refusal().expect("feedback").message(),
        FileError::OpenElsewhere.message()
    );
    assert_eq!(Document(&p).retry(), Some(&denied));
    install("taken", "keep");
    let retry = select(&mut flow, &p, "taken");
    assert!(matches!(
        finish(&mut flow, &mut p, retry),
        FileCompletion::Failed
    ));
    assert_eq!(failure(&flow), Some(FileError::Exists));
    assert!(flow.confirm_replace(Document(&p)).is_none());
    assert_eq!(on_disk("taken").as_deref(), Some("keep"));
}

#[test]
fn parked_results_name_the_folder_even_when_the_front_tab_also_has_that_name() {
    DISK.set(Disk::default());
    install("front/Note", INITIAL);
    let Some(Opened::Editable(front)) = FILES.open("front/Note".into()) else {
        panic!("editable")
    };
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let owner = w.active_id().expect("owner");
    let other = w.add_background(Screen::Example(front));
    let mut flow = FileLifecycle::default();
    let mut files = FILES;
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.create =
        |_, _| Err(pell_actions::files::SaveError::unclear(ErrorKind::StorageFull.into()).into());
    for (path, backend) in [
        ("a/First", files),
        ("b/Note", FILES),
        ("c/Note", denied_create()),
    ] {
        assert!(w.active_id() == Some(owner) || w.activate(owner));
        flow.open_menu();
        let job = select(&mut flow, editor(w.active_mut()), path);
        let work = w.start_write(&mut flow, job).expect("write");
        assert!(w.activate(other));
        let (_, result) = w
            .deliver_write(&mut flow, work.execute(backend))
            .expect("receipt");
        if path == "b/Note" {
            assert!(matches!(result, FileCompletion::Saved));
            let (_, Screen::Example(p)) = w.items().find(|(id, _)| *id == owner).expect("owner")
            else {
                panic!("editor")
            };
            assert_eq!(
                p.save_refusal().expect("feedback").notice_name(),
                labels::notice_with_earlier(path, "a/First")
            );
        } else {
            let name = w.recorded_save(owner).expect("recorded").notice_name();
            w.take_parked_error(owner).expect("failure");
            assert!(name.starts_with(path), "{name}");
        }
    }
}

#[test]
fn rejected_write_admission_temporarily_hides_an_earlier_save() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    insert(editor(w.active_mut()), "mine ");
    let first = save(&mut flow, editor(w.active_mut()));
    let work = w.start_write(&mut flow, first).expect("admitted");
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(uncertain_files())),
        Some((_, FileCompletion::Failed))
    ));
    let attempt = w.file_source().retry().expect("unclear").clone();
    let job = select(&mut flow, editor(w.active_mut()), "new");
    insert(editor(w.active_mut()), "later ");
    assert!(matches!(
        w.start_write(&mut flow, job),
        Err(FileError::Stale)
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert_eq!(flow.phase().path(), Some(Path::new("new")));
    let p = editor(w.active_mut());
    assert!(flow.save_feedback(p, None).is_none());
    flow.dismiss();
    let prior = flow.save_feedback(p, None).expect("recorded feedback");
    assert_eq!(prior.retry(), Some(&attempt));
    assert_eq!(prior.entries.len(), 1);
    assert_eq!(prior.entries[0].id, attempt.id);
}

#[test]
fn foreign_stale_write_cannot_record_a_failure_on_the_receiving_tab() {
    let source = opened();
    let mut pending = FileLifecycle::default();
    let held = save(&mut pending, &source).execute(FILES);
    let mut flow = FileLifecycle::default();
    let stale = save(&mut flow, &source).execute(FILES);
    let mut other = Presenter::untitled();
    assert!(matches!(
        flow.deliver_document(stale, &mut other),
        Some(FileCompletion::Failed)
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert!(other.save_refusal().is_none());
    drop(held);
}

#[test]
fn panel_shows_denied_destination_after_a_saved_copy_and_an_earlier_unclear_write() {
    let mut p = opened();
    insert(&mut p, "mine ");
    let mut flow = FileLifecycle::default();
    let first = save(&mut flow, &p);
    assert!(matches!(
        flow.deliver_document(first.execute(uncertain_files()), &mut p),
        Some(FileCompletion::Failed)
    ));
    let copy = select(&mut flow, &p, "b/Copy");
    assert!(matches!(
        finish(&mut flow, &mut p, copy),
        FileCompletion::Saved
    ));
    assert_eq!(p.save_refusal().expect("earlier").id, flow.generation());
    flow.open_menu();
    let next = select(&mut flow, &p, "c/Third");
    let attempt = flow.generation();
    assert!(matches!(
        flow.deliver_document(next.execute(denied_create()), &mut p),
        Some(FileCompletion::Failed)
    ));
    flow.open_menu();
    let feedback = flow.save_feedback(&p, None).expect("recorded refusal");
    assert_eq!(feedback.id, attempt);
    assert_eq!(
        feedback.notice_name(),
        labels::notice_with_earlier("c/Third", "bound")
    );
    assert_eq!(
        feedback.detail(),
        labels::earlier_save(&labels::save_reason("Third", labels::DENIED), "bound")
    );
}

#[test]
fn discarding_a_denied_tab_removes_its_feedback_with_it() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("owner");
    w.add_background(Screen::Example(Presenter::untitled()));
    insert(editor(w.active_mut()), "mine ");
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(w.active_mut()));
    DISK.with_borrow_mut(|d| d.deny = true);
    let work = w.start_write(&mut flow, job).expect("write");
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(FILES)),
        Some((_, FileCompletion::Failed))
    ));
    assert_eq!(failure(&flow), Some(FileError::Denied));
    assert_eq!(
        w.recorded_save(owner).expect("recorded").message(),
        labels::DENIED
    );
    let retry = select(&mut flow, editor(w.active_mut()), "another");
    insert(editor(w.active_mut()), "later ");
    assert!(matches!(
        w.start_write(&mut flow, retry),
        Err(FileError::Stale)
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    let p = editor(w.active_mut());
    assert!(flow.save_feedback(p, None).is_none());
    flow.dismiss();
    assert!(
        flow.save_feedback(p, Some(labels::DOCUMENT_CHANGED))
            .is_none()
    );
    assert_eq!(
        flow.save_feedback(p, None).expect("restored").message(),
        labels::DENIED
    );
    checked_close(&mut w, CloseScope::Tab, 0);
    let Transition::Confirm(d) = Decision::start(editor(w.active_mut()), Continuation::Close)
    else {
        panic!("dirty")
    };
    let request = d.request();
    assert!(matches!(
        w.answer_decision(d, request, CloseAnswer::Discard),
        Transition::Proceed(_)
    ));
    assert_eq!(w.finish_close(), pell_views::CloseStep::Removed(owner));
    assert!(w.recorded_save(owner).is_none());
    assert!(editor(w.active_mut()).save_refusal().is_none());
}

fn ask(p: &mut Presenter, next: Continuation) -> Decision {
    let Transition::Confirm(d) = Decision::start(p, next) else {
        panic!("this document must be protected")
    };
    d
}

fn discard(w: &mut WindowSessions) {
    let d = ask(editor(w.active_mut()), Continuation::Close);
    let request = d.request();
    assert!(matches!(
        w.answer_decision(d, request, CloseAnswer::Discard),
        Transition::Proceed(Continuation::Close)
    ));
}

#[test]
fn unavailable_survives_unknown_replacement_and_cancel_until_the_held_file_returns() {
    for refused in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let original = take_file("bound");
        let mut flow = FileLifecycle::default();
        if refused {
            let p = editor(w.active_mut());
            let job = save(&mut flow, p);
            assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
            assert!(flow.review().expect("missing").is_missing());
            flow.dismiss();
        } else {
            assert!(recheck(&mut w));
        }
        DISK.with_borrow_mut(|d| d.deny_probe = true);
        assert!(!recheck(&mut w));
        DISK.with_borrow_mut(|d| d.deny_probe = false);
        install("bound", INITIAL);
        assert_eq!(recheck(&mut w), !refused);
        assert!(editor(w.active_mut()).original_unavailable());
        assert!(!w.active().expect("same body").dirty());

        // Reading a replacement, a failed read and Cancel all leave the
        // original in the window, with the same protection.
        let replacement = FILES.open("bound".into()).expect("new file");
        let failed = Files {
            inspect: |_| Inspection::new(|_| Err(ReadError::Failed)),
            ..FILES
        };
        assert!(failed.open("bound".into()).is_none());
        let p = editor(w.active_mut());
        let decision = ask(p, Continuation::Open(replacement));
        let request = decision.request();
        assert!(matches!(
            decision.answer(p, request, CloseAnswer::Cancel),
            Transition::Stay
        ));
        assert!(p.original_unavailable());
        flow.open_menu();
        let job = select(&mut flow, p, "bound");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert_eq!(failure(&flow), Some(FileError::Exists));
        assert!(flow.confirm_replace(Document(p)).is_none());
        assert_eq!(DISK.with_borrow(|d| d.writes), 0);
        put_file("bound", original);
        assert!(recheck(&mut w));
        assert!(!w.active().expect("restored").needs_confirmation());
        assert!(editor(w.active_mut()).request_close().is_none());
    }
}

#[test]
fn missing_while_picking_and_after_a_collision_never_grants_replacement() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::SaveAs, w.file_source())
        .expect("picker");
    take_file("bound");
    assert!(recheck(&mut w));
    install("taken", "other writer");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, w.file_source(), Ok::<_, ()>(Some("taken".into())))
    else {
        panic!("create only")
    };
    let p = editor(w.active_mut());
    assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
    assert!(flow.review().is_none() && p.original_unavailable());
    let job = select(&mut flow, p, "fresh");
    assert!(matches!(finish(&mut flow, p, job), FileCompletion::Saved));
    assert_eq!(on_disk("taken").as_deref(), Some("other writer"));
    assert_eq!(on_disk("fresh").as_deref(), Some(INITIAL));
    assert!(!p.needs_confirmation());
}

#[test]
fn new_evidence_retires_pending_accepted_and_initially_clean_answers() {
    use pell_views::CloseStep;
    for (pending, edited) in [(true, true), (false, true), (false, false)] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        if edited {
            insert(editor(w.active_mut()), "mine");
        }
        let mut other = Presenter::untitled();
        insert(&mut other, "second");
        let second = w.add_background(Screen::Example(other));
        if edited {
            checked_close(&mut w, CloseScope::Window, 0);
        } else {
            check_bound_file(&mut w, CloseScope::Window);
        }
        let work = w.start_recheck().expect("comparison");
        take_file("bound");
        let reply = work.execute(FILES);
        if pending {
            let p = editor(w.active_mut());
            let d = ask(p, Continuation::Close);
            let old = d.request();
            assert!(w.finish_recheck(reply));
            let Transition::Confirm(d) = w.answer_decision(d, old, CloseAnswer::Discard) else {
                panic!("stale")
            };
            let fresh = d.request();
            assert_ne!(fresh.id(), old.id());
            assert!(matches!(
                w.answer_decision(d, fresh, CloseAnswer::Cancel),
                Transition::Stay
            ));
            w.cancel_close();
            assert_eq!(w.count(), 2);
            continue;
        }
        if edited {
            discard(&mut w);
        }
        assert_eq!(w.finish_close(), CloseStep::Review(second));
        assert!(w.activate(second));
        assert!(w.finish_recheck(reply));
        discard(&mut w);
        let first = w.at(0).expect("first").0;
        assert_eq!(w.finish_close(), CloseStep::Changed(first));
        assert_eq!(w.count(), 2);
        assert!(w.at(0).expect("first").1.needs_confirmation());
    }
}

#[test]
fn first_unsettled_copy_advances_through_retries_even_with_late_text() {
    use pell_views::presentation::files::SaveEvidence;
    for edit in [false, true] {
        for late in [false, true] {
            DISK.set(Disk {
                unsettled: true,
                ..Default::default()
            });
            let mut p = Presenter::untitled();
            insert(&mut p, "one");
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let job = select(&mut flow, &p, "first");
            assert!(matches!(
                finish(&mut flow, &mut p, job),
                FileCompletion::Saved
            ));
            assert!(p.can_save() && p.needs_confirmation());
            assert_eq!(
                p.save_refusal().expect("receipt").message(),
                labels::UNSETTLED_WRITE
            );
            assert_eq!(p.save_status(), labels::CHECK_SAVE);
            assert!(!p.file_identity().expect("text").modified);
            if edit {
                insert(&mut p, "two");
            }
            let job = save(&mut flow, &p);
            let reply = job.execute(FILES);
            if late {
                insert(&mut p, "three");
            }
            assert!(matches!(
                flow.deliver_document(reply, &mut p),
                Some(FileCompletion::Saved)
            ));
            let state = p.save_refusal().expect("still unsettled");
            assert_eq!(state.entries.len(), 1);
            let SaveEvidence::Unsettled { version, unchanged } = &state.entries[0].evidence else {
                panic!("unsettled")
            };
            assert_eq!(*unchanged, !edit);
            assert_eq!(
                state.message(),
                if edit {
                    labels::UNSETTLED_WRITE
                } else {
                    labels::UNSETTLED_CHECK
                }
            );
            assert_eq!(version.text(), on_disk("first").expect("checked"));
            DISK.with_borrow_mut(|d| d.unsettled = false);
            let job = save(&mut flow, &p);
            assert!(matches!(
                finish(&mut flow, &mut p, job),
                FileCompletion::Saved
            ));
            assert!(!p.needs_confirmation());
            assert!(p.save_refusal().is_none());
        }
    }
}

#[test]
fn unclear_and_unsettled_share_only_the_verified_ordinary_chain() {
    let mut p = opened();
    let mut flow = FileLifecycle::default();
    for count in 1..=2 {
        let job = save(&mut flow, &p);
        assert!(matches!(
            flow.deliver_document(job.execute(uncertain_files()), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert_eq!(p.save_refusal().expect("attempts").entries.len(), count);
    }
    DISK.with_borrow_mut(|d| d.unsettled = true);
    let job = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Saved
    ));
    assert_eq!(p.save_refusal().expect("one chain").entries.len(), 1);
    DISK.with_borrow_mut(|d| d.unsettled = false);
    let job = save(&mut flow, &p);
    let reply = job.execute(FILES);
    insert(&mut p, "newer");
    assert!(matches!(
        flow.deliver_document(reply, &mut p),
        Some(FileCompletion::Saved)
    ));
    let state = p.save_refusal().expect("older text");
    assert_eq!(state.entries.len(), 1);
    assert_eq!(state.message(), labels::SAVE_CURRENT_TEXT);
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo");
    assert!(p.needs_confirmation());
    install("bound", "outside");
    let job = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Failed
    ));
    assert!(p.needs_confirmation());
    let copy = select(&mut flow, &p, "copy");
    assert!(matches!(
        finish(&mut flow, &mut p, copy),
        FileCompletion::Saved
    ));
    let job = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Saved
    ));
    assert!(p.needs_confirmation());
    assert_eq!(on_disk("bound").as_deref(), Some("outside"));
}

#[test]
fn every_exit_renews_a_delivered_save_until_discard_or_resolution() {
    for modified in [false, true] {
        for (next, title) in [
            (Continuation::Close, "Close this document?"),
            (Continuation::New, "Start a new note?"),
            (
                Continuation::Open(Opened::Editable(Presenter::untitled())),
                "Open another file?",
            ),
        ] {
            let mut p = opened();
            let mut flow = FileLifecycle::default();
            let job = save(&mut flow, &p);
            assert!(matches!(
                flow.deliver_document(job.execute(uncertain_files()), &mut p),
                Some(FileCompletion::Failed)
            ));
            if modified {
                insert(&mut p, "edit");
            }
            let decision = ask(&mut p, next);
            let old = decision.request();
            assert_eq!(old.has_edits(), modified);
            assert_eq!(old.title(true).starts_with("Save before"), modified);
            assert_eq!(
                p.close_files(old),
                [("bound".into(), labels::UNCLEAR_DOCUMENT)]
            );
            flow.set_decision(decision);
            let job = select(&mut flow, &p, "copy");
            assert!(matches!(
                finish(&mut flow, &mut p, job),
                FileCompletion::Saved
            ));
            let d = flow.take_decision().expect("fresh decision");
            let fresh = d.request();
            assert_ne!(old.id(), fresh.id());
            assert_eq!(p.close_item(&fresh).expect("new name").0, "copy");
            assert!(p.close_files(old).is_empty());
            assert_eq!(
                p.close_files(fresh),
                [("bound".into(), labels::UNCLEAR_DOCUMENT)]
            );
            assert_eq!(fresh.title(true), title);
            assert_eq!(
                fresh.summary(true),
                "Discard closes this document without keeping a recovery copy. It won't delete the files listed here."
            );
            assert_eq!(Document(&p).leave_save(fresh), Some(FileCommand::Save));
            assert!(matches!(
                Decision::start(&mut p, Continuation::Close),
                Transition::Stay
            ));
            let Transition::Confirm(d) = d.answer(&mut p, old, CloseAnswer::Discard) else {
                panic!("stale answer")
            };
            assert!(matches!(
                d.answer(&mut p, fresh, CloseAnswer::Discard),
                Transition::Proceed(_)
            ));
        }
    }
}

#[test]
fn cancel_after_two_answers_keeps_three_tabs_and_the_completed_save() {
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(opened()));
    insert(editor(w.active_mut()), "saved");
    let origin = w.active_id().expect("original");
    let [second, third] = ["second", "third"].map(|text| {
        let mut p = Presenter::untitled();
        insert(&mut p, text);
        w.add_background(Screen::Example(p))
    });
    let mut flow = FileLifecycle::default();
    checked_close(&mut w, CloseScope::Window, 0);
    flow.set_decision(ask(editor(w.active_mut()), Continuation::Close));
    let job = flow.start_save(w.file_source()).expect("save");
    let work = w.start_write(&mut flow, job).expect("writer");
    assert!(matches!(
        w.deliver_write(&mut flow, work.execute(FILES)),
        Some((_, FileCompletion::Proceed(Continuation::Close)))
    ));
    assert_eq!(w.finish_close(), CloseStep::Review(second));
    assert!(w.activate(second));
    discard(&mut w);
    assert_eq!(w.finish_close(), CloseStep::Review(third));
    assert!(w.activate(third));
    let d = ask(editor(w.active_mut()), Continuation::Close);
    let request = d.request();
    assert!(matches!(
        w.answer_decision(d, request, CloseAnswer::Cancel),
        Transition::Stay
    ));
    assert_eq!(w.cancel_close(), Some(origin));
    assert!(w.activate(origin));
    assert_eq!(w.count(), 3);
    assert!(!w.active().expect("saved").needs_confirmation());
    assert_eq!(
        on_disk("bound").as_deref(),
        Some("\u{feff}savedoriginal\r\n")
    );
    assert_eq!(w.finish_close(), CloseStep::Stale);
}

#[test]
fn edits_switches_and_opens_invalidate_a_close_attempt() {
    use pell_views::CloseStep;
    for action in ["edit", "switch", "open", "unanswered"] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let owner = w.active_id().expect("owner");
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        take_file("bound");
        assert!(recheck(&mut w));
        checked_close(&mut w, CloseScope::Tab, 0);
        if action != "unanswered" {
            discard(&mut w);
        }
        match action {
            "edit" => {
                let p = editor(w.active_mut());
                insert(p, "later");
                p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
                    .expect("undo");
            }
            "switch" => {
                assert!(w.activate(other));
                assert!(w.activate(owner));
            }
            "open" => {
                w.add_background(Screen::Example(Presenter::untitled()));
            }
            _ => {}
        }
        let expected = if action == "edit" {
            CloseStep::Changed(owner)
        } else {
            CloseStep::Stale
        };
        assert_eq!(w.finish_close(), expected, "{action}");
        assert_eq!(w.active_id(), Some(owner));
        assert!(w.active().expect("open").needs_confirmation());
    }
}

#[test]
fn missing_and_unclear_are_independent_even_when_a_copy_reuses_the_name() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(w.active_mut()));
    assert!(matches!(
        flow.deliver_document(job.execute(uncertain_files()), editor(w.active_mut())),
        Some(FileCompletion::Failed)
    ));
    take_file("bound");
    assert!(recheck(&mut w));
    let p = editor(w.active_mut());
    assert!(p.original_unavailable());
    let decision = ask(p, Continuation::Close);
    let request = decision.request();
    assert_eq!(
        p.close_files(request),
        [
            ("bound".into(), labels::ORIGINAL_UNAVAILABLE),
            ("bound".into(), labels::UNCLEAR_DOCUMENT),
        ]
    );
    assert!(matches!(
        decision.answer(p, request, CloseAnswer::Cancel),
        Transition::Stay
    ));
    DISK.with_borrow_mut(|d| d.unsettled = true);
    let recreate = select(&mut flow, p, "bound");
    assert!(matches!(
        finish(&mut flow, p, recreate),
        FileCompletion::Saved
    ));
    assert!(!p.original_unavailable());
    assert_eq!(
        p.save_refusal().expect("separate attempts").entries.len(),
        2
    );
    DISK.with_borrow_mut(|d| d.unsettled = false);
    let retry = save(&mut flow, p);
    assert!(matches!(finish(&mut flow, p, retry), FileCompletion::Saved));
    assert_eq!(
        p.save_refusal().expect("original evidence").entries.len(),
        1
    );
    assert!(p.needs_confirmation());
    checked_close(&mut w, CloseScope::Tab, 0);
    discard(&mut w);
    assert!(matches!(
        w.finish_close(),
        pell_views::CloseStep::Removed(_)
    ));
}

#[test]
fn unavailable_front_and_parked_notes_keep_every_exit_pending_until_answered() {
    use pell_views::CloseStep;
    for refused in [false, true] {
        for edited in [false, true] {
            let mut w = WindowSessions::new(Screen::Example(opened()));
            let note = w.active_id().expect("note");
            let mut flow = FileLifecycle::default();
            take_file("bound");
            if edited {
                insert(editor(w.active_mut()), "mine");
            }
            if refused {
                let p = editor(w.active_mut());
                let job = save(&mut flow, p);
                assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
                assert!(flow.review().expect("conflict").is_missing());
                flow.dismiss();
            } else {
                assert!(recheck(&mut w));
            }
            for next in [
                Continuation::New,
                Continuation::Open(Opened::Editable(Presenter::untitled())),
            ] {
                let p = editor(w.active_mut());
                let decision = ask(p, next);
                let request = decision.request();
                assert!(matches!(
                    decision.answer(p, request, CloseAnswer::Cancel),
                    Transition::Stay
                ));
                assert!(p.original_unavailable());
            }
            for window in [false, true] {
                if window {
                    checked_close(&mut w, CloseScope::Window, 0);
                } else {
                    checked_close(&mut w, CloseScope::Tab, 0);
                }
                let decision = ask(editor(w.active_mut()), Continuation::Close);
                let request = decision.request();
                assert!(matches!(
                    w.answer_decision(decision, request, CloseAnswer::Cancel),
                    Transition::Stay
                ));
                w.cancel_close();
                assert_eq!(w.finish_close(), CloseStep::Stale);
                assert_eq!(w.active_id(), Some(note));
            }
            let front = w.add(Screen::Example(Presenter::untitled()));
            checked_close(&mut w, CloseScope::Window, 0);
            assert_eq!(w.finish_close(), CloseStep::Review(note));
            assert!(w.activate(note));
            assert_eq!(w.active().expect("original").dirty(), edited);
            discard(&mut w);
            assert_eq!(w.finish_close(), CloseStep::Window);
            assert_eq!(w.count(), 2);
            assert!(w.activate(front));
        }
    }
}

#[test]
fn parked_tab_mark_and_unsaved_filter_follow_protection_without_an_edit() {
    use pell_views::presentation::shell::{OpenState, OpenTabs, tabs};
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let note = w.active_id().expect("note");
    let original = take_file("bound");
    let reply = w.start_recheck().expect("probe").execute(FILES);
    let front = w.add(Screen::Example(Presenter::untitled()));
    let mut seen = OpenState::default();
    let mut list = OpenTabs::default();
    list.set_unsaved_only(true);
    assert!(seen.changed(w.items(), front));
    assert!(list.replace(w.items().map(|(id, s)| (id, s.details())), front));
    assert_eq!(list.rows().count(), 0);
    assert!(w.finish_recheck(reply));
    assert!(seen.changed(w.items(), front));
    assert!(!seen.changed(w.items(), front));
    assert!(!w.at(0).expect("parked").1.dirty());
    let strip = tabs(w.items().map(|(id, s)| (id, s.details())), front);
    assert!(strip[0].modified && !strip[0].active);
    assert!(list.replace(w.items().map(|(id, s)| (id, s.details())), front));
    assert_eq!(list.rows().map(|row| row.id).collect::<Vec<_>>(), [note]);
    let row = list.rows().next().expect("marked row");
    assert_eq!(row.status, strip[0].status);
    assert_eq!(row.status.label("bound"), "bound · Check before closing");
    put_file("bound", original);
    assert!(w.activate(note));
    assert!(recheck(&mut w));
    assert!(list.replace(w.items().map(|(id, s)| (id, s.details())), note));
    assert_eq!(list.rows().count(), 0);
}

#[test]
fn missing_discovered_by_save_as_survives_denial_and_a_racing_creation() {
    for race in [false, true] {
        let mut p = opened();
        take_file("bound");
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = select(&mut flow, &p, "bound");
        let mut files = denied_create();
        if race {
            let CheckedFiles::Fixture(f) = &mut files.checked else {
                unreachable!()
            };
            f.create = |_, _| {
                install("bound", INITIAL);
                Err(ErrorKind::AlreadyExists.into())
            };
        }
        assert!(matches!(
            flow.deliver_document(job.execute(files), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert_eq!(
            failure(&flow),
            Some(if race {
                FileError::Exists
            } else {
                FileError::Denied
            })
        );
        assert!(flow.review().is_none());
        assert!(flow.confirm_replace(Document(&p)).is_none());
        assert!(p.original_unavailable());
        assert!(!p.file_identity().expect("unchanged").modified);
        let d = ask(&mut p, Continuation::Close);
        let request = d.request();
        assert_eq!(
            p.close_files(request),
            [("bound".into(), labels::ORIGINAL_UNAVAILABLE)]
        );
        assert!(matches!(
            d.answer(&mut p, request, CloseAnswer::Cancel),
            Transition::Stay
        ));
        assert_eq!(p.draft().expect("last copy").text(), INITIAL);
        assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
    }
}

#[test]
fn newer_input_ends_the_window_walk_and_keeps_the_edited_save_status() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    insert(editor(w.active_mut()), "one");
    DISK.with_borrow_mut(|d| d.unsettled = true);
    let mut flow = FileLifecycle::default();
    checked_close(&mut w, CloseScope::Window, 0);
    flow.set_decision(ask(editor(w.active_mut()), Continuation::Close));
    let job = flow.start_save(w.file_source()).expect("save");
    let reply = w
        .start_write(&mut flow, job)
        .expect("admitted")
        .execute(FILES);
    insert(editor(w.active_mut()), "two");
    assert!(matches!(
        w.deliver_write(&mut flow, reply),
        Some((_, FileCompletion::Failed))
    ));
    assert_eq!(failure(&flow), Some(FileError::Stale));
    assert!(flow.decision().is_none());
    let p = editor(w.active_mut());
    assert_eq!(p.save_status(), labels::MODIFIED);
    assert!(p.needs_confirmation() && p.pending_close().is_none());
    assert!(
        p.save_refusal()
            .expect("unsettled")
            .current_receipt()
            .is_some()
    );
    assert_eq!(w.cancel_close(), None);
    assert_eq!(w.count(), 1);
}

#[test]
fn the_original_returning_ends_a_clean_question_without_closing() {
    for edited in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let original = take_file("bound");
        assert!(recheck(&mut w));
        if edited {
            insert(editor(w.active_mut()), "new");
        }
        checked_close(&mut w, CloseScope::Window, 0);
        let decision = ask(editor(w.active_mut()), Continuation::Close);
        let old = decision.request();
        let mut flow = FileLifecycle::default();
        flow.set_decision(decision);
        put_file("bound", original);
        assert!(recheck(&mut w));
        flow.refresh_decision(editor(w.active_mut()));
        if edited {
            let new = flow.decision().expect("edits remain").request();
            assert_ne!(old.id(), new.id());
            assert!(!new.has_protection());
            assert!(matches!(
                flow.answer_leave(&mut w, new, CloseAnswer::Cancel),
                Some(Transition::Stay)
            ));
        } else {
            assert!(flow.decision().is_none());
            assert!(editor(w.active_mut()).pending_close().is_none());
        }
        assert!(!editor(w.active_mut()).answer_close(&old, CloseAnswer::Discard));
        assert_eq!(w.count(), 1);
        // Only Cancel ended the workspace walk. A presenter-only refresh
        // leaves its outstanding answer for the final evidence check.
        let expected = if edited {
            pell_views::CloseStep::Stale
        } else {
            pell_views::CloseStep::Changed(w.active_id().expect("restored note"))
        };
        assert_eq!(w.finish_close(), expected);
    }
}

#[test]
fn a_recheck_retires_the_whole_walk_when_the_only_reason_ends() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let original = take_file("bound");
    assert!(recheck(&mut w));
    checked_close(&mut w, CloseScope::Window, 0);
    let mut flow = FileLifecycle::default();
    flow.set_decision(ask(editor(w.active_mut()), Continuation::Close));
    put_file("bound", original);
    assert!(recheck(&mut w));
    w.refresh_file_decision(&mut flow);
    assert!(flow.decision().is_none());
    assert_eq!(w.cancel_close(), None);
    assert_eq!(w.count(), 1);
}

#[test]
fn a_replacement_review_expires_when_the_original_disappears() {
    for picking in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let mut flow = FileLifecycle::default();
        install("other", "theirs");
        flow.open_menu();
        let p = editor(w.active_mut());
        let job = select(&mut flow, p, "other");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert!(flow.review().expect("replace").can_replace());
        let picker = picking.then(|| {
            flow.start_picker(FileKind::SaveAs, w.file_source())
                .expect("picker")
        });
        let original = take_file("bound");
        assert!(recheck(&mut w));
        flow.refresh_decision(editor(w.active_mut()));
        if let Some(picker) = picker {
            assert!(
                flow.picked(picker, w.file_source(), Ok::<_, ()>(None))
                    .is_none()
            );
        }
        assert!(flow.review().is_none());
        put_file("bound", original);
        assert!(recheck(&mut w));
        assert!(flow.confirm_replace(w.file_source()).is_none());
        assert_eq!(on_disk("other").as_deref(), Some("theirs"));
    }
}

#[test]
fn restored_original_does_not_upgrade_a_missing_file_picker_to_replace() {
    for refresh in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let mut flow = FileLifecycle::default();
        let original = take_file("bound");
        let p = editor(w.active_mut());
        let job = save(&mut flow, p);
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert!(flow.review().expect("missing").is_missing());
        put_file("bound", original);
        assert!(recheck(&mut w));
        let p = editor(w.active_mut());
        assert!(!p.original_unavailable());
        if refresh {
            flow.refresh_decision(p);
            assert!(flow.review().is_none());
        }
        install("other", "keep");
        let job = select(&mut flow, p, "other");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert_eq!(failure(&flow), Some(FileError::Exists));
        assert!(flow.review().is_none());
        assert!(flow.confirm_replace(Document(p)).is_none());
        assert_eq!(on_disk("other").as_deref(), Some("keep"));
    }
}

#[test]
fn an_original_lost_and_restored_during_one_picker_still_requires_a_free_name() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::SaveAs, w.file_source())
        .expect("picker");
    let original = take_file("bound");
    assert!(recheck(&mut w));
    put_file("bound", original);
    assert!(recheck(&mut w));
    install("other", "keep");
    let Some(PickerCompletion::Job(job)) =
        flow.picked(picker, w.file_source(), Ok::<_, ()>(Some("other".into())))
    else {
        panic!("picker")
    };
    assert!(matches!(
        finish(&mut flow, editor(w.active_mut()), job),
        FileCompletion::Failed
    ));
    assert!(flow.review().is_none());
    assert_eq!(on_disk("other").as_deref(), Some("keep"));
}

#[test]
fn an_answered_replace_cannot_start_after_the_bound_file_goes_missing() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    install("other", "theirs");
    flow.open_menu();
    let p = editor(w.active_mut());
    let job = select(&mut flow, p, "other");
    assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
    let replace = flow.confirm_replace(w.file_source()).expect("confirmed");
    take_file("bound");
    assert!(recheck(&mut w));
    assert!(matches!(
        w.start_write(&mut flow, replace),
        Err(FileError::Stale)
    ));
    assert!(w.writer().is_none());
    assert_eq!(on_disk("other").as_deref(), Some("theirs"));
}

#[test]
fn a_protected_tab_changes_its_spoken_state_even_when_the_dot_stays() {
    use pell_views::presentation::shell::{OpenState, OpenTabs, tabs};
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let note = w.active_id().expect("note");
    take_file("bound");
    assert!(recheck(&mut w));
    let mut seen = OpenState::default();
    let mut list = OpenTabs::default();
    for (index, state) in [labels::CHECK_SAVE, labels::MODIFIED, labels::CHECK_SAVE]
        .into_iter()
        .enumerate()
    {
        let p = editor(w.active_mut());
        if index == 1 {
            insert(p, "edit");
        } else if index == 2 {
            p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
                .expect("undo");
        }
        assert!(seen.changed(w.items(), note));
        let strip = tabs(w.items().map(|(id, s)| (id, s.details())), note);
        assert!(list.replace(w.items().map(|(id, s)| (id, s.details())), note));
        let row = list.rows().next().expect("tab");
        assert_eq!(row.status, strip[0].status);
        assert_eq!(row.status.label("bound"), format!("bound · {state}"));
        assert!(row.modified && strip[0].modified);
    }
}

#[test]
fn a_refusal_after_newer_input_ends_the_attempt_but_keeps_the_reason() {
    for composition in [false, true] {
        for next in [
            Continuation::Close,
            Continuation::New,
            Continuation::Open(Opened::Editable(Presenter::untitled())),
        ] {
            let mut w = WindowSessions::new(Screen::Example(opened()));
            insert(editor(w.active_mut()), "first");
            if matches!(next, Continuation::Close) {
                checked_close(&mut w, CloseScope::Window, 0);
            }
            let mut flow = FileLifecycle::default();
            let d = ask(editor(w.active_mut()), next);
            let request = d.request();
            flow.set_decision(d);
            let job = flow.start_save(w.file_source()).expect("save");
            let work = w.start_write(&mut flow, job).expect("writer");
            DISK.with_borrow_mut(|disk| disk.deny = true);
            let p = editor(w.active_mut());
            if composition {
                p.mark_source(&p.source_capture().expect("target"), Some(0..1), "日", None)
                    .expect("compose");
            } else {
                insert(p, "later");
            }
            let before = p.source_input().expect("input").text;
            assert!(matches!(
                w.deliver_write(&mut flow, work.execute(FILES)),
                Some((_, FileCompletion::Failed))
            ));
            assert!(flow.decision().is_none());
            assert_eq!(failure(&flow), Some(FileError::Denied));
            assert_eq!(w.cancel_close(), None);
            let p = editor(w.active_mut());
            assert!(p.pending_close().is_none());
            assert!(!p.answer_close(&request, CloseAnswer::Discard));
            assert_eq!(
                flow.save_feedback(p, None).expect("reason").message(),
                FileError::Denied.message()
            );
            assert_eq!(p.source_input().expect("input").text, before);
            if composition {
                p.unmark_source(&p.source_capture().expect("mark"))
                    .expect("commit");
            }
            assert!(p.draft().is_ok());
            assert!(p.request_new().is_some());
        }
    }
}

#[test]
fn canceling_a_picker_releases_create_only_unless_a_question_remains() {
    for (deciding, refused_first) in [(false, false), (true, false), (true, true)] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let mut flow = FileLifecycle::default();
        let p = editor(w.active_mut());
        insert(p, "edit");
        if deciding {
            flow.set_decision(ask(p, Continuation::New));
        }
        install("other", "theirs");
        flow.open_menu();
        let job = select(&mut flow, p, "other");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert!(flow.review().expect("replace").can_replace());
        let picker = flow
            .start_picker(FileKind::SaveAs, w.file_source())
            .expect("picker");
        let original = take_file("bound");
        assert!(recheck(&mut w));
        w.refresh_file_decision(&mut flow);
        assert!(
            flow.picked(picker, w.file_source(), Ok::<_, ()>(None))
                .is_none()
        );
        assert!(matches!(flow.phase(), FilePhase::Idle));
        put_file("bound", original);
        assert!(recheck(&mut w));
        w.refresh_file_decision(&mut flow);
        assert_eq!(flow.decision().is_some(), deciding);
        flow.open_menu();
        let p = editor(w.active_mut());
        if refused_first {
            // A refusal that offers no retry must not end the restriction
            // while the same question remains open.
            let mut files = FILES;
            let CheckedFiles::Fixture(f) = &mut files.checked else {
                unreachable!()
            };
            f.create = |_, _| Err(ErrorKind::InvalidData.into());
            let refused = select(&mut flow, p, "invalid");
            assert!(matches!(
                flow.deliver_document(refused.execute(files), p),
                Some(FileCompletion::Failed)
            ));
            assert_eq!(failure(&flow), Some(FileError::Invalid));
            assert!(Document(p).retry().is_none());
        }
        let job = select(&mut flow, p, "other");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert_eq!(flow.confirm_replace(Document(p)).is_some(), !deciding);
        assert_eq!(on_disk("other").as_deref(), Some("theirs"));
    }
}

#[test]
fn cancel_without_files_allows_discard_after_another_edit() {
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let mut flow = FileLifecycle::default();
    for answer in [CloseAnswer::Cancel, CloseAnswer::Discard] {
        insert(editor(w.active_mut()), "more");
        checked_close(&mut w, CloseScope::Window, 0);
        let decision = ask(editor(w.active_mut()), Continuation::Close);
        let request = decision.request();
        flow.set_decision(decision);
        let result = flow.answer_leave(&mut w, request, answer);
        if matches!(answer, CloseAnswer::Cancel) {
            assert!(matches!(result, Some(Transition::Stay)));
        } else {
            assert!(matches!(
                result,
                Some(Transition::Proceed(Continuation::Close))
            ));
            assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
        }
    }
}

#[test]
fn closing_save_keeps_a_missing_recheck_for_the_other_tab() {
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let first = w.active_id().expect("first");
    install("second", INITIAL);
    let Some(Opened::Editable(mut note)) = FILES.open("second".into()) else {
        panic!("editable second note");
    };
    insert(&mut note, "edit ");
    let second = w.add_background(Screen::Example(note));
    check_bound_file(&mut w, CloseScope::Window);
    // The original disappears after preflight. A later comparison during
    // the close walk must still invalidate the captured answer.
    take_file("bound");
    let check = w.start_recheck().expect("checking the clean first note");
    assert_eq!(w.finish_close(), CloseStep::Review(second));
    assert!(w.activate(second));
    assert!(
        w.start_recheck().is_none(),
        "the first check still owns the slot"
    );

    let mut flow = FileLifecycle::default();
    flow.set_decision(ask(editor(w.active_mut()), Continuation::Close));
    let job = flow.start_save(w.file_source()).expect("save second");
    let write = w.start_write(&mut flow, job).expect("writer");
    let changed = w.finish_recheck(check.execute(FILES));
    if changed {
        w.refresh_file_decision(&mut flow);
    }
    assert_eq!(w.writer(), Some(second));
    assert!(w.start_recheck().is_none(), "the writer is still running");
    assert!(matches!(
        w.deliver_write(&mut flow, write.execute(FILES)),
        Some((owner, FileCompletion::Proceed(Continuation::Close))) if owner == second
    ));
    assert_eq!(w.finish_close(), CloseStep::Changed(first));
    assert!(changed);
    assert_eq!(w.count(), 2);
    assert_eq!(tab_warning(&w, first), Some(labels::DISK_MISSING));
    assert_eq!(on_disk("second"), Some(format!("{BOM}edit original\r\n")));
    assert!(w.activate(first));
    let p = editor(w.active_mut());
    assert!(p.original_unavailable() && p.needs_confirmation());
    assert_eq!(p.draft().expect("last copy").text(), INITIAL);
}

#[test]
fn a_write_retires_its_own_missing_recheck_even_before_delivery() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let check = w.start_recheck().expect("comparison");
    let original = take_file("bound");
    let missing = check.execute(FILES);
    put_file("bound", original);
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, editor(w.active_mut()));
    let write = w.start_write(&mut flow, job).expect("writer");
    w.window_returned();
    assert!(!w.finish_recheck(missing));
    assert!(!w.active().expect("note").needs_confirmation());
    assert!(w.start_recheck().is_none());
    assert!(matches!(
        w.deliver_write(&mut flow, write.execute(FILES)),
        Some((_, FileCompletion::Saved))
    ));
    let next = w.start_recheck().expect("one queued return");
    assert!(w.start_recheck().is_none());
    assert!(!w.finish_recheck(next.execute(FILES)));
    assert!(w.start_recheck().is_none());
}

#[test]
fn canceling_save_as_from_a_missing_original_keeps_the_same_close_create_only() {
    let mut w = WindowSessions::new(Screen::Example(opened()));
    insert(editor(w.active_mut()), "edit ");
    let original = take_file("bound");
    assert!(recheck(&mut w));
    checked_close(&mut w, CloseScope::Window, 0);
    let mut flow = FileLifecycle::default();
    flow.set_decision(ask(editor(w.active_mut()), Continuation::Close));
    flow.open_menu();
    let picker = flow
        .start_picker(FileKind::SaveAs, w.file_source())
        .expect("save as");
    assert!(
        flow.picked(picker, w.file_source(), Ok::<_, ()>(None))
            .is_none()
    );
    put_file("bound", original);
    assert!(recheck(&mut w));
    w.refresh_file_decision(&mut flow);
    assert!(
        !flow
            .decision()
            .expect("edits remain")
            .request()
            .has_protection()
    );
    install("taken", "theirs");
    flow.open_menu();
    let p = editor(w.active_mut());
    let job = select(&mut flow, p, "taken");
    assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
    assert_eq!(failure(&flow), Some(FileError::Exists));
    assert!(flow.review().is_none());
    assert!(flow.confirm_replace(Document(p)).is_none());
    assert_eq!(on_disk("taken").as_deref(), Some("theirs"));
    assert_eq!(DISK.with_borrow(|disk| disk.writes), 0);
}

#[test]
fn a_pending_note_that_becomes_clean_during_another_question_reports_changed() {
    use pell_views::CloseStep;
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let first = w.active_id().expect("first");
    let original = take_file("bound");
    assert!(recheck(&mut w));
    put_file("bound", original);
    w.window_returned();
    let check = w.start_recheck().expect("checking the first note again");
    let mut other = Presenter::untitled();
    insert(&mut other, "second");
    w.add(Screen::Example(other));
    checked_close(&mut w, CloseScope::Window, 0);
    let mut flow = FileLifecycle::default();
    let d = ask(editor(w.active_mut()), Continuation::Close);
    let request = d.request();
    flow.set_decision(d);
    assert!(w.finish_recheck(check.execute(FILES)));
    w.refresh_file_decision(&mut flow);
    assert!(matches!(
        flow.answer_leave(&mut w, request, CloseAnswer::Discard),
        Some(Transition::Proceed(Continuation::Close))
    ));
    assert_eq!(w.finish_close(), CloseStep::Review(first));
    assert!(w.activate(first));
    assert!(matches!(
        Decision::start(editor(w.active_mut()), Continuation::Close),
        Transition::Proceed(Continuation::Close)
    ));
    assert_eq!(w.finish_close(), CloseStep::Changed(first));
    assert_eq!(w.count(), 2);
    assert!(w.at(1).expect("second").1.dirty());
}

#[test]
fn close_check_respects_scope_and_retires_an_older_same_in_either_order() {
    use pell_views::CloseStep;
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for before in [true, false] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let front = w.active_id().expect("front");
        install("other", INITIAL);
        let parked = w.add_background(FILES.open("other".into()).expect("other").into());
        let ordinary = w.start_recheck().expect("front comparison").execute(FILES);
        take_file("bound");
        take_file("other");
        let now = Instant::now();
        let check = w.begin_close_check(CloseScope::Tab, now).expect("tab");
        let work = close_work(&mut w, check, now);
        w.window_returned();
        assert!(w.start_recheck().is_none());
        let mut ordinary = Some(ordinary);
        if before {
            assert!(!w.finish_recheck(ordinary.take().expect("older reply")));
        }
        assert!(w.deliver_close_check(work.execute(FILES), now));
        assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
        if let Some(reply) = ordinary {
            assert!(!w.finish_recheck(reply));
        }
        assert_eq!(tab_warning(&w, front), Some(labels::DISK_MISSING));
        assert_eq!(tab_warning(&w, parked), None);
        DISK.with_borrow_mut(|d| d.deny_probe = true);
        discard(&mut w);
        assert_eq!(w.finish_close(), CloseStep::Removed(front));
        assert_eq!(w.active_id(), Some(parked));
    }
}

#[test]
fn close_check_asks_once_for_unsettled_and_once_for_missing() {
    use pell_views::CloseStep;
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut p = opened();
    let mut flow = FileLifecycle::default();
    DISK.with_borrow_mut(|d| d.unsettled = true);
    let job = save(&mut flow, &p);
    assert!(matches!(
        finish(&mut flow, &mut p, job),
        FileCompletion::Saved
    ));
    let mut w = WindowSessions::new(Screen::Example(p));
    let unsettled = w.active_id().expect("unsettled note");
    let _ = recheck(&mut w);
    assert!(w.active().expect("same file").needs_confirmation());
    install("front", INITIAL);
    let front = w.add(FILES.open("front".into()).expect("front").into());
    take_file("front");
    checked_close(&mut w, CloseScope::Window, 1);
    assert_eq!(tab_warning(&w, front), Some(labels::DISK_MISSING));
    discard(&mut w);
    assert_eq!(w.finish_close(), CloseStep::Review(unsettled));
    assert!(w.activate(unsettled));
    let p = editor(w.active_mut());
    let decision = ask(p, Continuation::Close);
    let request = decision.request();
    assert_eq!(
        p.close_files(request),
        [("bound".into(), labels::UNSETTLED_CHECK)]
    );
    assert!(matches!(
        w.answer_decision(decision, request, CloseAnswer::Discard),
        Transition::Proceed(Continuation::Close)
    ));
    assert_eq!(w.finish_close(), CloseStep::Window);
    assert!(w.active().expect("still unsettled").needs_confirmation());
}

#[test]
fn close_check_changed_and_unknown_allow_only_a_new_copy_or_discard() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for changed in [true, false] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        if changed {
            install("bound", INITIAL);
        } else {
            DISK.with_borrow_mut(|d| d.deny_probe = true);
        }
        checked_close(&mut w, CloseScope::Window, 1);
        let p = editor(w.active_mut());
        let decision = ask(p, Continuation::Close);
        let request = decision.request();
        let reason = if changed {
            labels::CLOSE_FILE_CHANGED
        } else {
            labels::CLOSE_UNCHECKED
        };
        assert_eq!(p.close_files(request), [("bound".into(), reason)]);
        assert_eq!(Document(p).leave_save(request), Some(FileCommand::SaveAs));
        assert!(FileLifecycle::default().start_save(Document(p)).is_err());
        assert!(matches!(
            w.answer_decision(decision, request, CloseAnswer::Cancel),
            Transition::Stay
        ));
        w.cancel_close();
        let p = editor(w.active_mut());
        assert!(p.can_save() && !p.needs_confirmation());
        assert_eq!(p.disk_warning(), None);

        checked_close(&mut w, CloseScope::Window, 1);
        DISK.with_borrow_mut(|d| d.deny_probe = false);
        install("taken", "other");
        let mut flow = FileLifecycle::default();
        let p = editor(w.active_mut());
        flow.set_decision(ask(p, Continuation::Close));
        flow.open_menu();
        let job = select(&mut flow, p, "taken");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert!(flow.review().is_none());
        assert_eq!(on_disk("taken").as_deref(), Some("other"));
        let job = select(&mut flow, p, "copy");
        let reply = w.start_write(&mut flow, job).expect("copy").execute(FILES);
        assert!(matches!(
            w.deliver_write(&mut flow, reply),
            Some((_, FileCompletion::Proceed(Continuation::Close)))
        ));
        assert_eq!(on_disk("copy").as_deref(), Some(INITIAL));
        assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
    }
}

#[test]
fn close_check_deadline_includes_queue_time_and_never_waits_for_a_reply() {
    use pell_views::CloseStep;
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut ids = Vec::new();
    for i in 0..12 {
        let path = format!("note-{i}");
        install(&path, INITIAL);
        ids.push(w.add_background(FILES.open(path.into()).expect("note").into()));
    }
    let start = Instant::now();
    let check = w
        .begin_close_check(CloseScope::Window, start)
        .expect("window");
    let deadline = start + Duration::from_secs(2);
    assert_eq!(check.deadline(), deadline);
    let first = close_work(&mut w, check, start);
    let later = deadline - Duration::from_millis(1);
    assert!(w.deliver_close_check(first.execute(FILES), later));
    let hung = close_work(&mut w, check, later);
    let _other_reads = [(); 3].map(|_| close_work(&mut w, check, later));
    assert!(matches!(w.poll_close_check(check, later), ClosePoll::Wait));
    assert!(matches!(
        w.poll_close_check(check, deadline),
        ClosePoll::Ready
    ));
    take_file("note-0");
    assert!(!w.deliver_close_check(hung.execute(FILES), deadline));
    DISK.with_borrow_mut(|d| d.deny_probe = true);
    for id in ids {
        assert_eq!(w.finish_close(), CloseStep::Review(id));
        assert!(w.activate(id));
        let p = editor(w.active_mut());
        assert_eq!(p.disk_warning(), None);
        let d = ask(p, Continuation::Close);
        let r = d.request();
        assert_eq!(p.close_files(r)[0].1, labels::CLOSE_UNCHECKED);
        assert!(matches!(
            w.answer_decision(d, r, CloseAnswer::Discard),
            Transition::Proceed(Continuation::Close)
        ));
    }
    assert_eq!(w.finish_close(), CloseStep::Window);
}

#[test]
fn close_check_cancel_does_not_replace_hung_readers_or_block_other_comparisons() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let now = Instant::now();
    let mut hung = Vec::new();
    for _ in 0..4 {
        let check = w
            .begin_close_check(CloseScope::Window, now)
            .expect("window");
        hung.push(close_work(&mut w, check, now));
        w.cancel_close();
    }
    let mut other = WindowSessions::new(Screen::Example(opened()));
    for window in [&mut w, &mut other] {
        checked_close(window, CloseScope::Tab, 0);
        let p = editor(window.active_mut());
        let d = ask(p, Continuation::Close);
        assert_eq!(p.close_files(d.request())[0].1, labels::CLOSE_UNCHECKED);
        window.cancel_close();
        assert!(!recheck(window));
    }
    drop(hung.pop());
    let check = w
        .begin_close_check(CloseScope::Window, now)
        .expect("slot returned");
    let work = close_work(&mut w, check, now);
    let reply = work.execute(FILES);
    checked_close(&mut other, CloseScope::Window, 1);
    let old = hung.pop().expect("old read").execute(FILES);
    assert!(!w.deliver_close_check(old, now));
    assert!(w.deliver_close_check(reply, now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
}

#[test]
fn close_check_ignores_late_missing_after_activity_without_explicit_cancel() {
    use pell_views::presentation::{ClipboardCommand, ClipboardReply};
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for action in [
        "edit",
        "undo",
        "composition",
        "paste",
        "pending paste",
        "switch",
        "save",
        "new",
        "open",
        "cancel",
    ] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let owner = w.active_id().expect("first");
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        let now = Instant::now();
        let check = w.begin_close_check(CloseScope::Window, now).expect("close");
        let work = close_work(&mut w, check, now);
        let original = take_file("bound");
        let late = work.execute(FILES);
        put_file("bound", original);
        let mut flow = FileLifecycle::default();
        match action {
            "edit" | "undo" => {
                let p = editor(w.active_mut());
                insert(p, "new");
                if action == "undo" {
                    p.source_command(&p.source_input().expect("input"), SourceCommand::Undo)
                        .expect("undo");
                }
            }
            "composition" => {
                let p = editor(w.active_mut());
                p.mark_source(&p.source_input().expect("source"), None, "日", None)
                    .expect("composition");
                p.cancel_source(&p.source_input().expect("marked"))
                    .expect("cancel mark");
            }
            "paste" | "pending paste" => {
                let p = editor(w.active_mut());
                let paste = p
                    .begin_clipboard(&p.source_input().expect("source"), ClipboardCommand::Paste)
                    .expect("paste")
                    .expect("clipboard");
                if action == "paste" {
                    p.finish_clipboard(paste, ClipboardReply::Read("paste".into()))
                        .expect("insert");
                }
            }
            "switch" => {
                assert!(w.activate(other));
                assert!(w.activate(owner));
            }
            "save" => {
                let job = flow.start_save(w.file_source()).expect("save");
                let reply = w.start_write(&mut flow, job).expect("write").execute(FILES);
                assert!(w.deliver_write(&mut flow, reply).is_some());
            }
            "new" => {
                w.add(Screen::Example(Presenter::untitled()));
            }
            "open" => {
                let open = request(&mut w, &mut flow, "other").expect("open");
                let _ = w.finish_open(open.execute(FILES));
            }
            "cancel" => {
                w.cancel_close();
            }
            _ => unreachable!(),
        }
        assert!(!w.deliver_close_check(late, now), "{action}");
        assert!(
            matches!(w.poll_close_check(check, now), ClosePoll::Stale),
            "{action}"
        );
        assert_eq!(tab_warning(&w, owner), None, "{action}");
        assert_eq!(w.finish_close(), pell_views::CloseStep::Stale);
    }
}

#[test]
fn close_check_revalidates_before_capture_and_when_a_skipped_question_ends() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let owner = w.active_id().expect("note");
    let now = Instant::now();
    let original = take_file("bound");
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let reply = close_work(&mut w, check, now).execute(FILES);
    assert!(w.deliver_close_check(reply, now));
    assert_eq!(tab_warning(&w, owner), None);
    // The document port changes the session without borrowing active_mut.
    {
        use pell_actions::{Edit, command::DocumentPort};
        let mut port = w.document_port(owner, pell_views::window::HostInput::Idle);
        for edit in [
            Edit::Replace {
                range: 0..0,
                value: "edit",
            },
            Edit::Undo,
        ] {
            let _ = port
                .edit(port.snapshot().expect("current"), edit)
                .expect("edit");
        }
    }
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Stale));
    assert_eq!(tab_warning(&w, owner), None);

    assert!(recheck(&mut w));
    put_file("bound", original);
    w.window_returned();
    let same = w.start_recheck().expect("restored file").execute(FILES);
    install("peer", INITIAL);
    w.add_background(FILES.open("peer".into()).expect("note").into());
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let work = close_work(&mut w, check, now);
    assert!(w.finish_recheck(same));
    assert!(!w.deliver_close_check(work.execute(FILES), now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Stale));
    assert_eq!(w.finish_close(), pell_views::CloseStep::Stale);
}

#[test]
fn close_check_excludes_inspections_and_protects_files_without_a_checked_baseline() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    DISK.set(Disk::default());
    let inspection = FILES.open("missing".into()).expect("inspection");
    assert!(matches!(inspection, Opened::ReadOnly(_)));
    let mut w = WindowSessions::new(inspection.into());
    checked_close(&mut w, CloseScope::Window, 0);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
    let mut p = Presenter::untitled();
    insert(&mut p, "text");
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = select(&mut flow, &p, "new");
    let delivery = job.execute(Files {
        checked: CheckedFiles::CreateOnly(|_, _| Ok(())),
        ..FILES
    });
    assert!(matches!(
        flow.deliver_document(delivery, &mut p),
        Some(FileCompletion::Saved)
    ));
    assert!(!p.can_save());
    w.add(Screen::Example(p));
    checked_close(&mut w, CloseScope::Window, 0);
    let p = editor(w.active_mut());
    let d = ask(p, Continuation::Close);
    assert_eq!(
        p.close_files(d.request()),
        [("new".into(), labels::CLOSE_UNCHECKED)]
    );
}

#[test]
fn close_check_respects_existing_gates_and_never_rereads_a_discard() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut flow = FileLifecycle::default();
    let now = Instant::now();
    let job = flow.start_save(w.file_source()).expect("save");
    let write = w.start_write(&mut flow, job).expect("writer");
    for scope in [CloseScope::Tab, CloseScope::Window] {
        assert!(matches!(
            w.begin_close_check(scope, now),
            Err(CloseRefusal::Saving)
        ));
    }
    assert!(w.deliver_write(&mut flow, write.execute(FILES)).is_some());
    let open = request(&mut w, &mut flow, "other").expect("pending open");
    assert!(matches!(
        w.begin_close_check(CloseScope::Tab, now),
        Err(CloseRefusal::Opening)
    ));
    insert(editor(w.active_mut()), "changed");
    checked_close(&mut w, CloseScope::Window, 0);
    assert!(matches!(
        w.finish_open(open.execute(FILES)),
        OpenResult::Ignore
    ));
    DISK.with_borrow_mut(|d| d.deny_probe = true);
    discard(&mut w);
    assert!(w.begin_close_check(CloseScope::Window, now).is_err());
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
}

#[test]
fn close_check_reader_failure_releases_capacity_and_cancel_clears_parked_reasons() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    install("peer", INITIAL);
    let peer = w.add_background(FILES.open("peer".into()).expect("peer").into());
    let now = Instant::now();
    for offline in [true, false] {
        let mut files = FILES;
        let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
            unreachable!()
        };
        fixture.probe = if offline {
            |_| Err(ErrorKind::NotConnected.into())
        } else {
            |_| panic!("reader stopped")
        };
        let check = w.begin_close_check(CloseScope::Window, now).expect("close");
        for _ in 0..2 {
            let reply = close_work(&mut w, check, now).execute(files);
            assert!(w.deliver_close_check(reply, now));
        }
        assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
        let p = editor(w.active_mut());
        let d = ask(p, Continuation::Close);
        let r = d.request();
        assert_eq!(p.close_files(r)[0].1, labels::CLOSE_UNCHECKED);
        assert!(matches!(
            w.answer_decision(d, r, CloseAnswer::Cancel),
            Transition::Stay
        ));
        w.cancel_close();
        assert!(w.items().all(|(_, screen)| !screen.needs_confirmation()));
        assert_eq!(tab_warning(&w, peer), None);
    }
    checked_close(&mut w, CloseScope::Window, 2);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
}

#[test]
fn close_check_hung_first_read_does_not_delay_healthy_notes() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    for path in ["a", "b", "c", "d", "e"] {
        install(path, INITIAL);
        w.add_background(FILES.open(path.into()).expect("peer").into());
    }
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let hung = close_work(&mut w, check, now);
    let peers = [(); 3].map(|_| close_work(&mut w, check, now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Wait));
    for work in peers.into_iter().rev() {
        assert!(w.deliver_close_check(work.execute(FILES), now));
    }
    for _ in 0..2 {
        let reply = close_work(&mut w, check, now).execute(FILES);
        assert!(w.deliver_close_check(reply, now));
    }
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Wait));
    assert!(matches!(
        w.poll_close_check(check, check.deadline()),
        ClosePoll::Ready
    ));
    let p = editor(w.active_mut());
    let d = ask(p, Continuation::Close);
    let r = d.request();
    assert_eq!(
        p.close_files(r),
        [("bound".into(), labels::CLOSE_UNCHECKED)]
    );
    assert!(matches!(
        w.answer_decision(d, r, CloseAnswer::Discard),
        Transition::Proceed(Continuation::Close)
    ));
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
    assert!(!w.deliver_close_check(hung.execute(FILES), check.deadline()));
}

#[test]
fn close_check_waits_for_own_work_when_other_windows_occupy_the_remaining_slots() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let mut other = WindowSessions::new(FILES.open("bound".into()).expect("other").into());
    for name in ["a", "b"] {
        install(name, INITIAL);
        other.add_background(FILES.open(name.into()).expect("peer").into());
    }
    install("peer", INITIAL);
    w.add_background(FILES.open("peer".into()).expect("peer").into());
    let now = Instant::now();
    let check = w
        .begin_close_check(CloseScope::Window, now)
        .expect("window");
    let own = close_work(&mut w, check, now);
    let foreign = other
        .begin_close_check(CloseScope::Window, now)
        .expect("other");
    let [a, _b, _c] = [(); 3].map(|_| close_work(&mut other, foreign, now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Wait));
    assert!(!w.deliver_close_check(a.execute(FILES), now));
    let peer = close_work(&mut w, check, now);
    take_file("peer");
    assert!(w.deliver_close_check(peer.execute(FILES), now));
    assert!(w.deliver_close_check(own.execute(FILES), now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert_eq!(
        w.finish_close(),
        pell_views::CloseStep::Review(w.at(1).expect("peer").0)
    );
}

#[test]
fn close_check_cancel_rearms_one_retired_comparison() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let old = w.start_recheck().expect("ordinary read");
    install("bound", "outside");
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let _hung = close_work(&mut w, check, now);
    assert!(w.start_recheck().is_none());
    w.cancel_close();
    assert!(!w.finish_recheck(old.execute(FILES)));
    let fresh = w.start_recheck().expect("replacement comparison");
    assert!(w.finish_recheck(fresh.execute(FILES)));
    assert_eq!(
        editor(w.active_mut()).disk_warning(),
        Some(labels::DISK_CHANGED)
    );
    assert!(w.start_recheck().is_none());
}

#[test]
fn close_check_staged_copy_only_reason_survives_ordinary_missing() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for reason in [labels::CLOSE_FILE_CHANGED, labels::CLOSE_UNCHECKED] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        if reason == labels::CLOSE_FILE_CHANGED {
            install("bound", INITIAL);
        } else {
            DISK.with_borrow_mut(|d| d.deny_probe = true);
        }
        checked_close(&mut w, CloseScope::Window, 1);
        DISK.with_borrow_mut(|d| d.deny_probe = false);
        take_file("bound");
        let ordinary = w.start_recheck().expect("ordinary read");
        assert!(w.finish_recheck(ordinary.execute(FILES)));
        let p = editor(w.active_mut());
        let d = ask(p, Continuation::Close);
        let r = d.request();
        assert_eq!(
            p.close_files(r),
            [
                ("bound".into(), reason),
                ("bound".into(), labels::ORIGINAL_UNAVAILABLE)
            ]
        );
        assert_eq!(Document(p).leave_save(r), Some(FileCommand::SaveAs));
        let mut flow = FileLifecycle::default();
        flow.set_decision(d);
        assert!(flow.start_save(Document(p)).is_err());
        install("taken", "other");
        flow.open_menu();
        let job = select(&mut flow, p, "taken");
        assert!(matches!(finish(&mut flow, p, job), FileCompletion::Failed));
        assert!(flow.review().is_none());
        assert_eq!(on_disk("taken").as_deref(), Some("other"));
    }
}

fn assert_system_path(w: &mut WindowSessions, path: &str, focus: bool) {
    let reply = w.start_system_open().expect("queued read").execute(FILES);
    assert_eq!(reply.path(), Path::new(path));
    assert!(w.stage_system_reply(reply).is_none());
    assert!(
        matches!(w.next_system_result(), Some((_, OpenResult::Opened(_, grant))) if grant == focus)
    );
}

fn check_retired_system_open(retire: fn(&mut WindowSessions, OpenWork) -> Option<OpenWork>) {
    for close in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
        for path in ["retired", "later"] {
            install(path, INITIAL);
            assert!(w.queue_system_open(path.into()));
        }
        let head = w.start_system_open().expect("head");
        let later = w.start_system_open().expect("later").execute(FILES);
        let id = later.generation();
        assert!(w.stage_system_reply(later).is_none());
        let late = retire(&mut w, head);
        if close {
            checked_close(&mut w, CloseScope::Window, 0);
            w.cancel_close();
            assert_system_path(&mut w, "later", false);
        } else {
            assert!(
                matches!(w.next_system_result(), Some((generation, OpenResult::Opened(_, true))) if generation == id)
            );
        }
        assert!(w.next_system_result().is_none());
        assert!(w.start_system_open().is_none());
        assert!(!w.opening());

        for index in 0..9 {
            assert!(w.queue_system_open(index.to_string().into()));
        }
        let running: Vec<_> = std::iter::from_fn(|| w.start_system_open()).collect();
        assert_eq!(running.len(), if late.is_some() { 7 } else { 8 });
        if let Some(work) = late {
            let reply = w
                .stage_system_reply(work.execute(FILES))
                .expect("cancelled generation");
            assert!(matches!(w.finish_open(reply), OpenResult::Ignore));
            assert!(w.start_system_open().is_some());
        }
        assert!(w.start_system_open().is_none());
    }
}

#[test]
fn retired_system_open_cancelled_in_flight() {
    check_retired_system_open(|w, head| {
        assert!(w.cancel_open(head.generation()));
        assert!(!w.cancel_open(head.generation()));
        Some(head)
    });
}

#[test]
fn retired_system_open_cancelled_after_staging() {
    check_retired_system_open(|w, head| {
        let id = head.generation();
        assert!(w.stage_system_reply(head.execute(FILES)).is_none());
        assert!(w.cancel_open(id));
        assert!(!w.cancel_open(id));
        None
    });
}

#[test]
fn retired_system_open_failed_without_reply() {
    check_retired_system_open(|w, head| {
        assert!(matches!(
            w.fail_open(head.generation(), "retired".into()),
            OpenResult::Failed(path, FileError::Read) if path == Path::new("retired")
        ));
        None
    });
}

#[test]
fn window_close_cancel_restores_launch_or_handoff_first_without_focus() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for handoff in [true, false] {
        let mut w = WindowSessions::empty();
        install("first", INITIAL);
        install("second", INITIAL);
        let first = if handoff {
            assert!(w.queue_system_open("first".into()));
            let reply = w.start_system_open().expect("first").execute(FILES);
            assert!(w.stage_system_reply(reply).is_none());
            w.take_system_handoff().expect("system handoff")
        } else {
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let job = flow
                .open_path(w.file_source(), "first".into())
                .expect("launch");
            w.start_launch(&mut flow, job)
                .expect("first launch")
                .execute(FILES)
        };
        assert!(w.queue_system_open("second".into()));
        let second = w.start_system_open().expect("second").execute(FILES);
        assert!(w.stage_system_reply(second).is_none());
        assert!(w.next_system_result().is_none());
        checked_close(&mut w, CloseScope::Window, 0);
        w.cancel_close();
        assert_system_path(&mut w, "first", false);
        assert!(matches!(w.finish_open(first), OpenResult::Ignore));
        assert_system_path(&mut w, "second", false);
        assert!(w.start_system_open().is_none());
    }
}

#[test]
fn explicit_opening_cancel_excludes_launch_from_window_close_recovery() {
    let mut w = WindowSessions::empty();
    install("launch", INITIAL);
    install("later", INITIAL);
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let job = flow
        .open_path(w.file_source(), "launch".into())
        .expect("launch");
    let launch = w.start_launch(&mut flow, job).expect("launch read");
    assert!(w.queue_system_open("later".into()));
    assert!(w.cancel_open(launch.generation()));
    checked_close(&mut w, CloseScope::Window, 0);
    w.cancel_close();
    assert_system_path(&mut w, "later", false);
    assert!(matches!(
        w.finish_open(launch.execute(FILES)),
        OpenResult::Ignore
    ));
    assert!(w.start_system_open().is_none());
}

#[test]
fn a_new_arrival_or_activity_ends_preflight_without_overtaking_older_paths() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for activity in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        install("older", INITIAL);
        install("newer", INITIAL);
        assert!(w.queue_system_open("older".into()));
        let now = Instant::now();
        let check = w.begin_close_check(CloseScope::Window, now).expect("close");
        let read = close_work(&mut w, check, now);
        if activity {
            assert!(w.active_mut().is_some());
        } else {
            assert!(w.queue_system_open("newer".into()));
        }
        assert!(!w.deliver_close_check(read.execute(FILES), now));
        assert_system_path(&mut w, "older", false);
        if !activity {
            assert_system_path(&mut w, "newer", true);
        }
        assert!(w.start_system_open().is_none());
    }
}

#[test]
fn leaving_review_or_changing_the_captured_note_restores_earlier_paths() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for switch in [true, false] {
        let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let other = w.add_background(Screen::Example(Presenter::untitled()));
        install("older", INITIAL);
        assert!(w.queue_system_open("older".into()));
        checked_close(&mut w, CloseScope::Window, 0);
        if switch {
            assert!(w.activate(other));
        } else {
            insert(editor(w.active_mut()), "changed");
            assert!(matches!(
                w.finish_close(),
                pell_views::CloseStep::Changed(_)
            ));
        }
        assert_system_path(&mut w, "older", false);
        assert!(w.start_system_open().is_none());
    }
}

#[test]
fn retained_paths_reserve_capacity_across_repeated_window_closes() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::empty();
    assert!(w.queue_system_open("running".into()));
    let old = w.start_system_open().expect("running");
    for index in 0..1024 {
        assert!(w.queue_system_open(index.to_string().into()));
    }
    for _ in 0..2 {
        checked_close(&mut w, CloseScope::Window, 0);
        assert!(!w.queue_system_open("overflow".into()));
        w.cancel_close();
        assert!(!w.queue_system_open("overflow".into()));
    }
    assert!(matches!(
        w.finish_open(old.execute(FILES)),
        OpenResult::Ignore
    ));
    for path in std::iter::once("running".to_owned()).chain((0..1024).map(|i| i.to_string())) {
        let reply = w.start_system_open().expect("retained").execute(FILES);
        assert_eq!(reply.path(), Path::new(&path));
        assert!(w.stage_system_reply(reply).is_none());
        assert!(w.next_system_result().is_some());
    }
    assert!(w.start_system_open().is_none());
    assert!(w.queue_system_open("space".into()));
}

#[test]
fn listed_reads_stay_retired_and_tab_close_preserves_queued_focus() {
    use pell_actions::browse::{BrowseFiles, FixtureEntry, FixtureFolder};
    use pell_views::{presentation::sidebar::EntryKind, window::browser::Browser};
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let mut browser = Browser::new(BrowseFiles::fixture(|_| {
        Ok(FixtureFolder::new(std::iter::once(Ok(FixtureEntry {
            name: "listed.txt".into(),
            kind: EntryKind::File,
        }))))
    }));
    let picker = browser.begin_choice();
    assert!(browser.finish_choice(picker, Some("/folder".into())));
    while let Some(work) = browser.next_work() {
        browser.deliver(work.run());
    }
    let target = browser
        .rows(0..browser.count())
        .find(|row| row.label == "listed.txt")
        .expect("file")
        .target;
    *w.browser_mut() = browser;
    let listed = w.start_listed_open(&target, true).expect("listed read");
    checked_close(&mut w, CloseScope::Window, 0);
    w.cancel_close();
    assert!(matches!(
        w.finish_open(listed.execute(FILES)),
        OpenResult::Ignore
    ));
    assert!(w.start_system_open().is_none());

    install("queued", INITIAL);
    assert!(w.queue_system_open("queued".into()));
    checked_close(&mut w, CloseScope::Tab, 0);
    w.cancel_close();
    assert_system_path(&mut w, "queued", true);
    assert!(w.start_system_open().is_none());
}

#[test]
fn cancel_preflight_restores_system_opens_once_in_intake_order_without_focus() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    let paths = ["running", "staged", "waiting"];
    for path in paths {
        install(path, INITIAL);
        assert!(w.queue_system_open(path.into()));
    }
    let late = w.start_system_open().expect("running");
    let staged = w.start_system_open().expect("second read").execute(FILES);
    let retired = [late.generation(), staged.generation()];
    assert!(w.stage_system_reply(staged).is_none());
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let _read = close_work(&mut w, check, now);
    w.cancel_close();
    w.cancel_close();
    for path in paths {
        let reply = w.start_system_open().expect("restored read").execute(FILES);
        assert_eq!(reply.path(), Path::new(path));
        assert!(!retired.contains(&reply.generation()));
        assert!(w.stage_system_reply(reply).is_none());
        assert!(matches!(
            w.next_system_result(),
            Some((_, OpenResult::Opened(_, false)))
        ));
    }
    let old = w
        .stage_system_reply(late.execute(FILES))
        .expect("abandoned");
    assert!(matches!(w.finish_open(old), OpenResult::Ignore));
    assert!(w.start_system_open().is_none());
    assert!(w.next_system_result().is_none());
}

#[test]
fn cancel_retries_system_paths_but_rejects_old_picker_and_system_replies() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    for cancel_first in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        let mut flow = FileLifecycle::default();
        for path in ["picker", "system", "queued", "first", "second"] {
            install(path, INITIAL);
        }
        let picker = request(&mut w, &mut flow, "picker").expect("ordinary");
        assert!(w.queue_system_open("system".into()));
        let system = w.start_system_open().expect("system");
        assert!(w.queue_system_open("queued".into()));
        let now = Instant::now();
        let check = w.begin_close_check(CloseScope::Window, now).expect("close");
        let _read = close_work(&mut w, check, now);
        assert!(!w.opening());
        assert!(w.start_system_open().is_none());
        if cancel_first {
            w.cancel_close();
        }
        assert!(matches!(
            w.finish_open(picker.execute(FILES)),
            OpenResult::Ignore
        ));
        let reply = w
            .stage_system_reply(system.execute(FILES))
            .expect("retired generation");
        assert!(matches!(w.finish_open(reply), OpenResult::Ignore));
        if !cancel_first {
            assert!(matches!(w.poll_close_check(check, now), ClosePoll::Wait));
            w.cancel_close();
        }
        for path in ["system", "queued"] {
            assert_system_path(&mut w, path, false);
        }
        assert!(w.start_system_open().is_none());
        assert!(w.queue_system_open("first".into()));
        assert!(w.queue_system_open("second".into()));
        let first = w.start_system_open().expect("first").execute(FILES);
        let second = w.start_system_open().expect("second").execute(FILES);
        let ids = [first.generation(), second.generation()];
        assert!(w.stage_system_reply(second).is_none());
        assert!(w.next_system_result().is_none());
        assert!(w.stage_system_reply(first).is_none());
        for expected in ids {
            assert!(
                matches!(w.next_system_result(), Some((id, OpenResult::Opened(_, _))) if id == expected)
            );
        }
    }
}

#[test]
fn close_check_refusal_keeps_opens_and_fresh_opens_end_an_admitted_check() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let now = Instant::now();
    let mut parked = opened();
    insert(&mut parked, "unsaved");
    let _question = parked.request_close().expect("question");
    let mut w = WindowSessions::new(Screen::Example(Presenter::untitled()));
    w.add_background(Screen::Example(parked));
    install("next", INITIAL);
    let mut flow = FileLifecycle::default();
    let pending = request(&mut w, &mut flow, "next").expect("pending");
    assert!(w.begin_close_check(CloseScope::Window, now).is_err());
    assert!(matches!(
        w.finish_open(pending.execute(FILES)),
        OpenResult::Opened(_, _)
    ));

    for system in [false, true] {
        let mut w = WindowSessions::new(Screen::Example(opened()));
        install("next", INITIAL);
        let check = w.begin_close_check(CloseScope::Window, now).expect("close");
        let late = close_work(&mut w, check, now);
        let result = if system {
            assert!(w.queue_system_open("next".into()));
            let reply = w
                .start_system_open()
                .expect("new system open")
                .execute(FILES);
            assert!(w.stage_system_reply(reply).is_none());
            w.next_system_result().expect("delivered").1
        } else {
            let open = request(&mut w, &mut flow, "next").expect("new ordinary open");
            w.finish_open(open.execute(FILES))
        };
        assert!(matches!(result, OpenResult::Opened(_, _)));
        assert!(!w.deliver_close_check(late.execute(FILES), now));
        assert!(matches!(w.poll_close_check(check, now), ClosePoll::Stale));
    }
}

#[test]
fn close_check_ready_does_not_release_abandoned_open_slots_twice() {
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let mut w = WindowSessions::new(Screen::Example(opened()));
    for i in 0..8 {
        assert!(w.queue_system_open(i.to_string().into()));
    }
    let mut old: Vec<_> = std::iter::from_fn(|| w.start_system_open()).collect();
    assert_eq!(old.len(), 8);
    let ready = old.pop().expect("completed read").execute(FILES);
    assert!(w.stage_system_reply(ready).is_none());
    checked_close(&mut w, CloseScope::Window, 1);
    w.cancel_close();
    for path in ["a", "b", "c"] {
        assert!(w.queue_system_open(path.into()));
    }
    let _first = w.start_system_open().expect("one settled before admission");
    assert!(w.start_system_open().is_none());
    let late = old.pop().expect("late read").execute(FILES);
    assert!(matches!(w.finish_open(late), OpenResult::Ignore));
    let _second = w.start_system_open().expect("one late reply");
    assert!(w.start_system_open().is_none());
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn close_check_waits_for_recovery_even_without_file_reads() {
    use pell_actions::draft::{Keeper, Setting};
    let root = std::env::temp_dir()
        .canonicalize()
        .expect("temporary directory")
        .join(format!("pell-close-secure-{}", std::process::id()));
    std::fs::create_dir(&root).expect("fresh directory");
    let (release, gate) = std::sync::mpsc::channel();
    let mut first = true;
    let keeper = Keeper::start(
        root.join("drafts"),
        move || {
            if std::mem::take(&mut first) {
                gate.recv_timeout(Duration::from_secs(10)).expect("release");
            }
            Ok(Setting::On)
        },
        || {},
    )
    .expect("keeper");
    let mut w = WindowSessions::new_with_keeper(Screen::Example(opened()), keeper);
    let p = editor(w.active_mut());
    insert(p, "new");
    DISK.with_borrow_mut(|d| d.unsettled = true);
    let mut flow = FileLifecycle::default();
    let job = save(&mut flow, p);
    assert!(matches!(finish(&mut flow, p, job), FileCompletion::Saved));
    assert!(p.needs_confirmation());
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("check");
    let first = w.poll_close_check(check, now);
    w.cancel_close_check();
    release.send(()).expect("release");
    drop(w);
    let _ = std::fs::remove_dir_all(root);
    assert!(matches!(first, ClosePoll::Wait));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn unsettled_save_as_cannot_clear_a_close_check_conflict() {
    use pell_actions::draft::{Keeper, Setting};
    let _guard = CLOSE_READERS.lock().expect("close readers");
    let root = std::env::temp_dir()
        .canonicalize()
        .expect("temporary directory")
        .join(format!("pell-close-conflict-{}", std::process::id()));
    std::fs::create_dir(&root).expect("fresh directory");
    for finding in ["changed", "unknown", "missing", "already missing"] {
        let keeper = Keeper::start(root.join("drafts"), || Ok(Setting::On), || {}).expect("keeper");
        let mut w = WindowSessions::new_with_keeper(Screen::Example(opened()), keeper);
        match finding {
            "changed" => install("bound", INITIAL),
            "unknown" => DISK.with_borrow_mut(|d| d.deny_probe = true),
            _ => {
                take_file("bound");
                if finding == "already missing" {
                    assert!(recheck(&mut w));
                }
            }
        }
        checked_close(
            &mut w,
            CloseScope::Window,
            usize::from(finding != "already missing"),
        );
        DISK.with_borrow_mut(|d| {
            d.deny_probe = false;
            d.unsettled = true
        });
        let Transition::Confirm(d) = w.close_decision() else {
            panic!("original needs review")
        };
        let mut flow = FileLifecycle::default();
        flow.set_decision(d);
        flow.open_menu();
        let job = select(&mut flow, editor(w.active_mut()), "copy");
        let reply = w.start_write(&mut flow, job).expect("copy").execute(FILES);
        assert!(matches!(
            w.deliver_write(&mut flow, reply),
            Some((_, FileCompletion::Saved))
        ));
        assert!(flow.renewal_deadline().is_none(), "{finding}");
        assert_eq!(on_disk("copy").as_deref(), Some(INITIAL));
        assert!(
            !flow
                .decision()
                .expect("renewed question")
                .request()
                .offers_close_anyway()
        );
        w.end_attempt(&mut flow);
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn pending_read_prevents_tab_close_admission_and_window_walk_refuses_reads() {
    use pell_actions::{CloseStep, Workspace};
    let mut w = Workspace::new(());
    assert!(w.reserve_read(1, false));
    w.begin_tab_close();
    assert!(!w.is_closing());
    assert!(w.opening());
    assert_eq!(w.resolve_open(1, false), Some(false));
    w.begin_tab_close();
    assert!(w.is_closing());
    w.cancel_close();
    w.begin_window_close(|_| false);
    assert!(!w.reserve_read(2, false));
    assert!(!w.reserve_read(3, true));
    assert_eq!(
        w.finish_verified(|_| None, |_, _, _| true),
        CloseStep::Window
    );
}

#[test]
fn window_without_recovery_keeps_ordinary_admission_after_commit() {
    let mut w = WindowSessions::empty();
    checked_close(&mut w, CloseScope::Window, 0);
    assert_eq!(w.finish_close(), pell_views::CloseStep::Window);
    assert!(!w.is_terminal());
    assert!(w.poll_removals(Instant::now()));
    assert!(w.queue_system_open("next".into()));
    assert!(w.start_system_open().is_some());
}
