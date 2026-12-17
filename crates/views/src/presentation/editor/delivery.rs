use super::*;
use crate::source::{Affinity, Anchor};
use pell_actions::HistoryCommand;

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
fn two_bindings_share_one_history_and_retire_only_displaced_marks() -> Result<(), Rejection> {
    let mut presenter = Presenter::temporary(b"", "aøz".into());
    let initial = presenter.source_input().expect("source");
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
    let editor = presenter.checked_editor(&reader)?;
    let undo = editor.edit(change.snapshot(), EditIntent::History(HistoryCommand::Undo))?;
    writer.observe(&undo)?;
    assert_eq!(editor.session.text(), "aøz");
    assert!(!editor.session.actions.document().can_undo());
    assert_eq!(editor.pane.source.selection(), backwards(4));
    assert_eq!(writer.source.selection(), Selection::caret(after(3)));

    // Redo from the other binding, keeping just one visible pane.
    let mut reader = std::mem::replace(&mut editor.pane, writer);
    let redo = editor.edit(undo.snapshot(), EditIntent::History(HistoryCommand::Redo))?;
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
    let input = |p: &Presenter| p.source_input().expect("source");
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
    let editor = presenter.checked_editor(&pending)?;
    let actions = &mut editor.session.actions;
    let snapshot = actions.snapshot();
    let undo = HistoryCommand::Undo.execute(actions, snapshot)?;
    editor.pane.observe(&undo)?;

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
