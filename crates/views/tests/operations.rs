mod support;

use pell_views::{
    icon::Icon,
    operations::{
        Continuation, Decision,
        FileCommand::{New, Open, SaveAs},
        FileError, FileMenu, FileOutcome,
        FileScope::{Background, Busy, Confirmation, Panel},
        FileSource::{self, Document},
        FileTarget, Picker, Transition,
    },
    presentation::{
        CloseAnswer::{Cancel, Discard},
        FileFacts, Inspection, Presenter, ReadError, SourceCommand, SourcePage, SourceSpan,
        files::{CheckedFiles, DiskVersion, Files, Opened, labels},
    },
};
use std::{
    io::ErrorKind,
    path::{Path, PathBuf},
};
use support::{job, receipt};

const CSV: &[pell_views::surface::Builtin] = &[pell_views::surface::Builtin::Plain(
    &pell_format_core::Format {
        id: "csv",
        extensions: &["csv"],
    },
)];

const FILES: Files = Files {
    formats: &[],
    inspect: |path| {
        Inspection::new(move |_| {
            if path == Path::new("directory") {
                return Err(ReadError::Unsupported);
            }
            if path == Path::new("changed") {
                return Err(ReadError::Changed);
            }
            if path == Path::new("missing") {
                return Err(ReadError::Failed);
            }
            if path == Path::new("replacement") {
                return Ok(SourcePage {
                    offset: 0,
                    more: false,
                    spans: vec![SourceSpan::Text("replacement".into())],
                    editable: Some((b"", "replacement".into())),
                });
            }
            Ok(SourcePage {
                offset: 0,
                more: true,
                spans: vec![SourceSpan::Text(path.display().to_string())],
                editable: None,
            })
        })
    },
    checked: pell_actions::files::CheckedFiles::CreateOnly(|path, text| {
        assert_eq!(text, "original");
        if path == Path::new("taken") {
            return Err(ErrorKind::AlreadyExists.into());
        }
        assert_eq!(path, Path::new("fresh"));
        Ok(())
    }),
};

const OPEN_FILES: Files = Files {
    checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
        same_object: |_, _| Ok(false),
        same_destination: |bound, path| Ok(bound == path),
        probe: |_| Ok(DiskVersion::fixture("replacement", 0)),
        create: |_, _| unreachable!(),
        replace: |_, _, _| unreachable!(),
    }),
    ..FILES
};

fn note(text: &str) -> Presenter {
    let mut p = Presenter::untitled();
    p.insert_source(&p.source_input().expect("input"), None, text)
        .expect("type");
    p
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
fn menu_and_shortcuts_keep_the_displayed_session_and_revision() {
    let mut p = note("original");
    let other = note("original");
    let source = Document(&p);
    let panel = Panel(1, None);
    let menu = source.target(panel);
    let shortcut = source.target(Background);
    let displayed = FileTarget::displayed(
        p.present()
            .new_note
            .expect("new")
            .activation
            .expect("enabled"),
    );
    let wrong = FileTarget::displayed(p.present().undo.activation.expect("undo"));
    assert!(displayed.allows(New, source, Background));
    assert!(!wrong.allows(New, source, Background));
    for command in [New, Open, SaveAs] {
        assert!(menu.allows(command, source, panel));
        assert!(shortcut.allows(command, source, Background));
        assert!(!menu.allows(command, Document(&other), panel));
        assert!(!shortcut.allows(command, Document(&other), Background));
        assert!(!shortcut.allows(command, source, panel));
        assert!(!menu.allows(command, source, Panel(2, None)));
        assert!(!menu.allows(command, source, Busy));
    }

    p.insert_source(&p.source_input().expect("input"), None, "!")
        .expect("edit");
    let edited = Document(&p);
    assert!(!displayed.allows(New, edited, Background));
    for command in [New, Open, SaveAs] {
        assert!(!menu.allows(command, edited, panel));
        assert!(!shortcut.allows(command, edited, Background));
        assert!(edited.target(panel).allows(command, edited, panel));
    }
}

#[test]
fn desktop_file_triggers_group_commands_and_keep_save_as_reachable() {
    let p = note("original");
    let source = Document(&p);
    let shown = FileTarget::displayed(
        p.present()
            .new_note
            .expect("untitled fixture has a New control")
            .activation
            .expect("untitled fixture enables New"),
    );
    let scope = Panel(1, None);
    for (menu, expected) in [
        (FileMenu::leading(true), &[New, Open][..]),
        (FileMenu::File, &[SaveAs][..]),
        (FileMenu::leading(false), &[New, Open, SaveAs][..]),
    ] {
        assert_eq!(
            menu.commands(shown, source, Background).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(
            menu.commands(source.target(scope), source, scope)
                .collect::<Vec<_>>(),
            expected
        );
        assert!(menu.commands(shown, source, scope).next().is_none());
    }

    let inspection = (FILES.inspect)("first".into());
    let source = FileSource::Inspection(&inspection);
    for visible in [true, false] {
        assert_eq!(
            FileMenu::leading(visible)
                .commands(source.target(scope), source, scope)
                .collect::<Vec<_>>(),
            [New, Open]
        );
    }
    assert!(
        FileMenu::File
            .commands(source.target(scope), source, scope)
            .next()
            .is_none()
    );
}

#[test]
fn an_empty_window_offers_only_new_and_open_for_its_own_target() {
    use pell_views::operations::FileCommand;
    let empty = FileSource::Empty;
    let panel = Panel(1, None);
    for scope in [Background, panel] {
        let target = empty.target(scope);
        assert_eq!(
            FileCommand::ALL.map(|command| target.allows(command, empty, scope)),
            [true, true, false, false]
        );
        assert!(!target.allows(Open, empty, Panel(2, None)));
        assert!(!target.allows(Open, empty, Busy));
        for visible in [true, false] {
            assert_eq!(
                FileMenu::leading(visible)
                    .commands(target, empty, scope)
                    .collect::<Vec<_>>(),
                [New, Open]
            );
        }
        assert!(
            FileMenu::File
                .commands(target, empty, scope)
                .next()
                .is_none()
        );
    }

    // A target never crosses between a document and the empty window.
    let mut p = note("original");
    let inspection = (FILES.inspect)("first".into());
    for source in [Document(&p), FileSource::Inspection(&inspection)] {
        for command in [New, Open] {
            assert!(source.target(panel).allows(command, source, panel));
            assert!(!source.target(panel).allows(command, empty, panel));
            assert!(!empty.target(panel).allows(command, source, panel));
        }
    }

    // A pending request has no origin either, but it is not an empty window.
    let request = open(&mut p).request();
    for scope in [Confirmation(request), Panel(1, Some(request)), Busy] {
        for target in [empty.target(scope), Document(&p).target(scope)] {
            assert!(
                FileCommand::ALL
                    .iter()
                    .all(|&c| !target.allows(c, empty, scope))
            );
        }
    }
    assert!(
        !Document(&p)
            .target(Background)
            .allows(Open, empty, Background)
    );
    assert!(Picker::start(1, empty, true).is_none());
    assert!(Picker::start(1, empty, false).is_some());
}

#[test]
fn file_details_expose_saved_destination_and_modified_state() {
    let blank = Presenter::untitled();
    let draft = blank.file_details().expect("blank draft identity");
    assert_eq!(draft.state(), labels::DRAFT);
    assert_eq!(draft.state_icon(), None);
    assert_eq!(draft.identity.state_icon(false), Icon::File);
    assert_eq!(draft.destination_label(), labels::NO_DESTINATION);

    let mut p = note("original");
    let untitled = p.file_details().expect("untitled identity");
    assert!(untitled.identity.modified);
    assert_eq!(untitled.state(), labels::UNSAVED_EDITS);
    assert_eq!(untitled.origin(), None);
    assert_eq!(untitled.destination_label(), labels::NO_DESTINATION);

    let path = "folder/a name longer than the header.txt";
    let files = Files {
        checked: pell_actions::files::CheckedFiles::CreateOnly(|_, _| Ok(())),
        ..FILES
    };
    let delivery = job(1, Document(&p), true, path).execute(files);
    assert!(receipt(delivery, 1, path, &p).record(&mut p));
    let saved = p.file_details().expect("saved identity");
    assert_eq!(saved.identity.name, "a name longer than the header.txt");
    assert_eq!(saved.destination_label(), path);
    assert_eq!(saved.origin().as_deref(), Some("folder"));
    assert_eq!(saved.state(), labels::CLEAN);
    assert_eq!(saved.state_icon(), Some(Icon::Saved));

    p.insert_source(&p.source_input().expect("input"), None, "!")
        .expect("edit");
    let modified = p.file_details().expect("modified identity");
    assert_eq!(modified.destination_label(), path);
    assert_eq!(modified.state(), labels::UNSAVED_EDITS);
    assert_eq!(modified.state_icon(), Some(Icon::FileMarked));
    assert_eq!(modified.identity.state_icon(false), Icon::FileMarked);
    // A change on disk needs attention first.
    assert_eq!(modified.identity.state_icon(true), Icon::FileChanged);
    assert!(modified.identity.title.contains(labels::MODIFIED));
}

fn values(facts: FileFacts) -> [String; 5] {
    facts.map(|fact| fact.value)
}

/// Facts for one displayed page of a source with a CSV extension hint.
fn page_facts(index: u64, spans: Vec<SourceSpan>, more: bool) -> [String; 5] {
    let mut spans = Some(spans);
    let mut i = Inspection::new(move |page| {
        Ok(SourcePage {
            offset: page * 8189,
            more: page < index || more,
            spans: if page == index {
                spans.take().expect("one read")
            } else {
                vec![SourceSpan::Text("x".into())]
            },
            editable: None,
        })
    })
    .with_path("table.csv".into())
    .with_formats(CSV);
    for page in 0..=index {
        let read = i.take_read().expect("page").execute();
        assert!(i.deliver(read));
        if page < index {
            i.activate(i.present().navigation[1].activation.expect("next"));
        }
    }
    values(i.file_facts())
}

#[test]
fn file_facts_follow_committed_bytes_and_a_typed_bom() {
    let mut p = Presenter::untitled();
    let facts = p.file_facts().expect("blank note");
    assert_eq!(
        facts.each_ref().map(|fact| fact.label),
        ["Format", "Encoding", "Size", "Edit limit", "Writing"]
    );
    assert_eq!(
        values(facts),
        [
            "Plain text",
            "UTF-8",
            "0 bytes",
            "131,072 bytes including any BOM",
            "Use Save As to create a file.",
        ]
    );

    p.insert_source(&p.source_input().expect("input"), None, "\u{feff}🌱")
        .expect("type");
    p.mark_source(&p.source_input().expect("input"), None, "日本", None)
        .expect("preedit");
    let [_, encoding, size, ..] = values(p.file_facts().expect("draft"));
    assert_eq!(encoding, "UTF-8 with BOM");
    assert_eq!(size, "7 bytes with unsaved edits");
    assert!(Presenter::source_fixture().file_facts().is_none());
}

#[test]
fn opened_file_facts_count_the_hidden_bom_and_keep_the_extension_hint() {
    let files = Files {
        formats: CSV,
        inspect: |_| {
            Inspection::new(|_| {
                Ok(SourcePage {
                    offset: 0,
                    more: false,
                    spans: vec![SourceSpan::Text("\u{feff}a,é".into())],
                    editable: Some(("\u{feff}".as_bytes(), "a,é".into())),
                })
            })
        },
        checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
            same_object: |_, _| Ok(false),
            same_destination: |bound, path| Ok(bound == path),
            probe: |_| Ok(DiskVersion::fixture("\u{feff}a,é", 0)),
            create: |_, _| unreachable!(),
            replace: |_, _, _| unreachable!(),
        }),
    };
    let Some(Opened::Editable(p)) = files.open("table.csv".into()) else {
        panic!("editable file");
    };
    assert_eq!(p.source_input().expect("body").text, "a,é");
    assert_eq!(
        values(p.file_facts().expect("opened")),
        [
            "Plain text · CSV by extension only",
            "UTF-8 with BOM",
            "7 bytes",
            "131,072 bytes including any BOM",
            "Save checks for changes on disk first.",
        ]
    );
}

#[test]
fn inspection_facts_never_extend_one_page_to_the_whole_file() {
    let text = || SourceSpan::Text("ab".into());
    let raw = || SourceSpan::Raw(vec![0xff]);
    for (index, spans, more, encoding, size, writing) in [
        (0, vec![], false, "UTF-8", "0 bytes", "Read-only. Editing"),
        (
            0,
            vec![text()],
            false,
            "UTF-8",
            "2 bytes",
            "Read-only. Editing",
        ),
        (
            0,
            vec![text(), raw()],
            false,
            "Not determined",
            "3 bytes",
            "Read-only. This page contains raw bytes.",
        ),
        (
            0,
            vec![text()],
            true,
            "Not determined",
            "More than 2 bytes",
            "Read-only. Editing",
        ),
        (
            1,
            vec![text()],
            false,
            "Not determined",
            "8,191 bytes",
            "Read-only. Editing",
        ),
    ] {
        let facts = page_facts(index, spans, more);
        assert_eq!(facts[0], "CSV by extension only");
        assert_eq!(facts[1], encoding);
        assert_eq!(facts[2], size);
        assert!(facts[4].starts_with(writing), "{}", facts[4]);
    }

    let unread = Inspection::new(|_| Err(ReadError::Failed));
    let [format, encoding, size, _, writing] = values(unread.file_facts());
    assert_eq!(
        [format, encoding, size].map(|v| v == "Not determined"),
        [true; 3]
    );
    assert_eq!(writing, "Read-only.");
}

#[test]
fn small_paged_sources_are_not_described_as_too_large() {
    let mut i = Inspection::new(|page| {
        Ok(SourcePage {
            offset: page,
            more: page == 0,
            spans: vec![SourceSpan::Raw(vec![0xff])],
            editable: None,
        })
    });
    for last in [false, true] {
        let read = i.take_read().expect("page").execute();
        assert!(i.deliver(read));
        let view = i.present();
        assert_eq!(view.reason, Some("Read-only pages"));
        assert_eq!(view.navigation[1].activation.is_none(), last);
        if let Some(next) = view.navigation[1].activation {
            i.activate(next);
        }
    }
}

#[test]
fn an_empty_unsaved_list_uses_the_name_of_its_page() {
    assert_eq!(labels::RECOVER_DRAFTS, "Unsaved tabs");
    assert_eq!(labels::NO_DRAFTS, "No unsaved tabs");
}

#[test]
fn file_shortcuts_survive_preedit_retirement_without_saving_the_mark() {
    let mut p = note("original");
    p.mark_source(&p.source_input().expect("input"), None, "日", None)
        .expect("preedit");
    let source = Document(&p);
    let shortcut = source.target(Background);
    assert!(matches!(p.draft(), Err(pell_actions::Rejection::Stale)));
    for command in [New, Open, SaveAs] {
        assert!(shortcut.allows(command, source, Background));
    }
    p.cancel_source(&p.source_input().expect("marked"))
        .expect("retire");
    let current = Document(&p);
    for command in [New, Open, SaveAs] {
        assert!(shortcut.allows(command, current, Background));
    }
    assert_eq!(p.draft().expect("draft").text(), "original");
}

#[test]
fn sample_can_start_new_without_offering_a_picker() {
    let sample = Presenter::source_fixture();
    let source = Document(&sample);
    let target = source.target(Background);
    assert!(target.allows(New, source, Background));
    assert!(!target.allows(Open, source, Background));
    assert!(!target.allows(SaveAs, source, Background));
}

#[test]
fn inspection_commands_follow_the_displayed_page_without_offering_save() {
    let mut i = (FILES.inspect)("first".into());
    let read = i.take_read().expect("initial").execute();
    assert!(i.deliver(read));
    let page = FileSource::Inspection(&i);
    let targets = [Background, Panel(1, None)].map(|scope| (scope, page.target(scope)));
    for (scope, target) in targets {
        assert!(target.allows(New, page, scope));
        assert!(target.allows(Open, page, scope));
        assert!(!target.allows(SaveAs, page, scope));
    }
    i.activate(i.present().navigation[1].activation.expect("next"));
    let next = FileSource::Inspection(&i);
    for (scope, target) in targets {
        for command in [New, Open] {
            assert!(!target.allows(command, next, scope));
            assert!(next.target(scope).allows(command, next, scope));
        }
    }
}

#[test]
fn only_the_current_decision_can_start_or_retry_save_as() {
    let mut p = note("original");
    let shortcut = Document(&p).target(Background);
    let menu = Document(&p).target(Panel(1, None));
    let decision = open(&mut p);
    let request = decision.request();
    let source = Document(&p);
    let dialog = Confirmation(request);
    let retry = Panel(2, Some(request));
    let save = source.target(dialog);
    let again = source.target(retry);
    for command in [New, Open, SaveAs] {
        assert!(!shortcut.allows(command, source, dialog));
        assert!(!menu.allows(command, source, Panel(1, None)));
    }
    for command in [New, Open] {
        assert!(!save.allows(command, source, dialog));
        assert!(!again.allows(command, source, retry));
    }
    assert!(save.allows(SaveAs, source, dialog));
    assert!(!save.allows(SaveAs, source, retry));
    assert!(again.allows(SaveAs, source, retry));
    assert!(matches!(
        decision.answer(&mut p, request, Cancel),
        Transition::Stay
    ));
    let replacement = open(&mut p);
    let fresh = Panel(2, Some(replacement.request()));
    let source = Document(&p);
    assert!(!again.allows(SaveAs, source, retry));
    assert!(!again.allows(SaveAs, source, fresh));
    assert!(source.target(fresh).allows(SaveAs, source, fresh));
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
    let mut other = note("original");
    let source = Document(&p);
    let Some(Ok(FileOutcome::Read(Opened::Editable(replacement)))) =
        job(1, source, false, "replacement")
            .execute(OPEN_FILES)
            .finish(1, Some(Path::new("replacement")), source)
    else {
        panic!("editable replacement");
    };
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
    let wrong = job(1, Document(&other), true, "fresh").execute(FILES);
    let wrong = receipt(wrong, 1, "fresh", &other);
    let Transition::Confirm(decision) = decision.written(&mut p, wrong) else {
        panic!("foreign receipt cannot resume Open");
    };
    assert!(p.destination().is_none());
    let written = job(2, Document(&p), true, "fresh").execute(FILES);
    let written = receipt(written, 2, "fresh", &p);
    let Transition::Proceed(Continuation::Open(Opened::Editable(next))) =
        decision.written(&mut p, written)
    else {
        panic!("save must resume Open");
    };
    assert!(next.accepts_draft(&expected));
    assert!(!next.accepts_draft(&other_copy));
    assert_eq!(next.source_input().expect("input").text, "replacement");
    assert_eq!(next.destination(), Some(Path::new("replacement")));
    assert!(!next.file_identity().expect("opened identity").modified);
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
    let details = i.file_details().expect("selected source identity");
    assert_eq!(details.identity.name, "new");
    assert_eq!(details.destination_label(), "new");
    assert_eq!(details.state(), "Read-only");
    assert_eq!(details.state_icon(), Some(Icon::Lock));
    assert!(!details.identity.modified);
    assert!(old.execute(FILES).finish(2, path, source).is_none());
    assert!(matches!(
        job(3, source, false, "old")
            .execute(FILES)
            .finish(3, path, source),
        Some(Err(FileError::Stale))
    ));
    for (name, expected) in [
        ("directory", FileError::UnsupportedFile),
        ("changed", FileError::ChangedWhileOpening),
    ] {
        assert!(
            matches!(job(4, source, false, name).execute(FILES).finish(4,Some(Path::new(name)),source),Some(Err(e)) if e==expected)
        );
    }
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
        assert!(matches!(
            picker.picked(2, Document(&p), Ok::<_, ()>(Some("fresh".into()))),
            Some(Err(FileError::Stale))
        ));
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
    assert!(matches!(
        picker.picked(1, next, Ok::<_, ()>(Some("new".into()))),
        Some(Err(FileError::Stale))
    ));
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
    assert!(matches!(
        picker.picked(1, Document(&p), Ok::<_, ()>(Some("fresh".into()))),
        Some(Err(FileError::Stale))
    ));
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
        formats: &[],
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
        checked: CheckedFiles::Fixture(pell_actions::files::Fixture {
            same_object: |_, _| Ok(false),
            same_destination: |bound, path| Ok(bound == path),
            probe: |_| Ok(DiskVersion::fixture("\u{feff}start", 0)),
            create: |path, (prefix, content)| {
                assert_eq!(path, Path::new("fresh"));
                assert_eq!(prefix, "\u{feff}");
                let mut text = prefix.to_owned();
                text.extend(content.chunks(0..content.len_bytes()).expect("full draft"));
                assert_eq!(text, "\u{feff}\u{feff}123456789ab");
                Ok(DiskVersion::settled_fixture(text, 0))
            },
            replace: |_, _, _| unreachable!(),
        }),
    };
    for next in [
        Continuation::Close,
        Continuation::New,
        Continuation::Open(Opened::Editable(note("replacement"))),
    ] {
        let Some(Opened::Editable(mut p)) = files.open("source".into()) else {
            panic!("editable BOM source")
        };
        assert_eq!(p.destination(), Some(Path::new("source")));
        assert_eq!(p.draft().expect("opened draft").text(), "\u{feff}start");
        assert!(!p.file_identity().expect("opened identity").modified);
        assert!(p.request_close().is_none());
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
        assert!(matches!(
            decision.written(&mut p, written),
            Transition::Stay
        ));
        assert!(p.pending_close().is_none());
        assert_eq!(p.destination(), Some(Path::new("fresh")));
        assert_eq!(
            p.source_input().expect("input").text,
            "\u{feff}123456789ab!"
        );
        assert!(p.file_identity().expect("note").modified);
        let Transition::Confirm(fresh) = Decision::start(&mut p, Continuation::Close) else {
            panic!("new edit still needs an answer")
        };
        let Transition::Confirm(fresh) = fresh.answer(&mut p, request, Discard) else {
            panic!("old discard must be refused")
        };
        let current = fresh.request();
        assert!(matches!(
            fresh.answer(&mut p, current, Cancel),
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
fn shared_baseline_excludes_other_jobs_through_delivery_and_retires_them_on_record() {
    let mut p = note("original");
    let source = Document(&p);
    let stale = job(89, source, true, "must not execute");
    let busy = job(90, source, true, "must not execute");
    let first = job(91, source, true, "fresh").execute(FILES);
    let written = receipt(first, 91, "fresh", &p);
    let rejected = busy.execute(FILES);
    assert!(matches!(
        rejected.finish(90, Some(Path::new("must not execute")), Document(&p)),
        Some(Err(FileError::Stale))
    ));
    assert!(written.record(&mut p));
    let rejected = stale.execute(FILES);
    assert!(matches!(
        rejected.finish(89, Some(Path::new("must not execute")), Document(&p)),
        Some(Err(FileError::Stale))
    ));

    let files = Files {
        checked: pell_actions::files::CheckedFiles::CreateOnly(|_, _| Ok(())),
        ..FILES
    };
    let pending = job(1, Document(&p), true, "pending").execute(files);
    let retry = job(2, Document(&p), true, "retry");
    drop(pending);
    assert!(receipt(retry.execute(files), 2, "retry", &p).record(&mut p));
    assert_eq!(p.destination(), Some(Path::new("retry")));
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
    let scope = Panel(1, Some(decision.request()));
    let target = source.target(scope);
    assert!(target.allows(SaveAs, source, scope));
    assert!(!target.allows(Open, source, scope));
    assert!(!target.allows(New, source, scope));
    let retry = job(2, source, true, "fresh").execute(FILES);
    let written = receipt(retry, 2, "fresh", &p);
    assert!(matches!(
        decision.written(&mut p, written),
        Transition::Proceed(Continuation::Open(_))
    ));
    assert_eq!(p.destination(), Some(Path::new("fresh")));
}

mod lifecycle {
    use super::*;
    use pell_views::operations::{
        FileCompletion, FileJob, FileKind, FileLifecycle, FilePhase, PickerCompletion,
    };

    fn select(
        flow: &mut FileLifecycle,
        source: FileSource<'_>,
        kind: FileKind,
        path: &str,
    ) -> FileJob {
        let picker = flow.start_picker(kind, source).expect("picker");
        let Some(PickerCompletion::Job(job)) =
            flow.picked(picker, source, Ok::<_, ()>(Some(path.into())))
        else {
            panic!("current selection")
        };
        job
    }

    #[test]
    fn save_as_refuses_occupied_destination_and_retries_from_both_menu_routes() {
        for menu in [FileMenu::File, FileMenu::leading(false)] {
            let mut p = note("original");
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let source = Document(&p);
            let scope = flow.scope();
            let target = source.target(scope);
            assert!(
                menu.commands(target, source, scope)
                    .any(|command| command == SaveAs)
            );

            let taken = select(&mut flow, source, FileKind::SaveAs, "taken").execute(FILES);
            assert!(matches!(
                flow.deliver_document(taken, &mut p),
                Some(FileCompletion::Failed)
            ));
            assert!(matches!(
                flow.phase(),
                FilePhase::Failed {
                    error: FileError::Exists,
                    ..
                }
            ));
            assert_eq!(p.destination(), None);
            assert!(
                p.file_details()
                    .expect("unsaved identity")
                    .identity
                    .modified
            );
            assert_eq!(p.draft().expect("unchanged draft").text(), "original");

            let source = Document(&p);
            let scope = flow.scope();
            assert!(
                !menu
                    .commands(target, source, scope)
                    .any(|command| command == SaveAs)
            );
            let retry = source.target(scope);
            assert!(
                menu.commands(retry, source, scope)
                    .any(|command| command == SaveAs)
            );
            let fresh = select(&mut flow, source, FileKind::SaveAs, "fresh").execute(FILES);
            assert!(matches!(
                flow.deliver_document(fresh, &mut p),
                Some(FileCompletion::Saved)
            ));
            assert_eq!(p.destination(), Some(Path::new("fresh")));
        }
    }

    #[test]
    fn opposite_kind_picker_cannot_consume_the_same_generation() {
        let p = note("original");
        let source = Document(&p);
        for kind in [FileKind::Open, FileKind::SaveAs] {
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let picker = flow.start_picker(kind, source).expect("picker");
            let opposite = || {
                Picker::start(flow.generation(), source, kind == FileKind::Open)
                    .expect("opposite picker")
            };
            let (wrong_selection, wrong_failure) = (opposite(), opposite());
            let selected = Ok::<_, ()>(Some("fresh".into()));
            assert!(
                flow.picked(wrong_selection, source, selected.clone())
                    .is_none()
            );
            assert!(flow.picked(wrong_failure, source, Err(())).is_none());
            assert!(matches!(flow.phase(), FilePhase::Picking(active) if *active == kind));
            let Some(PickerCompletion::Job(job)) = flow.picked(picker, source, selected) else {
                panic!("genuine picker selection")
            };
            assert_eq!(job.path(), Path::new("fresh"));
            assert!(
                matches!(flow.phase(), FilePhase::Working { kind: active, .. } if *active == kind)
            );
        }
    }

    #[test]
    fn opposite_kind_delivery_cannot_consume_the_same_generation_and_path() {
        let failures = Files {
            formats: &[],
            inspect: |_| (FILES.inspect)("missing".into()),
            checked: pell_actions::files::CheckedFiles::CreateOnly(|_, _| {
                Err(ErrorKind::AlreadyExists.into())
            }),
        };
        for kind in [FileKind::Open, FileKind::SaveAs] {
            let mut p = note("original");
            let mut flow = FileLifecycle::default();
            flow.open_menu();
            let genuine = select(&mut flow, Document(&p), kind, "fresh");
            for files in [FILES, failures] {
                let opposite = job(
                    flow.generation(),
                    Document(&p),
                    kind == FileKind::Open,
                    "fresh",
                );
                assert!(
                    flow.deliver_document(opposite.execute(files), &mut p)
                        .is_none()
                );
                assert!(flow.scope() == Busy);
                assert_eq!(flow.phase().path(), Some(Path::new("fresh")));
                assert!(p.destination().is_none());
            }
            match (kind, flow.deliver_document(genuine.execute(FILES), &mut p)) {
                (FileKind::Open, Some(FileCompletion::Opened(_))) => {}
                (FileKind::SaveAs, Some(FileCompletion::Saved)) => {
                    assert_eq!(p.destination(), Some(Path::new("fresh")));
                }
                _ => panic!("genuine delivery completes"),
            }
            assert!(matches!(flow.phase(), FilePhase::Idle));
        }
    }

    #[test]
    fn cancellation_and_superseded_pickers_leave_the_restored_surface_alone() {
        let mut p = note("original");
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let menu = flow.generation();
        let picker = flow
            .start_picker(FileKind::Open, Document(&p))
            .expect("picker");
        assert_ne!(flow.generation(), menu);
        assert!(flow.scope() == Background);
        assert!(
            flow.picked(picker, Document(&p), Ok::<_, ()>(None))
                .is_none()
        );
        assert!(matches!(flow.phase(), FilePhase::Idle));

        flow.open_menu();
        let dismissed = flow
            .start_picker(FileKind::Open, Document(&p))
            .expect("picker");
        flow.dismiss();
        assert!(
            flow.picked(dismissed, Document(&p), Ok::<_, ()>(Some("new".into())))
                .is_none()
        );
        assert!(matches!(flow.phase(), FilePhase::Idle));

        flow.open_menu();
        let old = flow
            .start_picker(FileKind::Open, Document(&p))
            .expect("old picker");
        flow.open_menu();
        let next = flow
            .start_picker(FileKind::Open, Document(&p))
            .expect("new picker");
        assert!(flow.picked(old, Document(&p), Err(())).is_none());
        assert!(matches!(flow.phase(), FilePhase::Picking(FileKind::Open)));
        p.insert_source(&p.source_input().expect("input"), None, "!")
            .expect("type before picker return");
        // The picker belongs to a document that is no longer in front.
        let other = note("original!");
        assert!(
            flow.picked(next, Document(&other), Ok::<_, ()>(Some("new".into())))
                .is_none()
        );
        assert!(matches!(flow.phase(), FilePhase::Idle));
        assert_eq!(p.draft().expect("draft").text(), "original!");
    }

    #[test]
    fn a_file_chosen_after_an_edit_is_reported_and_a_late_cancel_is_silent() {
        let edits: [fn(&mut Presenter); 3] = [
            |p| {
                p.insert_source(&p.source_input().expect("input"), None, "!")
                    .expect("type behind the picker");
            },
            |p| {
                p.insert_source(&p.source_input().expect("input"), None, "!")
                    .expect("type behind the picker");
                p.source_command(&p.source_input().expect("input"), SourceCommand::Undo)
                    .expect("return to the same text");
            },
            |p| {
                p.mark_source(&p.source_input().expect("input"), None, "日", None)
                    .expect("compose behind the picker");
            },
        ];
        for kind in [FileKind::Open, FileKind::SaveAs] {
            for edit in edits {
                let mut p = note("original");
                let mut flow = FileLifecycle::default();
                flow.open_menu();
                let picker = flow.start_picker(kind, Document(&p)).expect("picker");
                edit(&mut p);
                let shown = p.source_input().expect("input").text;
                assert!(matches!(
                    flow.picked(picker, Document(&p), Ok::<_, ()>(Some("fresh".into()))),
                    Some(PickerCompletion::Failed)
                ));
                assert!(matches!(
                    flow.phase(),
                    FilePhase::Failed { kind: failed, path: None, error: FileError::Stale }
                        if *failed == kind
                ));
                assert_eq!(p.source_input().expect("input").text, shown);
                assert!(p.destination().is_none());

                let mut p = note("original");
                flow.open_menu();
                let picker = flow.start_picker(kind, Document(&p)).expect("picker");
                edit(&mut p);
                assert!(
                    flow.picked(picker, Document(&p), Ok::<_, ()>(None))
                        .is_none()
                );
                assert!(matches!(flow.phase(), FilePhase::Idle));
            }
        }
    }

    #[test]
    fn matching_delivery_finishes_once_and_wrong_path_exits_busy() {
        let mut p = note("original");
        let mut flow = FileLifecycle::default();
        let mut foreign = FileLifecycle::default();
        flow.open_menu();
        foreign.open_menu();
        let chosen = select(&mut flow, Document(&p), FileKind::Open, "new");
        let reversed = select(&mut foreign, Document(&p), FileKind::Open, "new");
        assert!(
            flow.deliver_document(reversed.execute(FILES), &mut p)
                .is_none()
        );
        assert!(flow.scope() == Busy);
        let id = flow.generation();
        let wrong = job(id, Document(&p), false, "other");
        assert!(matches!(
            flow.deliver_document(wrong.execute(FILES), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert!(matches!(
            flow.phase(),
            FilePhase::Failed {
                error: FileError::Stale,
                ..
            }
        ));
        assert_eq!(flow.phase().path(), Some(Path::new("new")));

        let retry = select(&mut flow, Document(&p), FileKind::Open, "new");
        let duplicate = job(flow.generation(), Document(&p), false, "new");
        assert!(
            flow.deliver_document(chosen.execute(FILES), &mut p)
                .is_none()
        );
        assert!(matches!(
            flow.deliver_document(retry.execute(FILES), &mut p),
            Some(FileCompletion::Opened(Opened::ReadOnly(_)))
        ));
        assert!(matches!(flow.phase(), FilePhase::Idle));
        flow.open_menu();
        let latest = select(&mut flow, Document(&p), FileKind::Open, "new");
        assert!(
            flow.deliver_document(duplicate.execute(FILES), &mut p)
                .is_none()
        );
        assert!(flow.scope() == Busy);
        assert!(matches!(
            flow.deliver_document(latest.execute(FILES), &mut p),
            Some(FileCompletion::Opened(_))
        ));
    }

    #[test]
    fn page_change_retires_selection_and_reports_matching_stale_read() {
        for path in ["new", "missing"] {
            let mut i = (FILES.inspect)("first".into());
            let read = i.take_read().expect("initial read").execute();
            assert!(i.deliver(read));
            let mut flow = FileLifecycle::default();
            let mut picking = FileLifecycle::default();
            flow.open_menu();
            picking.open_menu();
            let page = FileSource::Inspection(&i);
            let read = select(&mut flow, page, FileKind::Open, path);
            let picker = picking.start_picker(FileKind::Open, page).expect("picker");
            i.activate(i.present().navigation[1].activation.expect("next page"));
            assert!(
                picking
                    .picked(picker, FileSource::Inspection(&i), Err(()))
                    .is_none()
            );
            assert!(matches!(picking.phase(), FilePhase::Idle));
            assert!(matches!(
                flow.deliver_inspection(read.execute(FILES), &i),
                Some(FileCompletion::Failed)
            ));
            assert!(matches!(
                flow.phase(),
                FilePhase::Failed {
                    error: FileError::Stale,
                    ..
                }
            ));
        }
    }

    #[test]
    fn later_edit_records_baseline_and_ends_the_pending_open() {
        let mut p = note("original");
        let decision = open(&mut p);
        let request = decision.request();
        let mut flow = FileLifecycle::default();
        flow.set_decision(decision);
        flow.open_menu();
        let save = select(&mut flow, Document(&p), FileKind::SaveAs, "fresh");
        p.insert_source(&p.source_input().expect("input"), None, "!")
            .expect("later edit");
        assert!(matches!(
            flow.deliver_document(save.execute(FILES), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert!(matches!(
            flow.phase(),
            FilePhase::Failed {
                error: FileError::Stale,
                ..
            }
        ));
        assert!(flow.decision().is_none() && p.pending_close().is_none());
        let next = open(&mut p);
        assert!(matches!(
            next.answer(&mut p, request, Discard),
            Transition::Confirm(_)
        ));
        assert_eq!(p.destination(), Some(Path::new("fresh")));
        assert!(p.file_identity().expect("note").modified);
    }

    #[test]
    fn only_the_current_child_picker_cancellation_unlocks_the_leave_decision() {
        let mut p = note("original");
        let decision = open(&mut p);
        let request = decision.request();
        let mut flow = FileLifecycle::default();
        flow.set_decision(decision);
        let source = Document(&p);
        flow.open_menu();
        let stale = flow
            .start_picker(FileKind::SaveAs, source)
            .expect("old picker");
        flow.open_menu();
        let current = flow
            .start_picker(FileKind::SaveAs, source)
            .expect("current picker");

        assert!(flow.picked(stale, source, Ok::<_, ()>(None)).is_none());
        assert!(matches!(flow.phase(), FilePhase::Picking(FileKind::SaveAs)));
        assert!(flow.picked(current, source, Ok::<_, ()>(None)).is_none());
        assert!(matches!(flow.phase(), FilePhase::Idle));
        assert!(flow.scope() == Confirmation(request));
        assert!(
            source
                .target(flow.scope())
                .allows(SaveAs, source, flow.scope())
        );
    }

    #[test]
    fn child_cancel_and_failure_keep_open_until_exact_retry() {
        let mut p = note("original");
        let decision = open(&mut p);
        let request = decision.request();
        let mut flow = FileLifecycle::default();
        flow.set_decision(decision);
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, Document(&p))
            .expect("picker");
        assert!(
            flow.picked(picker, Document(&p), Ok::<_, ()>(None))
                .is_none()
        );
        assert!(flow.scope() == Confirmation(request));
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, Document(&p))
            .expect("picker");
        let attempt = flow.generation();
        assert!(matches!(
            flow.picked(picker, Document(&p), Err(())),
            Some(PickerCompletion::Failed)
        ));
        assert!(matches!(
            flow.phase(),
            FilePhase::Failed {
                error: FileError::Write,
                path: None,
                ..
            }
        ));
        let taken = select(&mut flow, Document(&p), FileKind::SaveAs, "taken");
        assert_ne!(flow.generation(), attempt);
        flow.dismiss();
        assert!(flow.scope() == Busy);
        let source = Document(&p);
        assert!(!source.target(Busy).allows(SaveAs, source, Busy));
        assert!(flow.decision().expect("pending Open").request() == request);
        assert!(matches!(
            flow.deliver_document(taken.execute(FILES), &mut p),
            Some(FileCompletion::Failed)
        ));
        assert!(matches!(
            flow.phase(),
            FilePhase::Failed {
                error: FileError::Exists,
                ..
            }
        ));
        let source = Document(&p);
        assert!(
            source
                .target(flow.scope())
                .allows(SaveAs, source, flow.scope())
        );
        assert_eq!(
            p.draft().expect("failed save leaves the draft").text(),
            "original"
        );
        assert!(flow.decision().expect("pending Open").request() == request);

        flow.open_menu();
        let retry = flow
            .start_picker(FileKind::SaveAs, Document(&p))
            .expect("retry picker");
        assert!(
            flow.picked(retry, Document(&p), Ok::<_, ()>(None))
                .is_none()
        );
        assert!(flow.scope() == Confirmation(request));
        flow.open_menu();
        let retry = select(&mut flow, Document(&p), FileKind::SaveAs, "fresh");
        assert!(matches!(
            flow.deliver_document(retry.execute(FILES), &mut p),
            Some(FileCompletion::Proceed(Continuation::Open(Opened::Editable(next))))
                if next.draft().expect("opened draft").text() == "replacement"
        ));
        assert!(flow.decision().is_none());
        assert!(p.pending_close().is_none());
        assert_eq!(p.destination(), Some(Path::new("fresh")));
    }
}
