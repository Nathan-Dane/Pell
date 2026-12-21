use pell_actions::Session;
use pell_views::{
    SAMPLE,
    operations::{Continuation, Decision, Transition},
    presentation::{
        Affinity, Anchor, CloseAnswer, CommandError, Content,
        Direction::{Next, Previous},
        Presenter,
        Rejection::{InvalidRange, RawControl, Stale, TooLarge},
        Selection, SourceCapture, SourceChange,
        SourceCommand::{Delete, Move, Newline, Redo, SelectAll, Undo},
        SourceInput,
        files::Opened,
        source_rows,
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

fn capture(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

#[test]
fn captures_distinguish_edits_selection_and_retired_targets() {
    let mut p = Presenter::untitled();
    let empty = capture(&p);
    p.insert_source(&empty, None, "🌱a").expect("seed");
    let typed = capture(&p);
    assert_eq!(typed.change_from(&empty), SourceChange::Text);
    let zoom = typed.viewport().zoom.larger();
    p.zoom_source(&typed, zoom).expect("zoom");
    let zoomed = capture(&p);
    assert_eq!(zoomed.viewport().zoom, zoom);
    assert_eq!(zoomed.change_from(&typed), SourceChange::Unchanged);
    assert_eq!(p.select_source_utf16(&typed, 1..2), Err(InvalidRange));
    assert_eq!(p.insert_source(&typed, None, "\0"), Err(RawControl));
    assert_eq!(capture(&p).change_from(&typed), SourceChange::Unchanged);
    p.select_source_utf16(&typed, 2..3).expect("select a");
    let selected = capture(&p);
    assert_eq!(selected.change_from(&typed), SourceChange::Selection);
    let mut backwards = selected.selection();
    std::mem::swap(&mut backwards.anchor, &mut backwards.head);
    p.select_source(&selected, backwards).expect("reverse");
    let reversed = capture(&p);
    assert_eq!(reversed.change_from(&selected), SourceChange::Selection);
    p.insert_source(&reversed, None, "a").expect("identical");
    let same = capture(&p);
    assert_eq!(same.change_from(&reversed), SourceChange::Unchanged);
    assert_eq!(p.insert_source(&reversed, None, "!"), Err(Stale));
    p.insert_source(&same, None, "b").expect("replace");
    let replaced = capture(&p);
    assert_eq!(replaced.change_from(&same), SourceChange::Text);
    assert_eq!(input(&p).text, "🌱b");

    assert_eq!(
        p.insert_source(&replaced, Some(1..1), "!"),
        Err(InvalidRange)
    );
    assert_eq!(capture(&p).change_from(&replaced), SourceChange::Unchanged);
    p.insert_source(&replaced, Some(2..2), "!")
        .expect("insert after emoji");
    assert_eq!(input(&p).text, "🌱!b");
}

#[test]
fn captures_keep_exact_mark_text_and_check_native_selection_inside_it() {
    let mut p = Presenter::untitled();
    p.insert_source(&capture(&p), None, "🌱ab").expect("seed");
    let original = capture(&p);
    p.mark_source(&original, Some(2..3), "🌱あ", None)
        .expect("start");
    let first = capture(&p);
    p.mark_source(&first, Some(2..5), "🌱い", None)
        .expect("update");
    let second = capture(&p);
    assert_eq!(second.selection(), first.selection());
    assert_eq!(second.change_from(&first), SourceChange::Text);
    assert_eq!(p.unmark_source(&first), Err(Stale));
    for range in [0..2, 3..4, 4..6] {
        assert_eq!(p.select_source_utf16(&second, range), Err(InvalidRange));
    }
    p.select_source_utf16(&second, 4..5).expect("select い");
    let selected = capture(&p);
    assert_eq!(selected.change_from(&second), SourceChange::Selection);
    assert_eq!(selected.selection(), input(&p).selection);
    assert_eq!(input(&p).selected(), 8..11);
    p.cancel_source(&selected).expect("cancel");
    let cancelled = capture(&p);
    assert_eq!(cancelled.change_from(&selected), SourceChange::Text);
    assert_eq!(cancelled.change_from(&original), SourceChange::Unchanged);
    assert_eq!(input(&p).text, "🌱ab");
}

#[test]
fn unsupported_controls_never_retarget_or_commit_a_replacement() {
    let mut p = source();
    p.source_command(&input(&p), Move(Next, false))
        .expect("right");
    p.source_command(&input(&p), Move(Previous, true))
        .expect("reverse");
    let before = input(&p);
    for value in ["a\u{b}b", "\0", "\u{7f}", "\u{85}"] {
        assert_eq!(p.insert_source(&before, Some(1..2), value), Err(RawControl));
        assert_eq!(
            p.mark_source(&before, Some(1..2), value, None),
            Err(RawControl)
        );
        assert!(p.present().status_is_refusal);
        assert_eq!(input(&p).selection, before.selection);
        assert_eq!(input(&p).text, SAMPLE);
        assert!(input(&p).marked.is_none());
    }
    p.mark_source(&before, Some(1..2), "x", None)
        .expect("preedit");
    let marked = input(&p);
    assert_eq!(p.insert_source(&marked, None, "y\u{b}z"), Err(RawControl));
    assert!(input(&p).marked.is_none());
    assert_eq!(input(&p).selection, before.selection);
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().status_is_refusal);
    assert!(p.present().undo.activation.is_none());
    assert!(p.request_close().is_none());
}

#[test]
fn logical_rows_keep_empty_lines_and_skip_break_interiors() {
    let rows = |text: &str| {
        source_rows(text)
            .map(|row| (row.start, row.end, row.next))
            .collect::<Vec<_>>()
    };
    assert_eq!(rows(""), [(0, 0, 0)]);
    assert_eq!(rows("\r"), [(0, 0, 1), (1, 1, 1)]);
    assert_eq!(rows("\r\n"), [(0, 0, 2), (2, 2, 2)]);
    let text = "🌱\r\nx\r\n\n";
    assert_eq!(rows(text), [(0, 4, 6), (6, 7, 9), (9, 9, 10), (10, 10, 10)]);
    let rows = source_rows(text).collect::<Vec<_>>();
    for (byte, index, column) in [(4, 0, 4), (5, 0, 4), (6, 1, 0), (10, 3, 0)] {
        assert_eq!(rows.partition_point(|row| row.precedes(byte)), index);
        assert_eq!(rows[index].column(byte), column);
    }
}

#[test]
fn mixed_endings_in_preedit_keep_native_offsets_and_commit_exactly() {
    let mut p = source();
    let text = "🌱\r\nx\ry\n";
    p.source_command(&input(&p), SelectAll)
        .expect("select sample");
    p.mark_source(&input(&p), None, text, Some(3..3))
        .expect("preedit");
    let mark = input(&p);
    assert_eq!(mark.marked, Some(0..10));
    assert_eq!(mark.selected(), 5..5);
    assert_eq!(mark.utf16_range(mark.selected()), Some(3..3));
    assert_eq!(mark.byte_range(2..4), Some(4..6));
    let lines = source_rows(&mark.text)
        .map(|row| &mark.text[row.start..row.end])
        .collect::<Vec<_>>();
    assert_eq!(lines, ["🌱", "x", "y", ""]);
    p.unmark_source(&mark).expect("commit");
    assert_eq!(input(&p).text.as_bytes(), text.as_bytes());
    p.source_command(&input(&p), Undo).expect("undo");
    assert_eq!(input(&p).text, SAMPLE);
}

#[test]
fn successive_input_and_commands_use_live_selection_and_one_history() {
    let mut p = source();
    let first = input(&p);
    p.insert_source(&first, None, "🌱").expect("emoji");
    assert_eq!(
        p.source_command(&first, Delete(Next)),
        Err(CommandError::Rejected(Stale))
    );
    p.insert_source(&input(&p), None, "e\u{301}")
        .expect("combining");
    p.source_command(&input(&p), Move(Previous, true))
        .expect("extend");
    let selected = input(&p);
    assert_eq!(selected.selected(), 4..7);
    assert_eq!(selected.selection.head.byte, 4);
    p.source_command(&selected, Delete(Next))
        .expect("delete selection");
    p.source_command(&input(&p), Delete(Previous))
        .expect("backspace");
    assert_eq!(input(&p).text, SAMPLE);
    p.activate(p.present().undo.activation.expect("toolbar undo"));
    assert_eq!(input(&p).text, format!("🌱{SAMPLE}"));
    p.source_command(&input(&p), Redo).expect("keyboard redo");
    p.source_command(&input(&p), Newline).expect("enter");
    assert_eq!(input(&p).text, format!("\n{SAMPLE}"));
    p.source_command(&input(&p), Undo).expect("keyboard undo");
    assert_eq!(input(&p).text, SAMPLE);
}

#[test]
fn empty_native_results_and_late_callbacks_never_replace_the_selection() {
    let mut p = source();
    p.source_command(&input(&p), Move(Next, true))
        .expect("select");
    let before = input(&p);
    p.insert_source(&before, None, "")
        .expect("empty IME result");
    assert_eq!(input(&p).selection, before.selection);
    assert_eq!(p.insert_source(&before, None, "!"), Err(Stale));
    p.mark_source(&input(&p), None, "a", None).expect("start");
    let first = input(&p);
    p.mark_source(&first, None, "ab", None).expect("update");
    let second = input(&p);
    assert_eq!(second.text, format!("ab{}", &SAMPLE[1..]));
    assert_eq!(p.cancel_source(&first), Err(Stale));
    assert_eq!(
        p.source_command(&second, Delete(Next)),
        Err(CommandError::Composing)
    );
    p.insert_source(&second, None, "").expect("cancel");
    assert_eq!(input(&p).text, SAMPLE);
    assert_eq!(input(&p).selection, before.selection);
    p.mark_source(&input(&p), None, "ab", None)
        .expect("restart");
    assert_eq!(p.insert_source(&second, None, "!"), Err(Stale));
    let live = input(&p);
    p.activate(p.present().modes[0].activation.expect("Note"));
    p.activate(p.present().modes[1].activation.expect("Source"));
    assert_eq!(p.mark_source(&live, None, "late", None), Err(Stale));
    assert!(input(&p).marked.is_none());
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn replacement_and_mark_selection_ignore_forged_display_offsets() {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), "🌱ab").expect("seed");
    let mut before = input(&p);
    before.text = "abcd".into();
    before.selection.head.byte = 0;
    before.marked = Some(1..2);
    assert_eq!(p.insert_source(&before, Some(1..2), "x"), Err(InvalidRange));
    assert_eq!(
        p.mark_source(&before, Some(0..1), "x", None),
        Err(InvalidRange)
    );
    p.mark_source(&before, Some(2..3), "🌱日", None)
        .expect("replace a");

    let mut marked = input(&p);
    let mut reversed = marked.selection;
    reversed.head.byte = 8;
    marked.text.clear();
    marked.marked = None;
    marked.selection.anchor.byte = 0;
    assert_eq!(
        p.mark_source(&marked, Some(2..3), "x", None),
        Err(InvalidRange)
    );
    p.select_source(&marked, reversed)
        .expect("select 日 backwards");
    let mut current = input(&p);
    assert_eq!(current.selection, reversed);
    assert_eq!(current.text, "🌱🌱日b");
    current.text.clear();
    current.marked = Some(0..1);
    p.insert_source(&current, Some(2..5), "愛")
        .expect("replace whole mark");
    assert_eq!(input(&p).text, "🌱愛b");
}

#[test]
fn mark_relative_utf16_is_exact_and_commit_is_one_edit() {
    let mut p = source();
    p.mark_source(&input(&p), Some(2..3), "あ", None)
        .expect("start");
    let first = input(&p);
    p.mark_source(&first, Some(2..3), "🌱い", Some(2..3))
        .expect("update");
    let mark = input(&p);
    assert_eq!(mark.marked, Some(2..9));
    assert_eq!(mark.selected(), 6..9);
    assert_eq!(mark.utf16_range(mark.selected()), Some(4..5));
    assert_eq!(mark.byte_range(2..4), Some(2..6));
    assert_eq!(mark.byte_range(3..4), None);
    assert_eq!(mark.byte_range(0..usize::MAX), None);
    assert_eq!(
        p.mark_source(&mark, None, "🌱", Some(1..1)),
        Err(InvalidRange)
    );
    assert_eq!(
        p.mark_source(&mark, None, "x", Some(2..2)),
        Err(InvalidRange)
    );
    assert_eq!(
        p.mark_source(&mark, Some(2..3), "x", None),
        Err(InvalidRange)
    );
    assert_eq!(
        p.mark_source(&mark, Some(2..4), "x", None),
        Err(InvalidRange)
    );
    let mut invalid = mark.selection;
    invalid.head.byte = 3;
    assert_eq!(p.select_source(&mark, invalid), Err(InvalidRange));
    let large = "x".repeat(SAMPLE.len() + 2);
    assert_eq!(p.mark_source(&mark, None, &large, None), Err(TooLarge));
    assert_eq!(input(&p).text, mark.text);
    assert!(p.present().undo.activation.is_none());
    let mut reversed = mark.selection;
    std::mem::swap(&mut reversed.anchor, &mut reversed.head);
    p.select_source(&mark, reversed)
        .expect("select inside mark");
    let selected = input(&p);
    assert_eq!(selected.selection, reversed);
    assert_eq!(p.insert_source(&mark, None, "愛"), Err(Stale));
    p.insert_source(&selected, Some(2..5), "愛")
        .expect("commit");
    assert_eq!(p.insert_source(&selected, None, "愛"), Err(Stale));
    assert_eq!(input(&p).text, format!("# 愛{}", &SAMPLE[3..]));
    assert!(p.present().modes[0].activation.is_none());
    p.source_command(&input(&p), Undo).expect("undo");
    assert_eq!(input(&p).text, SAMPLE);
    assert!(p.present().undo.activation.is_none());
}

#[test]
fn refocus_cannot_finalize_an_old_mark_or_drop_consecutive_input() {
    let mut p = source();
    p.mark_source(&input(&p), Some(2..3), "あ", None)
        .expect("preedit");
    let retired = input(&p);
    p.cancel_source(&retired).expect("outside press");
    assert!(input(&p).marked.is_none());
    assert_eq!(p.unmark_source(&retired), Err(Stale));
    p.insert_source(&input(&p), None, "a").expect("first key");
    assert_eq!(p.insert_source(&retired, None, "あ"), Err(Stale));
    p.insert_source(&input(&p), None, "b").expect("second key");
    assert_eq!(input(&p).text, format!("ab{SAMPLE}"));
}

#[test]
fn identical_commit_and_blur_retire_handles_without_history() {
    let mut p = source();
    p.mark_source(&input(&p), Some(0..1), "#", None)
        .expect("mark");
    let mark = input(&p);
    p.insert_source(&mark, None, "#").expect("unchanged");
    assert_eq!(p.cancel_source(&mark), Err(Stale));
    let live = input(&p);
    p.cancel_source(&live).expect("blur");
    assert_eq!(p.insert_source(&live, None, "late"), Err(Stale));
    assert!(p.present().undo.activation.is_none());
}

fn directed_selection(offset: usize) -> Selection {
    Selection {
        anchor: Anchor {
            byte: offset + 6,
            affinity: Affinity::Before,
        },
        head: Anchor {
            byte: offset + 4,
            affinity: Affinity::After,
        },
    }
}

fn directed_source() -> (Presenter, Selection) {
    let mut p = source();
    let original = directed_selection(0);
    p.select_source(&input(&p), original)
        .expect("backwards selection");
    (p, original)
}

#[test]
fn pending_decisions_block_both_history_commands_until_cancel() {
    for next in [
        Continuation::Close,
        Continuation::New,
        Continuation::Open(Opened::Editable(Presenter::untitled())),
    ] {
        let mut p = Presenter::untitled();
        p.replace_source(&input(&p), "a🌱").expect("first edit");
        p.replace_source(&input(&p), "!").expect("second edit");
        p.source_command(&input(&p), Undo).expect("undo second");
        let Transition::Confirm(decision) = Decision::start(&mut p, next) else {
            panic!("dirty document must prompt");
        };
        let request = decision.request();
        let pending = input(&p);
        let draft = p.draft().expect("pending revision");
        for command in [Undo, Redo] {
            let view = p.present();
            assert!(view.undo.activation.is_none());
            assert!(
                matches!(view.content, Content::Source { redo, .. } if redo.activation.is_none())
            );
            assert_eq!(
                p.source_command(&pending, command),
                Err(CommandError::Rejected(Stale))
            );
            assert!(p.pending_close() == Some(request));
            assert!(p.accepts_draft(&draft));
            assert_eq!(input(&p).text, "a🌱");
            assert_eq!(input(&p).selection, pending.selection);
            assert!(!p.present().status_is_refusal);
        }
        assert!(matches!(
            decision.answer(&mut p, request, CloseAnswer::Cancel),
            Transition::Stay
        ));
        assert!(p.pending_close().is_none());
        let view = p.present();
        assert!(view.undo.activation.is_some());
        assert!(matches!(view.content, Content::Source { redo, .. } if redo.activation.is_some()));
        p.source_command(&pending, Redo).expect("same live input");
        assert_eq!(input(&p).text, "a🌱!");
        p.source_command(&input(&p), Undo).expect("fresh undo");
        assert_eq!(input(&p).text, "a🌱");
    }
}

#[test]
fn preedit_blocks_both_history_routes_without_consuming_redo() {
    let mut p = Presenter::untitled();
    p.replace_source(&input(&p), "a🌱").expect("first edit");
    p.replace_source(&input(&p), "!").expect("second edit");
    p.source_command(&input(&p), Undo).expect("undo second");
    let view = p.present();
    let Content::Source { redo, .. } = view.content else {
        panic!("source");
    };
    let undo = view.undo.activation.expect("undo first");
    let redo = redo.activation.expect("redo second");
    p.mark_source(&input(&p), Some(0..1), "日", None)
        .expect("mark");
    let pending = input(&p);
    let view = p.present();
    assert!(view.undo.activation.is_none());
    assert!(matches!(view.content, Content::Source { redo, .. } if redo.activation.is_none()));
    for (intent, command) in [(undo, Undo), (redo, Redo)] {
        assert!(!p.accepts_document_intent(intent));
        p.activate(intent);
        assert_eq!(
            p.source_command(&pending, command),
            Err(CommandError::Composing)
        );
        let current = input(&p);
        assert_eq!(current.text, "日🌱");
        assert_eq!(current.marked, pending.marked);
        assert_eq!(current.selection, pending.selection);
    }
    p.cancel_source(&pending).expect("same live mark");
    assert_eq!(input(&p).text, "a🌱");
    assert_eq!(input(&p).selected(), 5..5);
    p.source_command(&input(&p), Redo).expect("preserved redo");
    assert_eq!(input(&p).text, "a🌱!");
}

#[test]
fn temporary_replacement_ranges_never_redirect_the_next_key() {
    for action in ["cancel", "empty", "identical", "direct", "exit"] {
        let (mut p, original) = directed_source();
        if action == "direct" {
            p.insert_source(&input(&p), Some(0..1), "#")
                .expect("identical direct result");
        } else {
            p.mark_source(&input(&p), Some(0..1), "x", None)
                .expect("start");
            p.mark_source(&input(&p), None, "xy", None).expect("update");
            let mark = input(&p);
            match action {
                "cancel" => p.cancel_source(&mark).expect("blur"),
                "empty" => p.insert_source(&mark, None, "").expect("empty result"),
                "identical" => p.insert_source(&mark, None, "#").expect("identical commit"),
                "exit" => {
                    p.activate(p.present().modes[0].activation.expect("Note"));
                    p.activate(p.present().modes[1].activation.expect("Source"));
                }
                _ => unreachable!(),
            }
            assert_eq!(p.unmark_source(&mark), Err(Stale));
        }
        assert_eq!(input(&p).selection, original, "{action}");
        assert!(p.present().undo.activation.is_none());
        p.insert_source(&input(&p), None, "!").expect("next key");
        assert_eq!(input(&p).text, format!("{}!{}", &SAMPLE[..4], &SAMPLE[6..]));
    }
}

#[test]
fn refused_terminal_result_retires_mark_before_unmark() {
    let large = "x".repeat(SAMPLE.len() + 2);
    for (range, value, error) in [
        (None, large.as_str(), TooLarge),
        (Some(0..1), "x", InvalidRange),
        (Some(0..1), "", InvalidRange),
        (Some(0..2), "x", InvalidRange),
    ] {
        let (mut p, original) = directed_source();
        p.mark_source(&input(&p), Some(0..1), "🌱x", None)
            .expect("mark");
        let mark = input(&p);
        assert_eq!(p.insert_source(&mark, range, value), Err(error));
        assert_eq!(p.unmark_source(&mark), Err(Stale));
        p.unmark_source(&input(&p)).expect("late unmark");
        assert!(input(&p).marked.is_none());
        assert_eq!(input(&p).selection, original);
        assert_eq!(input(&p).text, SAMPLE);
        assert!(p.present().undo.activation.is_none());
        p.source_command(&input(&p), Move(Next, false))
            .expect("no stuck mark");
    }
}

#[test]
fn unmark_accepts_authoritative_preedit_once() {
    for explicit in [false, true] {
        let mut p = source();
        p.mark_source(&input(&p), None, "a", None).expect("start");
        p.mark_source(&input(&p), None, "🌱", None).expect("update");
        let mut projected = input(&p);
        projected.text.clear();
        projected.marked = None;
        if explicit {
            p.insert_source(&projected, None, "愛")
                .expect("explicit result");
        } else {
            p.unmark_source(&projected).expect("unmark");
        }
        assert_eq!(p.unmark_source(&projected), Err(Stale));
        p.unmark_source(&input(&p)).expect("repeat");
        let value = if explicit { "愛" } else { "🌱" };
        assert_eq!(input(&p).text, format!("{value}{SAMPLE}"));
        p.source_command(&input(&p), Undo).expect("one undo");
        assert_eq!(input(&p).text, SAMPLE);
        assert!(p.present().undo.activation.is_none());
    }
}

#[test]
fn line_and_document_edges_preserve_direction_breaks_and_history() {
    use pell_views::presentation::SourceCommand::{DocumentEdge, LineEdge};
    let mut p = Presenter::untitled();
    let text = "ø\r\n🌱e\u{301}\r\n";
    p.insert_source(&input(&p), None, text).expect("type");
    let last = input(&p);
    p.source_command(&last, LineEdge(Previous, false))
        .expect("empty last line");
    assert_eq!(input(&p).selected(), 13..13);
    p.source_command(&input(&p), Move(Previous, false))
        .expect("before CRLF");
    p.source_command(&input(&p), LineEdge(Previous, true))
        .expect("shift home");
    let reversed = input(&p);
    assert_eq!(
        (reversed.selection.anchor.byte, reversed.selection.head.byte),
        (11, 4)
    );
    p.source_command(&reversed, LineEdge(Next, true))
        .expect("shift end");
    assert_eq!(input(&p).selected(), 11..11);
    p.source_command(&input(&p), DocumentEdge(Previous, false))
        .expect("top");
    assert!(p.source_command(&reversed, LineEdge(Next, false)).is_err());
    p.source_command(&input(&p), DocumentEdge(Next, true))
        .expect("select to end");
    assert_eq!(input(&p).selected(), 0..13);
    p.source_command(&input(&p), Undo).expect("one undo");
    assert!(input(&p).text.is_empty());
}
