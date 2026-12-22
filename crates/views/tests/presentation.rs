use pell_actions::Session;
use pell_views::SAMPLE;
use pell_views::presentation::{
    Affinity, Anchor, CommandError, Content, Intent, Line, Presenter, Rejection, Selection,
    SourceCommand, SourceInput, State,
};

fn source() -> Presenter {
    let mut presenter = Presenter::sample(Session::new(SAMPLE.into()));
    mode(&mut presenter, 1);
    presenter
}

fn mode(presenter: &mut Presenter, index: usize) {
    presenter.activate(presenter.present().modes[index].activation.expect("mode"));
}

fn input(presenter: &Presenter) -> SourceInput {
    presenter.source_input().expect("active source")
}

fn selection(anchor: usize, head: usize) -> Selection {
    let at = |byte| Anchor {
        byte,
        affinity: Affinity::After,
    };
    Selection {
        anchor: at(anchor),
        head: at(head),
    }
}

fn undo(presenter: &mut Presenter) {
    presenter.activate(presenter.present().undo.activation.expect("undo"));
}

fn redo(presenter: &mut Presenter) {
    let redo = match presenter.present().content {
        Content::Note { redo, .. } | Content::Source { redo, .. } => redo,
        _ => panic!("expected sample"),
    };
    presenter.activate(redo.activation.expect("redo"));
}

#[test]
fn selection_round_trip_retires_history_but_preserves_the_draft() {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), "a🌱").expect("edit");
    let draft = p.draft().expect("save");
    let original = input(&p).selection;
    let stale = p.present().undo.activation.expect("undo");
    p.select_source(&input(&p), selection(5, 0))
        .expect("select");
    assert!(p.accepts_draft(&draft));
    p.select_source(&input(&p), original).expect("return");
    assert!(p.accepts_draft(&draft));
    assert!(!p.accepts_document_intent(stale));
    p.activate(stale);
    assert_eq!(input(&p).selection, original);
    assert_eq!(input(&p).text, draft.text());

    let fresh = p.present().undo.activation.expect("fresh undo");
    p.select_source(&input(&p), original)
        .expect("same selection");
    p.cancel_source(&input(&p)).expect("retire native handler");
    assert!(p.present().undo.activation.is_some());
    assert!(p.accepts_document_intent(fresh));
    p.activate(fresh);
    assert!(input(&p).text.is_empty());
    assert!(!p.accepts_draft(&draft));
}

#[test]
fn view_round_trip_retires_new_file_and_cut_without_retiring_fresh_input() {
    use pell_views::operations::{FileCommand, FileScope, FileSource};
    use pell_views::presentation::{ClipboardCommand, ClipboardReply};

    let mut p = source();
    let new = p
        .present()
        .new_note
        .expect("new")
        .activation
        .expect("enabled");
    let file = FileSource::Document(&p).target(FileScope::Background);
    let allows = |p: &Presenter| {
        file.allows(
            FileCommand::New,
            FileSource::Document(p),
            FileScope::Background,
        )
    };
    p.source_command(&input(&p), SourceCommand::SelectAll)
        .expect("select");
    assert!(p.accepts_document_intent(new));
    assert!(allows(&p));
    let cut = p
        .begin_clipboard(&input(&p), ClipboardCommand::Cut)
        .expect("cut")
        .expect("selected");
    let reply = ClipboardReply::Written(cut.write().expect("text").to_owned());
    mode(&mut p, 0);
    mode(&mut p, 1);
    assert!(matches!(
        p.finish_clipboard(cut, reply),
        Err(CommandError::Rejected(Rejection::Stale))
    ));
    assert_eq!(input(&p).text, SAMPLE);
    p.mark_source(&input(&p), None, "draft", None)
        .expect("mark");
    let marked = input(&p);
    assert!(!p.accepts_document_intent(new));
    assert!(!allows(&p));
    let fresh = p
        .present()
        .new_note
        .expect("new")
        .activation
        .expect("fresh");
    assert!(p.accepts_document_intent(fresh));
    p.cancel_source(&marked).expect("still current");
    assert!(p.accepts_document_intent(fresh));
    assert_eq!(input(&p).text, SAMPLE);
}

#[test]
fn old_view_switch_cannot_cancel_a_new_mark() {
    let mut p = source();
    let old = p.present().modes[0].activation.expect("note");
    p.activate(old);
    mode(&mut p, 1);
    p.mark_source(&input(&p), None, "draft", None)
        .expect("mark");
    let marked = input(&p);
    assert!(!p.accepts_document_intent(old));
    p.activate(old);
    assert_eq!(input(&p).text, marked.text);
    p.cancel_source(&marked).expect("mark still current");
    mode(&mut p, 0);
    assert!(p.source_input().is_none());
}

#[test]
fn displayed_redo_expires_after_a_view_round_trip() {
    let mut p = Presenter::sample(Session::new(SAMPLE.into()));
    p.activate(first_toggle(&p));
    undo(&mut p);
    let Content::Note { redo: control, .. } = p.present().content else {
        panic!("note");
    };
    let stale = control.activation.expect("redo");
    mode(&mut p, 1);
    assert!(!p.accepts_document_intent(stale));
    mode(&mut p, 0);
    assert!(!p.accepts_document_intent(stale));
    p.activate(stale);
    assert!(p.present().undo.activation.is_none());
    redo(&mut p);
    assert!(p.present().undo.activation.is_some());
}

#[test]
fn history_keeps_the_displayed_session_and_revision() {
    let mut p = Presenter::untitled();
    let mut other = Presenter::untitled();
    for editor in [&mut p, &mut other] {
        editor
            .replace_source(&input(editor), "a🌱")
            .expect("single edit");
    }
    let first = input(&p);
    let undo_first = p.present().undo.activation.expect("undo");
    assert!(p.accepts_document_intent(undo_first));
    assert!(!other.accepts_document_intent(undo_first));
    other.activate(undo_first);
    assert!(other.present().status_is_refusal);
    assert_eq!(input(&other).text, "a🌱");
    assert_eq!(
        other.source_command(&first, SourceCommand::Undo),
        Err(CommandError::Rejected(Rejection::Stale))
    );

    p.activate(undo_first);
    assert_eq!(input(&p).text, "");
    assert!(p.present().undo.activation.is_none());
    assert_eq!(
        p.source_command(&input(&p), SourceCommand::Undo),
        Err(CommandError::Rejected(Rejection::EmptyHistory))
    );
    p.source_command(&input(&p), SourceCommand::Redo)
        .expect("one redo");
    assert_eq!(input(&p).text, "a🌱");
    assert!(!p.accepts_document_intent(undo_first));
    p.activate(undo_first);
    assert!(p.present().status_is_refusal);
    assert_eq!(
        p.source_command(&first, SourceCommand::Undo),
        Err(CommandError::Rejected(Rejection::Stale))
    );
    assert_eq!(input(&p).text, "a🌱");
    assert_eq!(input(&p).selection, first.selection);
    p.source_command(&input(&p), SourceCommand::Undo)
        .expect("fresh undo");
    assert_eq!(input(&p).text, "");
    redo(&mut p);
    assert_eq!(input(&p).text, "a🌱");
    assert_eq!(
        p.source_command(&input(&p), SourceCommand::Redo),
        Err(CommandError::Rejected(Rejection::EmptyHistory))
    );
}

#[test]
fn source_fixture_switches_the_real_sample_and_protects_edits() {
    let mut p = Presenter::source_fixture();
    assert_eq!(input(&p).text, SAMPLE);
    let note = p.present().view_destination().expect("view note");
    assert_eq!(note.id, p.present().modes[0].id);
    p.activate(note.activation.expect("note"));
    let source = p.present().view_destination().expect("view source");
    assert_eq!(source.id, p.present().modes[1].id);
    p.activate(source.activation.expect("source"));
    assert!(p.request_close().is_none());
    p.replace_source(&input(&p), "!").expect("edit");
    assert!(
        p.present()
            .view_destination()
            .expect("note")
            .activation
            .is_none()
    );
    assert!(p.request_close().is_some());
}

#[test]
fn held_document_controls_require_the_displayed_session_revision_and_view() {
    let mut p = Presenter::sample(Session::new(SAMPLE.into()));
    let task = first_toggle(&p);
    let source = p
        .present()
        .view_destination()
        .expect("source")
        .activation
        .expect("switch");
    assert!(p.accepts_document_intent(task));
    assert!(p.accepts_document_intent(source));
    let other = Presenter::sample(Session::new(SAMPLE.into()));
    assert!(!other.accepts_document_intent(task));
    assert!(!other.accepts_document_intent(source));
    p.activate(source);
    assert!(!p.accepts_document_intent(task));
    assert!(!p.accepts_document_intent(source));
    mode(&mut p, 0);
    assert!(!p.accepts_document_intent(task));
    p.activate(task);
    assert!(p.present().undo.activation.is_none());
    p.activate(first_toggle(&p));
    // Both controls remain enabled, but a release must not adopt a fresh revision.
    assert!(
        p.present()
            .view_destination()
            .expect("source")
            .activation
            .is_some()
    );
    assert!(!p.accepts_document_intent(source));
    assert!(!p.accepts_document_intent(task));
    p.activate(source);
    assert!(p.source_input().is_none());
}

#[test]
fn queued_input_expires_on_exit_selection_and_edit() {
    let mut p = source();
    let old = input(&p);
    let mut other = source();
    assert_eq!(other.replace_source(&old, "x"), Err(Rejection::Stale));
    mode(&mut p, 0);
    assert!(p.source_input().is_none());
    assert_eq!(p.replace_source(&old, "x"), Err(Rejection::Stale));
    mode(&mut p, 1);
    assert_eq!(p.replace_source(&old, "x"), Err(Rejection::Stale));
    let current = input(&p);
    let range = selection(2, 0);
    assert_eq!(p.select_source(&old, range), Err(Rejection::Stale));
    p.select_source(&current, range).expect("backwards");
    assert_eq!(input(&p).selection, range);
    assert_eq!(p.replace_source(&current, "x"), Err(Rejection::Stale));
    let selected = input(&p);
    p.replace_source(&selected, "ø").expect("replace");
    assert_eq!(p.replace_source(&selected, "x"), Err(Rejection::Stale));
    assert_eq!(
        p.select_source(&input(&p), selection(1, 1)),
        Err(Rejection::InvalidRange)
    );
    p.replace_source(&input(&p), "!")
        .expect("type without repaint");
    assert_eq!(input(&p).text, format!("ø!{}", &SAMPLE[2..]));
    assert_eq!(input(&p).selection, selection(3, 3));
    let typed = input(&p);
    undo(&mut p);
    assert_eq!(p.select_source(&typed, range), Err(Rejection::Stale));
    assert_eq!(input(&p).selection, selection(2, 2));
    undo(&mut p);
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn source_only_projection_preserves_status_and_history_during_preedit() {
    let mut p = Presenter::untitled();
    let committed = "e\u{301}🌱\r\n";
    p.replace_source(&input(&p), committed).expect("edit");
    let before = p.present();
    let Content::Source {
        status,
        redo: control,
    } = before.content
    else {
        panic!("expected source");
    };
    assert_eq!(status, None);
    assert_eq!(before.notice, Some("No recovery"));
    assert!(before.modes.is_empty());
    assert!(before.undo.activation.is_some());
    assert!(control.activation.is_none());

    p.mark_source(&input(&p), None, "日本", None)
        .expect("preedit");
    let during = p.present();
    assert!(matches!(
        during.content,
        Content::Source { status: None, .. }
    ));
    assert!(!during.status_is_refusal);
    assert!(during.undo.activation.is_none());
    let marked = input(&p);
    assert_eq!(marked.text, format!("{committed}日本"));
    assert_eq!(
        marked.marked,
        Some(committed.len()..committed.len() + "日本".len())
    );

    p.cancel_source(&marked).expect("cancel preedit");
    assert_eq!(input(&p).text, committed);
    assert!(input(&p).marked.is_none());
    undo(&mut p);
    assert!(input(&p).text.is_empty());
    redo(&mut p);
    assert_eq!(input(&p).text, committed);
}

#[test]
fn size_warning_appears_near_the_limit_and_yields_to_a_refusal() {
    use pell_actions::EDITABLE_LIMIT;

    let status = |p: &Presenter| {
        let Content::Source { status, .. } = p.present().content else {
            panic!("expected source");
        };
        status
    };
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), &"a".repeat(EDITABLE_LIMIT - 8193))
        .expect("below the warning");
    assert_eq!(status(&p), None);
    assert!(!p.present().near_limit);

    p.replace_source(&input(&p), "a")
        .expect("reach the warning");
    assert_eq!(status(&p), Some("Near 131,072 byte limit"));
    assert!(p.present().near_limit);
    assert!(!p.present().status_is_refusal);

    p.replace_source(&input(&p), &"b".repeat(8192))
        .expect("exact limit");
    assert_eq!(p.replace_source(&input(&p), "c"), Err(Rejection::TooLarge));
    assert_eq!(
        status(&p),
        Some("This edit would exceed 131,072 UTF-8 bytes.")
    );
    assert!(p.present().status_is_refusal);
    undo(&mut p);
    undo(&mut p);
    assert_eq!(status(&p), None);
    assert!(!p.present().near_limit);
}

#[test]
fn only_fixture_checkbox_changes_allow_note() {
    let mut p = source();
    let checked = SAMPLE.replace("[ ]", "[x]");
    p.select_source(&input(&p), selection(0, SAMPLE.len()))
        .expect("select all");
    p.replace_source(&input(&p), &checked).expect("check all");
    mode(&mut p, 0);
    let Content::Note { lines, .. } = p.present().content else {
        panic!("expected note");
    };
    for line in lines {
        if let Line::Task(task) = line {
            assert!(matches!(task.state, State::Checked(true)));
        }
    }
    mode(&mut p, 1);
    p.replace_source(&input(&p), " ").expect("trailing space");
    assert!(p.present().modes[0].activation.is_none());
    undo(&mut p);
    assert!(p.present().modes[0].activation.is_some());
}

#[test]
fn size_refusal_preserves_selection_and_redo() {
    let mut p = source();
    assert!(!p.present().status_is_refusal);
    let notice = p.present().notice;
    assert_eq!(notice, Some("Changes stay in memory"));
    let limit = SAMPLE.len() * 2;
    let full = "a".repeat(limit);
    p.select_source(&input(&p), selection(SAMPLE.len(), 0))
        .expect("select all");
    p.replace_source(&input(&p), &full).expect("exact limit");
    p.select_source(&input(&p), selection(limit, limit - 1))
        .expect("last byte");
    p.replace_source(&input(&p), "b").expect("same size");
    undo(&mut p);
    p.select_source(&input(&p), selection(limit, limit - 1))
        .expect("last byte");
    let before = input(&p);
    assert_eq!(p.replace_source(&before, "ø"), Err(Rejection::TooLarge));
    assert_eq!(input(&p).text, full);
    assert_eq!(input(&p).selection, before.selection);
    let Content::Source { status, .. } = p.present().content else {
        panic!("expected source");
    };
    assert!(status.expect("refusal").contains("size limit"));
    assert!(p.present().status_is_refusal);
    assert_eq!(p.present().notice, notice);
    redo(&mut p);
    assert!(!p.present().status_is_refusal);
    assert!(input(&p).text.ends_with('b'));
    undo(&mut p);
    undo(&mut p);
    assert_eq!(input(&p).text, SAMPLE);
}

fn first_toggle(p: &Presenter) -> Intent {
    let Content::Note { lines, .. } = p.present().content else {
        panic!("expected note");
    };
    lines
        .into_iter()
        .find_map(|line| match line {
            Line::Task(control) => control.activation,
            _ => None,
        })
        .expect("toggle")
}

#[test]
fn unicode_prefix_invalidates_task_and_blocks_note_until_undo() {
    let mut p = Presenter::sample(Session::new(SAMPLE.into()));
    let stale = first_toggle(&p);
    let note = p.present().modes[0].activation.expect("note");
    mode(&mut p, 1);
    p.replace_source(&input(&p), "🌱").expect("prefix");
    p.activate(stale);
    assert_eq!(input(&p).text, format!("🌱{SAMPLE}"));
    assert!(p.present().modes[0].activation.is_none());
    p.activate(note);
    assert_eq!(input(&p).text, format!("🌱{SAMPLE}"));

    undo(&mut p);
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
    mode(&mut p, 0);
    p.activate(first_toggle(&p));
    mode(&mut p, 1);
    assert_eq!(input(&p).text, SAMPLE.replacen("[ ]", "[x]", 1));
}

#[test]
fn note_and_source_share_toggle_history_and_recheck_compatibility() {
    let mut p = source();
    let note = p.present().modes[0].activation.expect("note");
    let marker = SAMPLE.find("[ ]").expect("marker") + 1;
    let range = selection(marker + 1, marker);
    p.select_source(&input(&p), range).expect("marker");
    let queued = input(&p);
    p.activate(note);
    p.activate(first_toggle(&p));
    mode(&mut p, 1);
    assert_eq!(input(&p).selection, range);
    assert_eq!(p.replace_source(&queued, "x"), Err(Rejection::Stale));
    let checked = SAMPLE.replacen("[ ]", "[x]", 1);
    assert_eq!(input(&p).text, checked);
    p.replace_source(&input(&p), "X")
        .expect("unsupported marker");
    p.activate(note);
    let view = p.present();
    assert!(view.modes[0].activation.is_none());
    assert!(matches!(view.modes[1].state, State::Selected(true)));
    let Content::Source { status, .. } = view.content else {
        panic!("expected source");
    };
    assert!(status.expect("Note disclosure").contains("Note"));
    undo(&mut p);
    assert_eq!(input(&p).text, checked);
    mode(&mut p, 0);
    redo(&mut p);
    assert_eq!(input(&p).text, SAMPLE.replacen("[ ]", "[X]", 1));
    undo(&mut p);
    undo(&mut p);
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
    redo(&mut p);
    assert_eq!(input(&p).text, checked);
    p.replace_source(&input(&p), "!").expect("after redo");
    assert!(p.present().modes[0].activation.is_none());
}
