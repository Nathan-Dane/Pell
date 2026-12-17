use pell_actions::Session;
use pell_views::{
    SAMPLE,
    presentation::{
        ClipboardCommand::{Copy, Cut, Paste},
        ClipboardEffect, CommandError, Content, Direction, Presenter, Rejection,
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
    status
}

fn confirm(effect: ClipboardEffect<'_>) -> Option<String> {
    let ClipboardEffect::WriteAndRead(text) = effect else {
        panic!("expected a write");
    };
    Some(text.to_owned())
}

#[test]
fn copy_and_cut_require_a_selection_and_exact_confirmation() {
    for command in [Copy, Cut] {
        let mut p = source();
        p.source_clipboard(&input(&p), command, |_| panic!("empty selection"))
            .expect("no effect");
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
                p.source_clipboard(&all, command, |effect| {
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
        p.source_clipboard(&all, Copy, confirm)
            .expect("confirmed copy");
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
    p.source_clipboard(&projected, Cut, |effect| {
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
            p.source_clipboard(&before, Paste, |effect| {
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
    p.source_clipboard(&before, Paste, |_| Some(value.into()))
        .expect("paste");
    assert_eq!(input(&p).text, format!("{value}{}", &SAMPLE[1..]));
    p.source_command(&input(&p), Undo).expect("keyboard undo");
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn clipboard_refuses_a_split_accent_before_any_exchange() {
    let mut p = source();
    p.source_command(&input(&p), SelectAll).expect("select all");
    p.source_clipboard(&input(&p), Paste, |_| Some("\u{301}".into()))
        .expect("paste combining mark");
    p.source_command(&input(&p), Move(Direction::Previous, false))
        .expect("move before mark");
    p.replace_source(&input(&p), "e").expect("join accent");
    let caret = input(&p);
    assert_eq!(caret.selected(), 1..1);
    assert_eq!(
        p.source_clipboard(&caret, Paste, |_| panic!("read at split caret")),
        Err(CommandError::PartialGrapheme)
    );
    p.source_command(&caret, Move(Direction::Previous, true))
        .expect("select only the base");
    let partial = input(&p);
    assert_eq!(partial.selected(), 0..1);
    for command in [Copy, Cut, Paste] {
        assert_eq!(
            p.source_clipboard(&partial, command, |_| panic!("clipboard exchange")),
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
    p.source_clipboard(&input(&p), Paste, |_| Some(whitespace.into()))
        .expect("paste whitespace");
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
            p.source_clipboard(&retired, command, |_| panic!("stale")),
            Err(CommandError::Rejected(Rejection::Stale))
        );
    }
    p.mark_source(&input(&p), None, "あ", None).expect("mark");
    let mut marked = input(&p);
    marked.marked = None;
    for command in [Copy, Cut, Paste] {
        assert_eq!(
            p.source_clipboard(&marked, command, |_| panic!("composing")),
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
