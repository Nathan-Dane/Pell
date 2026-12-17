use pell_actions::Session;
use pell_views::{
    SAMPLE,
    presentation::{
        ClipboardCommand, CloseAnswer, Content, Inspection, Intent, Presenter, Rejection,
        SourceCommand, SourceInput, SourcePage, SourceSpan,
    },
};

const BOM: &[u8] = "\u{feff}".as_bytes();

fn offer(prefix: &'static [u8], body: &'static str) -> (Inspection, Intent) {
    let mut inspection = Inspection::new(move |_| {
        let text = if prefix.is_empty() {
            body.to_owned()
        } else {
            format!("\u{feff}{body}")
        };
        Ok(SourcePage {
            offset: 0,
            more: false,
            spans: if text.is_empty() {
                vec![]
            } else {
                vec![SourceSpan::Text(text)]
            },
            editable: Some((prefix, body.into())),
        })
    });
    let response = inspection.take_read().expect("read").execute();
    assert!(inspection.deliver(response));
    let (control, _) = inspection.present().edit_copy.expect("offer");
    (inspection, control.activation.expect("edit"))
}

fn copy(body: &'static str) -> Presenter {
    let (mut inspection, intent) = offer(&[], body);
    inspection.promote(intent).expect("current ticket")
}

fn input(editor: &Presenter) -> SourceInput {
    editor.source_input().expect("source")
}

fn status(editor: &Presenter) -> &'static str {
    let view = editor.present();
    assert_eq!(view.notice, Some("Save As to keep a copy · No recovery"));
    let Content::Source { status, .. } = view.content else {
        panic!("source only")
    };
    status
}

#[test]
fn foreign_and_consumed_tickets_cannot_open_an_editor_or_switch_to_note() {
    let (_, stale) = offer(&[], SAMPLE);
    let (mut inspection, current) = offer(&[], SAMPLE);
    assert!(inspection.promote(stale).is_none());
    let mut editor = inspection.promote(current).expect("current");
    assert!(inspection.promote(current).is_none());
    assert!(inspection.present().edit_copy.is_none());
    let sample = Presenter::sample(Session::new(SAMPLE.into()));
    editor.activate(sample.present().modes[0].activation.expect("note"));
    assert!(editor.present().modes.is_empty());
    assert_eq!(input(&editor).text, SAMPLE);
}

#[test]
fn enter_uses_the_opening_break_and_history_restores_exact_bytes() {
    for (body, ending) in [
        ("a\rb\nc", "\r"),
        ("a\nb\rc", "\n"),
        ("", "\n"),
        ("a\r\nb\rc", "\r\n"),
    ] {
        let mut editor = copy(body);
        assert!(editor.is_editable());
        assert!(editor.request_close().is_none());
        let old = input(&editor);
        editor
            .source_command(&old, SourceCommand::Newline)
            .expect("enter");
        assert_eq!(editor.replace_source(&old, "late"), Err(Rejection::Stale));
        assert_eq!(input(&editor).text, format!("{ending}{body}"));
        let queued = input(&editor);
        let request = editor.request_close().expect("dirty");
        assert!(!editor.answer_close(&request, CloseAnswer::Cancel));
        assert_eq!(
            editor.replace_source(&queued, "late"),
            Err(Rejection::Stale)
        );
        editor.activate(editor.present().undo.activation.expect("undo"));
        assert_eq!(input(&editor).text, body);
        assert!(editor.request_close().is_none());
        editor
            .source_command(&input(&editor), SourceCommand::Redo)
            .expect("redo");
        let next = editor.request_close().expect("dirty again");
        assert!(!editor.answer_close(&request, CloseAnswer::Discard));
        assert!(editor.answer_close(&next, CloseAnswer::Discard));
    }
}

#[test]
fn bom_and_preedit_count_towards_the_limit_before_effect() {
    let (mut inspection, intent) = offer(BOM, "é");
    let mut editor = inspection.promote(intent).expect("editor");
    let exact = "a".repeat(8192 - BOM.len() - "é".len());
    let over = format!("{exact}x");
    let before = input(&editor);
    assert!(editor.mark_source(&before, None, &over, None).is_err());
    assert_eq!(input(&editor).text, "é");
    assert!(input(&editor).marked.is_none());
    assert!(status(&editor).contains("8,192"));
    editor
        .mark_source(&before, None, &exact, None)
        .expect("exact preedit");
    assert_eq!(input(&editor).text.len() + BOM.len(), 8192);
    assert!(editor.request_close().is_none());
    editor.unmark_source(&input(&editor)).expect("commit");
    let full = input(&editor);
    assert!(editor.insert_source(&full, None, "x").is_err());
    assert!(status(&editor).contains("8,192"));
    assert_eq!(input(&editor).text, full.text);
    editor
        .source_command(&full, SourceCommand::SelectAll)
        .expect("select");
    editor
        .replace_source(&input(&editor), "é")
        .expect("restore");
    assert!(editor.present().undo.activation.is_some());
    assert!(editor.request_close().is_none());
}

#[test]
fn clipboard_refusal_precedes_every_exchange_and_keeps_selection() {
    let mut editor = copy("A🌱");
    editor
        .source_command(&input(&editor), SourceCommand::SelectAll)
        .expect("select");
    let selected = input(&editor);
    assert_eq!(selected.selected(), 0.."A🌱".len());
    for command in [
        ClipboardCommand::Copy,
        ClipboardCommand::Cut,
        ClipboardCommand::Paste,
    ] {
        assert!(
            editor
                .source_clipboard(&selected, command, |_| panic!("clipboard accessed"))
                .is_err()
        );
        assert!(status(&editor).contains("Clipboard unavailable"));
        assert_eq!(input(&editor).selected(), selected.selected());
        assert_eq!(input(&editor).text, selected.text);
        assert!(editor.present().undo.activation.is_none());
    }
}

#[test]
fn saving_a_copy_includes_the_immutable_prefix_once() {
    let (mut i, action) = offer(BOM, "\u{feff}a\r\nb\rc\n🌱");
    let p = i.promote(action).expect("valid test fixture");
    assert_eq!(
        p.draft().expect("valid test fixture").text(),
        "\u{feff}\u{feff}a\r\nb\rc\n🌱"
    );
}
