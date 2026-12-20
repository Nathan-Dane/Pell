use pell_actions::Session;
use pell_views::{
    SAMPLE,
    presentation::{
        Presenter,
        Rejection::{InvalidRange, Stale, TooLarge},
        SourceCapture, SourceChange,
        SourceCommand::{Redo, Undo},
        SourceInput, SourceWindow,
    },
};
use std::ops::Range;

fn capture(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

fn seeded(text: &str) -> Presenter {
    let mut p = Presenter::untitled();
    p.insert_source(&capture(&p), None, text).expect("seed");
    p
}

fn compare(p: &Presenter, input: &SourceCapture, full: &SourceInput, range: Range<usize>) {
    let Some(bytes) = full.byte_range(range.clone()) else {
        assert_eq!(p.source_window(input, range, usize::MAX), Err(InvalidRange));
        return;
    };
    let units = |byte: usize| full.utf16_range(0..byte).expect("boundary").end;
    let expected = SourceWindow {
        text: full.text[bytes.clone()].to_owned(),
        byte_range: bytes.clone(),
        utf16_range: range.clone(),
        total_bytes: full.text.len(),
        total_utf16: units(full.text.len()),
        anchor_utf16: units(full.selection.anchor.byte),
        head_utf16: units(full.selection.head.byte),
        marked_utf16: full
            .marked
            .clone()
            .map(|r| full.utf16_range(r).expect("mark")),
    };
    let window = p
        .source_window(input, range.clone(), bytes.len())
        .expect("window");
    assert_eq!(window, expected);
    assert_eq!(
        p.source_utf16_offset(input, window.byte_range.start),
        Ok(range.start)
    );
    assert_eq!(
        p.source_utf16_offset(input, window.byte_range.end),
        Ok(range.end)
    );
    if !bytes.is_empty() {
        assert_eq!(
            p.source_window(input, range, bytes.len() - 1),
            Err(TooLarge)
        );
    }
}

fn compare_all(p: &Presenter) {
    let input = capture(p);
    let full = p.source_input().expect("projection");
    assert_eq!(input.label(), full.label);
    assert!(input.binding().same_binding(full.binding));
    assert_eq!(input.selection(), full.selection);
    assert_eq!(input.selected(), full.selected());
    assert_eq!(input.marked(), full.marked);
    for byte in (0..=full.text.len() + 1).chain([usize::MAX]) {
        let expected = full.utf16_range(0..byte).map(|r| r.end).ok_or(InvalidRange);
        assert_eq!(p.source_utf16_offset(&input, byte), expected, "byte {byte}");
    }
    let past = full.text.encode_utf16().count() + 1;
    for start in 0..=past {
        for end in 0..=past {
            compare(p, &input, &full, start..end);
        }
    }
    assert_eq!(p.source_window(&input, 0..usize::MAX, 0), Err(InvalidRange));
    assert_eq!(capture(p).change_from(&input), SourceChange::Unchanged);
    assert_eq!(capture(p).viewport(), input.viewport());
}

#[test]
fn capture_distinguishes_committed_reading_from_projected_mark_bytes() {
    let mut p = seeded("a\nbc");
    let start = capture(&p);
    p.select_source_utf16(&start, 2..3).expect("select");
    let selected = capture(&p);
    let reading = selected.selection().anchor;
    p.remember_source_row(&selected, reading)
        .expect("adopt row");
    p.mark_source(&selected, None, "\u{1f331}x", Some(0..2))
        .expect("mark");
    let marked = capture(&p);
    assert_eq!(marked.marked(), Some(2..7));
    assert_eq!(marked.selected(), 2..6);
    assert_eq!(p.remember_source_row(&marked, reading), Err(Stale));
    assert_eq!(capture(&p).viewport().reading, reading);
}

#[test]
fn frame_adoption_requires_the_original_target_and_viewport() {
    let mut p = seeded("a\nb");
    let initial = capture(&p);
    p.select_source_utf16(&initial, 2..2).expect("second row");
    let frame = capture(&p);
    let first = frame.viewport().reading;
    let second = frame.selection().head;
    assert_ne!(first, second);
    p.adopt_source_frame(&frame, first).expect("unchanged row");
    p.adopt_source_frame(&frame, second).expect("scroll");
    assert_eq!(p.adopt_source_frame(&frame, first), Err(Stale));
    assert_eq!(capture(&p).viewport().reading, second);

    let scrolled = capture(&p);
    p.zoom_source(&scrolled, scrolled.viewport().zoom.larger())
        .expect("zoom");
    assert_eq!(p.adopt_source_frame(&scrolled, second), Err(Stale));
    let zoomed = capture(&p);
    p.cancel_source(&zoomed).expect("retire target");
    assert_eq!(capture(&p).change_from(&zoomed), SourceChange::Unchanged);
    assert_eq!(p.adopt_source_frame(&zoomed, second), Err(Stale));
    let current = capture(&p);
    p.insert_source(&current, Some(3..3), "x").expect("append");
    assert_eq!(capture(&p).viewport().reading, second);
    assert_eq!(p.adopt_source_frame(&current, second), Err(Stale));
}

#[test]
fn only_live_marked_frames_can_adopt_geometry_without_moving_reading() {
    let mut p = seeded("a");
    let initial = capture(&p);
    p.mark_source(&initial, None, "x\ny", None).expect("mark");
    let marked = capture(&p);
    let mut projected = marked.selection().head;
    projected.byte = 3; // Second row starts inside the mark, beyond committed text.
    p.adopt_source_frame(&marked, projected)
        .expect("live preedit");
    assert_eq!(capture(&p).viewport(), marked.viewport());
    p.mark_source(&marked, None, "z\ny", None)
        .expect("replace mark");
    assert_eq!(p.adopt_source_frame(&marked, projected), Err(Stale));
    assert_eq!(capture(&p).viewport(), marked.viewport());
}

#[test]
fn exact_ranges_across_preedit_edges_match_full_projection() {
    compare_all(&Presenter::untitled());
    let mut p = seeded("🌱א\r\ne\u{301}🌊末");
    compare_all(&p);
    for (covered, value) in [
        (0..0, "🌊"),
        (2..7, "ñ"),
        (3..4, "い🌱\r\n"),
        (7..10, "x"),
        (10..10, "🌱א"),
        (0..10, "🌱"),
    ] {
        let all = 0..value.encode_utf16().count();
        p.mark_source(&capture(&p), Some(covered), value, Some(all))
            .expect("mark");
        let mut reversed = capture(&p).selection();
        std::mem::swap(&mut reversed.anchor, &mut reversed.head);
        p.select_source(&capture(&p), reversed)
            .expect("reverse mark selection");
        compare_all(&p);
        p.cancel_source(&capture(&p)).expect("cancel");
    }
    p.source_command(&capture(&p), Undo)
        .expect("only seed edited");
    compare_all(&p);
    let clean = p.present();
    assert!(!clean.identity.expect("untitled").modified);
    assert!(clean.undo.activation.is_none());
    assert!(!clean.status_is_refusal);
    p.source_command(&capture(&p), Redo)
        .expect("preserved redo");
    assert_eq!(
        p.source_input().expect("restored").text,
        "🌱א\r\ne\u{301}🌊末"
    );
}

#[test]
fn distant_windows_keep_both_offscreen_selection_endpoints() {
    let mut p = seeded(&"🌱ab".repeat(20_000));
    p.select_source_utf16(&capture(&p), 2..79_999)
        .expect("span");
    let mut reversed = capture(&p).selection();
    std::mem::swap(&mut reversed.anchor, &mut reversed.head);
    p.select_source(&capture(&p), reversed).expect("reverse");
    let input = capture(&p);
    let full = p.source_input().expect("projection");
    for range in [0..0, 40_000..40_002, 60_000..70_000, 79_998..80_000] {
        compare(&p, &input, &full, range);
    }
    p.mark_source(&input, Some(40_000..40_002), "中", None)
        .expect("shrink");
    let marked = capture(&p);
    let full = p.source_input().expect("marked projection");
    compare(&p, &marked, &full, 30_000..49_999);
    compare(&p, &marked, &full, 79_995..79_999);
}

#[test]
fn long_marks_keep_exact_offsets_across_selection_and_equal_size_updates() {
    let mut p = seeded("ø中🌊\r\n");
    let mark = format!("{}🌱{}🌱", "a".repeat(255), "あ".repeat(4_000));
    let end = 1 + mark.encode_utf16().count();
    p.mark_source(&capture(&p), Some(1..2), &mark, None)
        .expect("mark");
    let first = capture(&p);
    let full = p.source_input().expect("marked projection");
    for range in [
        0..0,
        255..259,
        256..257,
        257..258,
        end - 2..end,
        end - 1..end,
        end - 2..end + 2,
        end..end + 4,
        end + 1..end + 2,
    ] {
        compare(&p, &first, &full, range);
    }
    assert_eq!(p.select_source_utf16(&first, 257..end), Err(InvalidRange));
    p.select_source_utf16(&first, 258..end - 2)
        .expect("select inside mark");
    let mut reversed = capture(&p).selection();
    std::mem::swap(&mut reversed.anchor, &mut reversed.head);
    p.select_source(&capture(&p), reversed).expect("reverse");
    let selected = capture(&p);
    assert_eq!(selected.change_from(&first), SourceChange::Selection);
    assert_eq!(p.source_window(&first, 0..0, 0), Err(Stale));
    compare(
        &p,
        &selected,
        &p.source_input().expect("reversed projection"),
        0..0,
    );

    let replacement = "b".repeat(mark.len());
    p.mark_source(&selected, Some(1..end), &replacement, None)
        .expect("update");
    let updated = capture(&p);
    assert_eq!(updated.change_from(&selected), SourceChange::Text);
    assert_eq!(p.source_window(&selected, 0..0, 0), Err(Stale));
    let end = 1 + replacement.len();
    let full = p.source_input().expect("updated projection");
    for range in [0..0, 256..259, end - 2..end + 2, end..end + 4] {
        compare(&p, &updated, &full, range);
    }
}

#[test]
fn stale_targets_fail_even_for_metadata_and_public_fields_confer_no_authority() {
    let mut p = Presenter::sample(Session::new(SAMPLE.into()));
    p.activate(p.present().modes[1].activation.expect("Source"));
    let stale = |p: &Presenter, input: &SourceCapture| {
        assert_eq!(p.source_window(input, 0..0, 0), Err(Stale));
        assert_eq!(p.source_utf16_offset(input, 0), Err(Stale));
        assert_eq!(p.source_utf16_offset(input, usize::MAX), Err(Stale));
    };
    let mut full = p.source_input().expect("projection");
    let original = p.source_window(&full, 0..1, 4).expect("first character");
    full.text.clear();
    full.marked = Some(0..usize::MAX);
    full.selection.anchor.byte = usize::MAX;
    assert_eq!(p.source_utf16_offset(&full, original.byte_range.end), Ok(1));
    assert_eq!(p.source_window(&full, 0..1, 4), Ok(original));
    stale(&Presenter::untitled(), &full);
    p.activate(p.present().modes[0].activation.expect("Note"));
    stale(&p, &full);
    p.activate(p.present().modes[1].activation.expect("Source"));
    stale(&p, &full);
    let active = capture(&p);
    p.select_source_utf16(&active, 0..1).expect("select");
    stale(&p, &active);
    let selected = capture(&p);
    p.mark_source(&selected, None, "x", None).expect("mark");
    stale(&p, &selected);
    let first = capture(&p);
    p.mark_source(&first, None, "y", None).expect("update");
    stale(&p, &first);
    let updated = capture(&p);
    p.cancel_source(&updated).expect("cancel");
    stale(&p, &updated);
    let cancelled = capture(&p);
    p.insert_source(&cancelled, None, "z").expect("edit");
    stale(&p, &cancelled);
}
