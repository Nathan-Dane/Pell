use super::*;
use crate::presentation::SourceCommand;

const LIMITS: OutlineLimits = OutlineLimits {
    max_headings: 2,
    max_label_bytes: 8,
};

#[test]
fn split_prefixes_labels_and_crlf_match_borrowed_headings() {
    let text = "🦀\r\n###### \tØ 星 \r\n####### no\n # no\n#\tno\n#  \n# end";
    let last = text.find("# end").expect("last");
    assert_eq!(
        headings(text).collect::<Vec<_>>(),
        [(6, "Ø 星"), (last, "end")]
    );
    for split in text.char_indices().map(|(byte, _)| byte) {
        let chunks = [&text[..split], &text[split..]];
        let (rows, omitted) = scan(chunks.into_iter(), LIMITS, || false).expect("complete");
        assert!(!omitted);
        assert_eq!(
            rows,
            [
                Heading {
                    byte: 6,
                    depth: 6,
                    label: "Ø 星".into(),
                    truncated: false,
                },
                Heading {
                    byte: last,
                    depth: 1,
                    label: "end".into(),
                    truncated: false,
                },
            ]
        );
    }
}

#[test]
fn bounded_labels_distinguish_trailing_spaces_and_omitted_rows() {
    let padding = " ".repeat(100_000);
    let text = format!("# 1234567🦀x\n## {padding}abc{padding}\n# {padding}z");
    let (rows, omitted) = scan(std::iter::once(text.as_str()), LIMITS, || false).expect("scan");
    assert!(omitted);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].label, "1234567");
    assert!(rows[0].truncated);
    assert_eq!(rows[1].label, "abc");
    assert!(!rows[1].truncated);
}

#[test]
fn cancellation_inside_one_line_discards_earlier_results() {
    let text = format!("# first\n# {}", "a".repeat(100_000));
    let mut polls = 0;
    let result = scan(std::iter::once(text.as_str()), LIMITS, || {
        polls += 1;
        polls == 3
    });
    assert!(result.is_none());
}

fn source(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

const TEXT: &str = "Ø\r\n## second";

fn note() -> Presenter {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), TEXT).expect("insert");
    p
}

fn outline(p: &Presenter) -> Outline {
    p.outline_snapshot()
        .expect("capture")
        .scan(LIMITS, || false)
        .expect("read")
        .expect("complete")
}

#[test]
fn jump_requires_live_selection_and_preserves_history() -> Result<(), Rejection> {
    let mut p = note();
    let result = outline(&p);
    let old = source(&p);
    p.select_source_utf16(&old, 0..1)?;
    assert_eq!(result.jump(0, &mut p, &old), Err(Rejection::Stale));
    let current = source(&p);
    assert_eq!(
        result.jump(1, &mut p, &current),
        Err(Rejection::InvalidRange)
    );
    assert_eq!(source(&p).selected(), 0..2);
    p.checked_editor(&current)?.pane.message = Some(crate::en::CONFLICT);
    result.jump(0, &mut p, &current)?;
    assert!(p.present().status_is_refusal);
    assert_eq!(source(&p).selected(), 4..4);
    assert!(result.matches(&source(&p)));
    assert_eq!(p.source_input().expect("source").text, TEXT);
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert!(p.source_input().expect("source").text.is_empty());
    assert!(p.present().undo.activation.is_none());
    Ok(())
}

#[test]
fn late_scan_rejects_another_session_edits_and_undo() -> Result<(), Rejection> {
    let mut p = note();
    let snapshot = p.outline_snapshot()?;
    p.replace_source(&source(&p), "!")?;
    let result = std::thread::spawn(move || snapshot.scan(LIMITS, || false))
        .join()
        .expect("worker")?
        .expect("complete");
    assert_eq!(result.headings()[0].label, "second");
    let mut other = note();
    for presenter in [&mut other, &mut p] {
        let current = source(presenter);
        assert!(!result.matches(&current));
        assert_eq!(result.jump(0, presenter, &current), Err(Rejection::Stale));
    }
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(p.source_input().expect("source").text, TEXT);
    let current = source(&p);
    assert_eq!(result.jump(0, &mut p, &current), Err(Rejection::Stale));
    Ok(())
}

#[test]
fn composition_never_enters_labels_or_receives_a_jump() -> Result<(), Rejection> {
    let mut p = note();
    p.mark_source(&source(&p), None, "\n# transient", None)?;
    let result = outline(&p);
    assert_eq!(result.headings().len(), 1);
    let marked = source(&p);
    assert_eq!(result.jump(0, &mut p, &marked), Err(Rejection::Stale));
    assert!(source(&p).is_marked());
    Ok(())
}

#[test]
fn returning_to_source_retires_the_previous_binding() {
    let mut p = Presenter::source_fixture();
    let result = outline(&p);
    for _ in 0..2 {
        let view = p.present().view_destination().expect("other view");
        p.activate(view.activation.expect("switch"));
    }
    let current = source(&p);
    assert_eq!(current.binding().snapshot(), result.binding.snapshot());
    assert_eq!(result.jump(0, &mut p, &current), Err(Rejection::Stale));
}
