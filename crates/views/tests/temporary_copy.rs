use pell_actions::{EDITABLE_LIMIT, Session};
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
    status.expect("a temporary copy always states its status")
}

#[test]
fn document_details_leave_a_copy_and_its_disclosure_unchanged() {
    let editor = copy("one two");
    let before = status(&editor);
    let groups = editor.document_facts().expect("editable copy");
    let labels: Vec<_> = groups.iter().map(|group| group.label).collect();
    assert_eq!(labels, ["Document", "File"]);
    assert_eq!(status(&editor), before);
    assert_eq!(input(&editor).text, "one two");
    assert!(editor.present().undo.activation.is_none());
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
    let exact = "a".repeat(EDITABLE_LIMIT - BOM.len() - "é".len());
    let over = format!("{exact}x");
    let before = input(&editor);
    assert_eq!(
        editor.mark_source(&before, None, &over, None),
        Err(Rejection::TooLarge)
    );
    assert_eq!(input(&editor).text, "é");
    assert!(input(&editor).marked.is_none());
    assert!(status(&editor).contains("131,072"));
    editor
        .mark_source(&before, None, &exact, None)
        .expect("exact preedit");
    assert_eq!(input(&editor).text.len() + BOM.len(), EDITABLE_LIMIT);
    assert!(editor.request_close().is_none());
    editor.unmark_source(&input(&editor)).expect("commit");
    let full = input(&editor);
    assert_eq!(
        editor.insert_source(&full, None, "x"),
        Err(Rejection::TooLarge)
    );
    assert!(status(&editor).contains("131,072"));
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
fn unavailable_clipboard_keeps_selection() {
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
            {
                let request = editor
                    .begin_clipboard(&selected, command)
                    .expect("start")
                    .expect("exchange");
                editor.finish_clipboard(
                    request,
                    pell_views::presentation::ClipboardReply::Unavailable,
                )
            }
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

#[test]
fn paste_budget_counts_the_bom_and_credit_for_replaced_text() {
    let (mut i, action) = offer(BOM, "🌱");
    let mut p = i.promote(action).expect("copy");
    let request = p
        .begin_clipboard(&input(&p), ClipboardCommand::Paste)
        .expect("start")
        .expect("read");
    let body_limit = EDITABLE_LIMIT - BOM.len();
    assert_eq!(request.byte_limit(), body_limit - "🌱".len());
    assert_eq!(
        p.finish_clipboard(
            request,
            pell_views::presentation::ClipboardReply::Read("x".repeat(body_limit - "🌱".len() + 1))
        ),
        Err(pell_views::presentation::CommandError::Rejected(
            Rejection::TooLarge
        ))
    );
    assert_eq!(input(&p).text, "🌱");
    p.source_command(&input(&p), SourceCommand::SelectAll)
        .expect("select");
    let request = p
        .begin_clipboard(&input(&p), ClipboardCommand::Paste)
        .expect("start")
        .expect("read");
    assert_eq!(request.byte_limit(), body_limit);
    p.finish_clipboard(
        request,
        pell_views::presentation::ClipboardReply::Read("x".repeat(body_limit)),
    )
    .expect("fits");
    assert_eq!(p.draft().expect("draft").text().len(), EDITABLE_LIMIT);
}
