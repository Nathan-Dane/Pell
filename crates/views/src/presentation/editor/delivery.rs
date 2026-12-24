use super::*;
use crate::presentation::{CloseAnswer::Discard, SourceInput};
use crate::source::{Affinity, Anchor};
use pell_actions::HistoryCommand;

impl Editor {
    fn bind_source(&mut self, pane: PaneState) -> PaneState {
        self.retire_binding();
        let previous = std::mem::replace(&mut self.pane, pane);
        self.pane.refresh_target();
        previous
    }
}

fn input(p: &Presenter) -> SourceInput {
    p.source_input().expect("active source")
}

#[test]
fn sample_binds_the_supplied_snapshot_to_its_edit_limit() {
    let session = Session::new(SAMPLE.into());
    let snapshot = session.snapshot();
    let mut presenter = Presenter::sample(session);
    let Model::Editor(editor) = &presenter.0 else {
        panic!("sample editor");
    };
    assert_eq!(editor.view_target().0, snapshot);

    presenter.activate(presenter.present().modes[1].activation.expect("Source"));
    let source = input(&presenter);
    let over = "a".repeat(SAMPLE.len() + 1);
    assert_eq!(
        presenter.replace_source(&source, &over),
        Err(Rejection::TooLarge)
    );
    assert_eq!(input(&presenter).text, SAMPLE);
    assert!(presenter.present().undo.activation.is_none());
}

fn deliver_external_undo(p: &mut Presenter) -> Result<(), Rejection> {
    let editor = p.checked_editor(&input(p))?;
    let actions = &mut editor.session.actions;
    let snapshot = actions.snapshot();
    let undo = HistoryCommand::Undo.execute(actions, snapshot)?;
    editor.pane.observe(&undo)
}

#[test]
fn intervening_edit_and_undo_invalidate_discard_even_at_identical_bytes() -> Result<(), Rejection> {
    let mut p = Presenter::source_fixture();
    p.replace_source(&input(&p), "x")?;
    let initial = input(&p).text;
    let old = p.request_close().expect("dirty");
    p.replace_source(&input(&p), "x")?;
    deliver_external_undo(&mut p)?;
    assert_eq!(input(&p).text, initial);
    assert!(!p.answer_close(&old, Discard));
    assert!(p.pending_close().is_none());
    Ok(())
}

#[test]
fn changed_source_refuses_discard() -> Result<(), Rejection> {
    use crate::operations::{Continuation, Decision, Transition};
    use crate::presentation::files::{Opened, labels};

    let mut p = Presenter::untitled();
    p.insert_source(&input(&p), None, "original")?;
    let mut replacement = Presenter::untitled();
    replacement.insert_source(&input(&replacement), None, "replacement")?;
    let next = Continuation::Open(Opened::Editable(replacement));
    let Transition::Confirm(decision) = Decision::start(&mut p, next) else {
        panic!("dirty document must prompt");
    };
    assert_eq!(decision.warning(), labels::REPLACE);
    let request = decision.request();
    deliver_external_undo(&mut p)?;
    assert!(matches!(
        decision.answer(&mut p, request, Discard),
        Transition::Stay
    ));
    assert!(p.pending_close().is_none());
    assert!(input(&p).text.is_empty());
    Ok(())
}

#[test]
fn new_rechecks_revision_and_byte_limit() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.insert_source(&input(&p), None, &"a".repeat(EDITABLE_LIMIT))?;
    assert!(p.insert_source(&input(&p), None, "b").is_err());
    assert_eq!(input(&p).text.len(), EDITABLE_LIMIT);
    let old = p.request_new().expect("dirty");
    deliver_external_undo(&mut p)?;
    assert!(!p.answer_new(&old, Discard));
    assert!(p.request_new().is_none());
    Ok(())
}

#[test]
fn canceling_a_picker_preserves_the_decision_and_undo_invalidates_it() -> Result<(), Rejection> {
    use crate::{
        operations::{Decision, FileError, FileOutcome, FileSource::Document, Picker, Transition},
        presentation::files::Files,
    };
    use std::path::Path;

    let mut p = Presenter::untitled();
    p.insert_source(&input(&p), None, "a")?;
    p.insert_source(&input(&p), None, "b")?;
    let request = p.request_close().expect("dirty");
    let canceled = Picker::start(1, Document(&p), true).expect("start picker");
    assert!(
        canceled
            .picked(1, Document(&p), Ok::<_, ()>(None))
            .is_none()
    );
    assert_eq!(
        p.pending_close().expect("still deciding").id(),
        request.id()
    );
    assert_eq!(input(&p).text, "ab");
    assert!(p.destination().is_none());
    let decision = Decision::at_launch(&mut p).expect("pending Close");
    let pending = Picker::start(2, Document(&p), true).expect("retry");
    let delivery = Picker::start(3, Document(&p), true)
        .expect("save")
        .picked(3, Document(&p), Ok::<_, ()>(Some("saved".into())))
        .expect("current picker")
        .expect("write selected")
        .execute(Files {
            formats: &[],
            inspect: |_| panic!("Save As should not inspect"),
            checked: pell_actions::files::CheckedFiles::CreateOnly(|_, text| {
                assert_eq!(text, "ab");
                Ok(())
            }),
        });
    deliver_external_undo(&mut p)?;
    assert!(matches!(p.draft(), Err(pell_actions::Rejection::Stale)));
    assert!(matches!(
        pending.picked(2, Document(&p), Ok::<_, ()>(Some("late".into()))),
        Some(Err(FileError::Stale))
    ));
    let Some(Ok(FileOutcome::Written(receipt))) =
        delivery.finish(3, Some(Path::new("saved")), Document(&p))
    else {
        panic!("same-session write should survive undo");
    };
    let Transition::Confirm(decision) = decision.written(&mut p, receipt) else {
        panic!("earlier revision cannot complete Close");
    };
    assert!(matches!(
        decision.answer(&mut p, request, Discard),
        Transition::Stay
    ));
    assert_eq!(p.destination(), Some(Path::new("saved")));
    assert!(p.file_identity().expect("saved identity").modified);
    assert_eq!(input(&p).text, "a");
    Ok(())
}

fn after(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Affinity::After,
    }
}

fn backwards(end: usize) -> Selection {
    Selection {
        anchor: after(end),
        head: Anchor {
            byte: 1,
            affinity: Affinity::Before,
        },
    }
}

#[test]
fn panes_recover_their_viewport_but_never_their_old_file_targets() -> Result<(), Rejection> {
    use crate::operations::{FileCommand, FileScope, FileSource};
    let mut p = Presenter::temporary(b"", "a\nb\nc".into());
    let scope = FileScope::Background;
    let files = FileSource::Document(&p).target(scope);
    let draft = p.draft().expect("copy");
    let original = input(&p);
    p.zoom_source(&original, original.viewport.zoom.larger())?;
    p.remember_source_row(&original, after(4))?;
    assert!(p.accepts_draft(&draft));
    assert!(files.allows(FileCommand::SaveAs, FileSource::Document(&p), scope));
    assert!(p.request_close().is_none());
    let a = input(&p);
    assert_eq!(a.selection, original.selection);
    assert_eq!(a.viewport.reading, after(4));
    assert_eq!(a.viewport.zoom, original.viewport.zoom.larger());
    let editor = p.checked_editor(&original)?;
    let second = PaneState::new(&editor.session);
    let first = editor.bind_source(second);
    let b = input(&p);
    assert_eq!(b.viewport, original.viewport);
    p.remember_source_row(&b, after(2))?;
    p.zoom_source(&b, b.viewport.zoom.smaller())?;
    let other_files = FileSource::Document(&p).target(scope);
    let second = p.checked_editor(&b)?.bind_source(first);
    let returned = input(&p);
    assert_eq!(returned.viewport, a.viewport);
    assert!(!returned.binding.same_binding(a.binding));
    for stale in [&a, &b] {
        assert_eq!(
            p.zoom_source(stale, original.viewport.zoom),
            Err(Rejection::Stale)
        );
        assert_eq!(
            p.remember_source_row(stale, after(0)),
            Err(Rejection::Stale)
        );
    }
    let source = FileSource::Document(&p);
    for command in [FileCommand::Open, FileCommand::SaveAs, FileCommand::New] {
        assert!(!files.allows(command, source, scope));
        assert!(!other_files.allows(command, source, scope));
        assert!(source.target(scope).allows(command, source, scope));
    }
    assert_eq!(input(&p).viewport, a.viewport);
    p.checked_editor(&returned)?.bind_source(second);
    assert_eq!(input(&p).viewport.reading, after(2));
    assert_eq!(input(&p).viewport.zoom, original.viewport.zoom.smaller());
    Ok(())
}

#[test]
fn source_return_preserves_reading_but_new_and_open_start_fresh() -> Result<(), Rejection> {
    let mut p = Presenter::source_fixture();
    let start = input(&p);
    let row = super::super::source_rows(&start.text)
        .nth(1)
        .expect("second row");
    p.remember_source_row(&start, after(row.start))?;
    p.zoom_source(&start, start.viewport.zoom.larger())?;
    let saved = input(&p);
    for _ in 0..2 {
        let switch = p
            .present()
            .view_destination()
            .expect("view")
            .activation
            .expect("switch");
        p.activate(switch);
    }
    let returned = input(&p);
    assert_eq!(returned.viewport, saved.viewport);
    assert!(!returned.binding.same_binding(saved.binding));
    p.mark_source(&returned, None, "mark\n", None)?;
    assert_eq!(
        p.remember_source_row(&input(&p), after(5)),
        Err(Rejection::Stale)
    );
    p.cancel_source(&input(&p))?;
    assert_eq!(input(&p).viewport, saved.viewport);
    for mut replacement in [
        Presenter::untitled(),
        Presenter::temporary(b"", "new".into()),
    ] {
        let fresh = input(&replacement);
        assert_eq!(fresh.viewport, start.viewport);
        assert!(!fresh.binding.same_binding(start.binding));
        assert_eq!(
            replacement.zoom_source(&returned, saved.viewport.zoom),
            Err(Rejection::Stale)
        );
        replacement.replace_source(&fresh, "x")?;
        assert!(input(&replacement).binding.same_binding(fresh.binding));
    }
    Ok(())
}

#[test]
fn displayed_history_expires_when_the_same_pane_returns() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), "a🌱")?;
    // Both panes move once to the same caret at the same revision.
    p.select_source(&input(&p), Selection::caret(after(1)))?;
    let original = input(&p);
    let undo_a = p.present().undo.activation.expect("undo A");
    let editor = p.checked_editor(&original)?;
    let mut b = PaneState::new(&editor.session);
    b.source
        .select(&editor.session.actions, original.selection)?;
    let a = editor.bind_source(b);
    assert!(!p.accepts_document_intent(undo_a));
    let undo_b = p.present().undo.activation.expect("undo B");
    p.checked_editor(&input(&p))?.bind_source(a);
    assert_eq!(input(&p).selection, original.selection);
    assert_eq!(p.replace_source(&original, "late"), Err(Rejection::Stale));
    for stale in [undo_a, undo_b] {
        assert!(!p.accepts_document_intent(stale));
        p.activate(stale);
        assert_eq!(input(&p).text, "a🌱");
    }
    let current = input(&p);
    p.mark_source(&current, None, "日", None)?;
    let marked = input(&p);
    p.activate(undo_a);
    assert_eq!(input(&p).text, "a日🌱");
    p.cancel_source(&marked)?;
    p.activate(p.present().undo.activation.expect("fresh undo"));
    assert!(input(&p).text.is_empty());
    assert!(p.present().undo.activation.is_none());
    Ok(())
}

#[test]
fn two_bindings_share_one_history_and_retire_only_displaced_marks() -> Result<(), Rejection> {
    let mut presenter = Presenter::temporary(b"", "aøz".into());
    let initial = presenter.source_input().expect("source");
    presenter.remember_source_row(&initial, after(4))?;
    presenter.select_source(&initial, backwards(4))?;
    let selected = presenter.source_input().expect("selection");
    presenter.mark_source(&selected, Some(0..1), "日", None)?;
    let marked = presenter.source_input().expect("mark");
    let editor = presenter.checked_editor(&marked)?;
    let mut writer = PaneState::new(&editor.session);
    let actions = &mut editor.session.actions;
    writer.source.select(actions, backwards(3))?;
    writer.finish_input();

    let same = writer
        .source
        .replace(actions, &writer.source.target(), "ø")?;
    writer.finish_input();
    editor.pane.observe(&same)?;
    assert_eq!(editor.input().expect("preedit").text, "日øz");
    presenter.mark_source(&marked, None, "本", None)?;
    let pending = presenter.source_input().expect("updated mark");
    let editor = presenter.checked_editor(&pending)?;
    let change =
        writer
            .source
            .replace(&mut editor.session.actions, &writer.source.target(), "🌱")?;
    writer.finish_input();
    editor.pane.observe(&change)?;
    assert_eq!(writer.source.selection(), Selection::caret(after(5)));
    assert_eq!(editor.pane.source.selection(), backwards(6));
    assert!(editor.pane.composition.is_none());
    assert!(editor.input().expect("committed").marked.is_none());
    assert_eq!(presenter.unmark_source(&pending), Err(Rejection::Stale));
    assert_eq!(
        presenter.insert_source(&pending, None, "本"),
        Err(Rejection::Stale)
    );

    let current = presenter.source_input().expect("current");
    presenter.mark_source(&current, Some(0..1), "新", None)?;
    let fresh = presenter.source_input().expect("new mark");
    let editor = presenter.checked_editor(&fresh)?;
    assert_eq!(editor.pane.observe(&change), Err(Rejection::Stale));
    assert_eq!(editor.input().expect("still marked").text, "新🌱z");
    assert_eq!(
        presenter.mark_source(&pending, None, "旧", None),
        Err(Rejection::Stale)
    );
    presenter.cancel_source(&fresh)?;

    let reader = presenter.source_input().expect("restored");
    assert_eq!(reader.selection, backwards(6));
    assert_eq!(reader.viewport.reading, after(6));
    let editor = presenter.checked_editor(&reader)?;
    let undo = editor.edit(
        editor.edit_target(),
        EditIntent::History(HistoryCommand::Undo),
    )?;
    writer.observe(&undo)?;
    assert_eq!(editor.session.text(), "aøz");
    assert!(!editor.session.actions.document().can_undo());
    assert_eq!(
        editor.input().expect("after undo").viewport.reading,
        after(4)
    );
    assert_eq!(editor.pane.source.selection(), backwards(4));
    assert_eq!(writer.source.selection(), Selection::caret(after(3)));

    // Redo from the other binding, keeping just one visible pane.
    let mut reader = editor.bind_source(writer);
    let redo = editor.edit(
        editor.edit_target(),
        EditIntent::History(HistoryCommand::Redo),
    )?;
    reader.observe(&redo)?;
    assert_eq!(editor.session.text(), "a🌱z");
    assert!(!editor.session.actions.document().can_redo());
    assert_eq!(editor.pane.source.selection(), Selection::caret(after(5)));
    assert_eq!(reader.source.selection(), backwards(6));
    Ok(())
}

#[test]
fn undo_remaps_the_directed_selection_displaced_by_preedit() -> Result<(), Rejection> {
    let mut presenter = Presenter::source_fixture();
    presenter.replace_source(&input(&presenter), "🌱")?;
    let directed = |offset| Selection {
        anchor: Anchor {
            byte: offset + 6,
            affinity: Affinity::Before,
        },
        head: after(offset + 4),
    };
    let selection = directed("🌱".len());
    presenter.select_source(&input(&presenter), selection)?;
    presenter.mark_source(&input(&presenter), Some(2..3), "日", None)?;
    let pending = input(&presenter);

    // Another writer's accepted undo must reach even a composing pane.
    deliver_external_undo(&mut presenter)?;

    let restored = input(&presenter);
    assert_eq!(restored.text, SAMPLE);
    assert!(restored.marked.is_none());
    assert_eq!(restored.selection, directed(0));
    assert_eq!(presenter.unmark_source(&pending), Err(Rejection::Stale));
    presenter
        .source_command(&restored, crate::presentation::SourceCommand::Redo)
        .expect("redo prefix");
    assert_eq!(input(&presenter).selection, selection);
    Ok(())
}
