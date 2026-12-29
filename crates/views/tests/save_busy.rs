//! Keep process-wide admission isolated from other session tests.
use pell_actions::{DocumentResources, Rejection};
use pell_views::{
    gallery_review::{Example, ResultKind, Target},
    operations::{
        FileCompletion, FileError, FileKind, FileLifecycle, FilePhase, FileSource::Document,
        PickerCompletion,
    },
    presentation::{
        Inspection, Presenter, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files, Opened, labels},
    },
};
use std::{
    path::Path,
    time::{Duration, Instant},
};

const FILES: Files = Files {
    formats: &[],
    inspect: |_| {
        Inspection::new(|_| {
            Ok(SourcePage {
                offset: 0,
                more: false,
                spans: vec![SourceSpan::Text("before".into())],
                editable: Some((b"", "before".into())),
            })
        })
    },
    checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
        same_object: |_, _| Ok(false),
        same_destination: |a, b| Ok(a == b),
        probe: |_| Ok(DiskVersion::fixture("before", 0)),
        create: |path, (prefix, content)| {
            assert_eq!(path, Path::new("copy"));
            let mut text = prefix.to_owned();
            text.extend(content.chunks(0..content.len_bytes()).expect("full draft"));
            assert_eq!(text, "edit before");
            Ok(DiskVersion::settled_fixture(text, 0))
        },
        replace: |_, _, _| panic!("review did not authorize replacement"),
    }),
};

fn pick(flow: &mut FileLifecycle, p: &Presenter, path: &str) -> PickerCompletion {
    let source = Document(p);
    let picker = flow.start_picker(FileKind::SaveAs, source).expect("picker");
    flow.picked(picker, source, Ok::<_, ()>(Some(path.into())))
        .expect("selection must not be canceled")
}

#[test]
fn busy_preserves_review_and_edits_until_save_as_retries() -> std::io::Result<()> {
    let resources = DocumentResources::start()?;
    let Some(Opened::Editable(mut p)) = FILES.open("bound".into()) else {
        panic!("matched baseline");
    };
    p.insert_source(&p.source_input().expect("source"), None, "edit ")
        .expect("edit");
    let mut flow = FileLifecycle::default();
    flow.open_menu();
    let PickerCompletion::Job(job) = pick(&mut flow, &p, "bound") else {
        panic!("expected comparison job");
    };
    assert!(matches!(
        flow.deliver_document(job.execute(FILES), &mut p),
        Some(FileCompletion::Failed)
    ));
    let mut held = Vec::new();
    loop {
        match p.draft() {
            Ok(reader) => held.push(reader),
            Err(Rejection::Busy) => break,
            Err(error) => panic!("unexpected capture failure {error:?}"),
        }
        assert!(held.len() <= 256, "reader admission must be bounded");
    }

    let mut fresh = Presenter::untitled();
    assert_eq!(
        fresh.replace_source(&fresh.source_input().expect("empty"), "x"),
        Err(Rejection::Busy)
    );
    assert!(fresh.present().status_is_refusal);
    assert_eq!(fresh.source_input().expect("unchanged").text, "");
    let mut gallery = Example::default();
    let target = Target::HarborNotes;
    gallery.request(target);
    let [_, approve] = gallery.preview().expect("preview").choices;
    assert_eq!(gallery.activate(target, &approve).kind, ResultKind::Busy);
    drop(gallery);

    let mut direct = FileLifecycle::default();
    assert!(matches!(
        direct.start_save(Document(&p)),
        Err(FileError::Busy)
    ));
    assert!(matches!(
        direct.phase(),
        FilePhase::Failed {
            error: FileError::Busy,
            ..
        }
    ));
    assert!(matches!(
        pick(&mut flow, &p, "copy"),
        PickerCompletion::Failed
    ));
    assert!(matches!(
        flow.phase(),
        FilePhase::Failed {
            error: FileError::Busy,
            ..
        }
    ));
    let review = flow.review().expect("original comparison");
    assert!(review.can_replace());
    assert_eq!(review.path(), Path::new("bound"));
    assert_eq!(review.disk(), Some("before"));
    assert_eq!(review.proposed(), "edit before");
    assert_eq!(p.destination(), Some(Path::new("bound")));
    assert_eq!(p.save_status(), labels::MODIFIED);
    assert!(p.present().undo.activation.is_some());

    drop(held.pop().expect("held reader"));
    let deadline = Instant::now() + Duration::from_secs(5);
    let job = loop {
        match pick(&mut flow, &p, "copy") {
            PickerCompletion::Job(job) => break job,
            PickerCompletion::Failed => {
                assert!(matches!(
                    flow.phase(),
                    FilePhase::Failed {
                        error: FileError::Busy,
                        ..
                    }
                ));
                assert!(Instant::now() < deadline, "reader slot was not returned");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    };
    assert!(matches!(
        flow.deliver_document(job.execute(FILES), &mut p),
        Some(FileCompletion::Saved)
    ));
    assert_eq!(p.destination(), Some(Path::new("copy")));
    assert_eq!(p.save_status(), labels::CLEAN);
    drop((held, flow, direct, fresh, p));
    resources.shutdown()
}
