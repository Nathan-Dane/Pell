use pell_actions::Session;
use pell_views::{
    SAMPLE,
    presentation::{
        ClipboardCommand,
        ClipboardCommand::{Copy, Cut, Paste},
        ClipboardReply, CommandError, Content, Direction, Presenter, Rejection,
        SourceCommand::{Move, SelectAll, Undo},
        SourceInput,
    },
};

fn source() -> Presenter {
    let mut p = Presenter::sample(Session::new(SAMPLE.into()));
    p.activate(p.present().modes[1].activation.expect("Source"));
    p
}

fn input(p: &Presenter) -> SourceInput {
    p.source_input().expect("active source")
}

fn status(p: &Presenter) -> &'static str {
    let Content::Source { status, .. } = p.present().content else {
        panic!("expected Source");
    };
    status.unwrap_or_default()
}

enum ClipboardEffect<'a> {
    WriteAndRead(&'a str),
    Read,
}

fn exchange(
    input: &SourceInput,
    p: &mut Presenter,
    command: ClipboardCommand,
    perform: impl FnOnce(ClipboardEffect<'_>) -> Option<String>,
) -> Result<(), CommandError> {
    let Some(request) = p.begin_clipboard(input, command)? else {
        return Ok(());
    };
    let reply = match request.write() {
        Some(text) => perform(ClipboardEffect::WriteAndRead(text)).map(ClipboardReply::Written),
        None => perform(ClipboardEffect::Read).map(ClipboardReply::Read),
    };
    p.finish_clipboard(request, reply.unwrap_or(ClipboardReply::Failed))
}

fn confirm(effect: ClipboardEffect<'_>) -> Option<String> {
    let ClipboardEffect::WriteAndRead(text) = effect else {
        panic!("expected a write");
    };
    Some(text.to_owned())
}

#[test]
fn unsupported_paste_preserves_reversed_selection_and_redo() {
    let mut p = source();
    p.replace_source(&input(&p), "x").expect("edit");
    p.source_command(&input(&p), Undo).expect("undo");
    p.source_command(&input(&p), Move(Direction::Next, false))
        .expect("right");
    p.source_command(&input(&p), Move(Direction::Previous, true))
        .expect("reverse");
    let before = input(&p);
    assert_eq!(before.selection.head.byte, 0);
    assert_eq!(before.selection.anchor.byte, 1);
    for text in ["before\u{7}after", "a\u{b}b", "a\0b", "a\u{85}b"] {
        assert!(exchange(&before, &mut p, Paste, |_| Some(text.into())).is_err());
        assert!(status(&p).contains("unsupported control character"));
        assert_eq!(input(&p).selection, before.selection);
        assert_eq!(input(&p).text, SAMPLE);
        assert!(p.present().undo.activation.is_none());
        assert!(
            matches!(p.present().content, Content::Source { redo, .. } if redo.activation.is_some())
        );
    }
    exchange(&before, &mut p, Paste, |_| Some("\t\r\n\r\n".into())).expect("valid paste");
    assert_eq!(input(&p).text, format!("\t\r\n\r\n{}", &SAMPLE[1..]));
    assert!(!p.present().status_is_refusal);
}

#[test]
fn copy_and_cut_require_a_selection_and_exact_confirmation() {
    for command in [Copy, Cut] {
        let mut p = source();
        exchange(&input(&p), &mut p, command, |_| panic!("empty selection")).expect("no effect");
        p.source_command(&input(&p), SelectAll).expect("select all");
        let all = input(&p);
        assert_eq!(all.selected(), 0..SAMPLE.len());
        let initial = status(&p);
        for result in [
            None,
            Some(String::new()),
            Some(SAMPLE.trim_end().to_owned() + "!"),
        ] {
            assert!(
                exchange(&all, &mut p, command, |effect| {
                    assert_eq!(confirm(effect).as_deref(), Some(SAMPLE));
                    result
                })
                .is_err()
            );
            assert_ne!(status(&p), initial);
            assert_eq!(input(&p).selection, all.selection);
            assert_eq!(input(&p).text, SAMPLE);
            assert!(p.present().undo.activation.is_none());
        }
        exchange(&all, &mut p, Copy, confirm).expect("confirmed copy");
        assert_eq!(status(&p), initial);
        assert_eq!(input(&p).selection, all.selection);
        assert!(p.present().undo.activation.is_none());
    }
}

#[test]
fn reversed_unicode_cut_uses_the_live_selection_and_shared_history() {
    let mut p = source();
    let value = "🌱e\u{301}";
    p.replace_source(&input(&p), value).expect("insert");
    for _ in 0..2 {
        p.source_command(&input(&p), Move(Direction::Previous, true))
            .expect("extend backwards");
    }
    let mut projected = input(&p);
    assert_eq!(projected.selection.head.byte, 0);
    projected.text.clear();
    projected.selection.anchor.byte = 0;
    exchange(&projected, &mut p, Cut, |effect| {
        let copied = confirm(effect);
        assert_eq!(copied.as_deref(), Some(value));
        copied
    })
    .expect("confirmed cut");
    assert_eq!(input(&p).text, SAMPLE);
    p.activate(p.present().undo.activation.expect("toolbar undo"));
    assert_eq!(input(&p).text, format!("{value}{SAMPLE}"));
}

#[test]
fn paste_rejects_bad_data_and_replaces_once_within_the_byte_budget() {
    let mut p = source();
    p.source_command(&input(&p), Move(Direction::Next, true))
        .expect("select");
    let before = input(&p);
    let initial = status(&p);
    for text in [
        None,
        Some(String::new()),
        Some("a\0b".into()),
        Some("a\u{fffd}b".into()),
        Some("x".repeat(SAMPLE.len() + 2)),
        Some("🌱".repeat(SAMPLE.len())),
    ] {
        assert!(
            exchange(&before, &mut p, Paste, |effect| {
                assert!(matches!(effect, ClipboardEffect::Read));
                text
            })
            .is_err()
        );
        assert_ne!(status(&p), initial);
        assert_eq!(input(&p).selection, before.selection);
        assert_eq!(input(&p).text, SAMPLE);
        assert!(p.present().undo.activation.is_none());
    }
    let value = " 🌱\r\n";
    exchange(&before, &mut p, Paste, |_| Some(value.into())).expect("paste");
    assert_eq!(input(&p).text, format!("{value}{}", &SAMPLE[1..]));
    p.source_command(&input(&p), Undo).expect("keyboard undo");
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn clipboard_refuses_a_split_accent_before_any_exchange() {
    let mut p = source();
    p.source_command(&input(&p), SelectAll).expect("select all");
    exchange(&input(&p), &mut p, Paste, |_| Some("\u{301}".into())).expect("paste combining mark");
    p.source_command(&input(&p), Move(Direction::Previous, false))
        .expect("move before mark");
    p.replace_source(&input(&p), "e").expect("join accent");
    let caret = input(&p);
    assert_eq!(caret.selected(), 1..1);
    assert_eq!(
        exchange(&caret, &mut p, Paste, |_| panic!("read at split caret")),
        Err(CommandError::PartialGrapheme)
    );
    p.source_command(&caret, Move(Direction::Previous, true))
        .expect("select only the base");
    let partial = input(&p);
    assert_eq!(partial.selected(), 0..1);
    for command in [Copy, Cut, Paste] {
        assert_eq!(
            exchange(&partial, &mut p, command, |_| panic!("clipboard exchange")),
            Err(CommandError::PartialGrapheme)
        );
        assert_eq!(input(&p).selection, partial.selection);
        assert_eq!(input(&p).text, "e\u{301}");
    }
    p.source_command(&partial, Undo).expect("undo joining edit");
    assert_eq!(input(&p).text, "\u{301}");
    p.source_command(&input(&p), Undo).expect("undo paste");
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn pasting_indentation_and_line_breaks_preserves_every_byte() {
    let mut p = source();
    p.source_command(&input(&p), SelectAll).expect("select all");
    let whitespace = "  \t\n";
    exchange(&input(&p), &mut p, Paste, |_| Some(whitespace.into())).expect("paste whitespace");
    assert_eq!(input(&p).text, whitespace);
    p.source_command(&input(&p), Undo).expect("one undo");
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn retired_targets_and_compositions_never_reach_the_clipboard() {
    let mut p = source();
    p.source_command(&input(&p), SelectAll).expect("select");
    let retired = input(&p);
    p.cancel_source(&retired).expect("blur");
    for command in [Copy, Cut, Paste] {
        assert_eq!(
            exchange(&retired, &mut p, command, |_| panic!("stale")),
            Err(CommandError::Rejected(Rejection::Stale))
        );
    }
    p.mark_source(&input(&p), None, "あ", None).expect("mark");
    let mut marked = input(&p);
    marked.marked = None;
    for command in [Copy, Cut, Paste] {
        assert_eq!(
            exchange(&marked, &mut p, command, |_| panic!("composing")),
            Err(CommandError::Composing)
        );
    }
    assert_eq!(
        p.source_command(&marked, SelectAll),
        Err(CommandError::Composing)
    );
    assert_eq!(input(&p).text, "あ");
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn copy_joins_only_the_selected_chunks() {
    let mut p = Presenter::untitled();
    let selected = "🌱e\u{301}\r\n".repeat(1024);
    p.replace_source(&input(&p), &format!("a{selected}b"))
        .expect("seed");
    let mut selection = input(&p).selection;
    selection.anchor.byte = 1;
    selection.head.byte = 1 + selected.len();
    p.select_source(&input(&p), selection)
        .expect("select middle");
    let request = p
        .begin_clipboard(&input(&p), Copy)
        .expect("copy")
        .expect("selection");
    assert_eq!(request.write(), Some(selected.as_str()));
}

#[test]
fn paste_uses_the_live_budget_and_expires_when_selection_direction_changes() {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), "a🌱").expect("seed");
    p.source_command(&input(&p), Move(Direction::Previous, true))
        .expect("select emoji backwards");
    let mut projected = input(&p);
    let mut forward = projected.selection;
    std::mem::swap(&mut forward.anchor, &mut forward.head);
    projected.text.clear();
    projected.selection.anchor = projected.selection.head;
    let request = p
        .begin_clipboard(&projected, Paste)
        .expect("paste")
        .expect("request");
    assert_eq!(request.write(), None);
    assert_eq!(request.byte_limit(), pell_actions::EDITABLE_LIMIT - 1);
    p.select_source(&projected, forward)
        .expect("reverse selection");
    assert_eq!(
        p.finish_clipboard(request, ClipboardReply::Read("x".into())),
        Err(CommandError::Rejected(Rejection::Stale))
    );
    assert_eq!(input(&p).selection, forward);
    assert_eq!(input(&p).text, "a🌱");
}

#[test]
fn compact_clipboard_capture_expires_on_blur_with_unchanged_text_and_selection() {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), "🌱").expect("seed");
    p.source_command(&input(&p), SelectAll).expect("select");
    let selection = p.source_capture().expect("source");
    let cut = p
        .begin_clipboard(&selection, Cut)
        .expect("cut")
        .expect("write");
    assert_eq!(cut.write(), Some("🌱"));
    p.cancel_source(&selection).expect("blur");
    let fresh = p.source_capture().expect("refocus");
    assert_eq!(fresh.selection(), selection.selection());
    assert_eq!(
        p.finish_clipboard(cut, ClipboardReply::Written("🌱".into())),
        Err(CommandError::Rejected(Rejection::Stale))
    );
    assert_eq!(input(&p).text, "🌱");
    let paste = p
        .begin_clipboard(&fresh, Paste)
        .expect("paste")
        .expect("read");
    p.finish_clipboard(paste, ClipboardReply::Read("a".into()))
        .expect("live paste");
    assert_eq!(input(&p).text, "a");
}

#[test]
fn failed_write_with_identical_old_text_and_late_cut_never_delete() {
    let mut p = Presenter::untitled();
    let value = "é\r\n🌱";
    p.insert_source(&input(&p), None, value).expect("insert");
    p.source_command(&input(&p), SelectAll).expect("select");
    let cut = |p: &mut Presenter| {
        p.begin_clipboard(&input(p), Cut)
            .expect("cut")
            .expect("selection")
    };
    let old = cut(&mut p);
    assert!(
        p.finish_clipboard(old, ClipboardReply::Read(value.into()))
            .is_err()
    );
    assert_eq!(input(&p).text, value);
    let stale = cut(&mut p);
    p.source_command(&input(&p), Move(Direction::Previous, false))
        .expect("collapse");
    p.source_command(&input(&p), SelectAll)
        .expect("select again");
    assert!(
        p.finish_clipboard(stale, ClipboardReply::Written(value.into()))
            .is_err()
    );
    assert_eq!(input(&p).text, value);
    let current = cut(&mut p);
    p.finish_clipboard(current, ClipboardReply::Written(value.into()))
        .expect("confirmed");
    assert!(input(&p).text.is_empty());
    p.source_command(&input(&p), Undo).expect("one undo");
    assert_eq!(input(&p).text, value);
}

#[test]
fn unavailable_nontext_busy_or_oversized_paste_preserves_the_original_and_redo() {
    let mut p = Presenter::untitled();
    p.insert_source(&input(&p), None, "A🌱B").expect("seed");
    p.insert_source(&input(&p), None, "!").expect("edit");
    p.source_command(&input(&p), Undo).expect("undo");
    p.source_command(&input(&p), SelectAll).expect("select");
    let original = input(&p);
    for failure in [
        ClipboardReply::Failed,
        ClipboardReply::Unavailable,
        ClipboardReply::Busy,
        ClipboardReply::TooLarge,
    ] {
        let request = p
            .begin_clipboard(&original, Paste)
            .expect("start")
            .expect("read");
        assert!(p.finish_clipboard(request, failure).is_err());
        assert_eq!(input(&p).selection, original.selection);
        assert_eq!(input(&p).text, original.text);
    }
    let request = p
        .begin_clipboard(&original, Paste)
        .expect("start")
        .expect("read");
    assert_eq!(
        p.finish_clipboard(request, ClipboardReply::Read("a\u{85}b".into())),
        Err(CommandError::Rejected(Rejection::RawControl))
    );
    assert!(p.present().status_is_refusal);
    assert_eq!(input(&p).selection, original.selection);
    assert_eq!(input(&p).text, original.text);
    p.source_command(&original, pell_views::presentation::SourceCommand::Redo)
        .expect("kept redo");
    assert_eq!(input(&p).text, "A🌱B!");
}
