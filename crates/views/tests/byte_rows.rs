use pell_actions::OpenId;
use pell_views::{
    presentation::{Inspection, Presenter, SourcePage, SourceSpan},
    surface::{ByteRun, Display},
};

fn page(offset: u64, spans: Vec<SourceSpan>) -> Inspection {
    let mut inspection = Inspection::new({
        let mut spans = Some(spans);
        move |_| {
            Ok(SourcePage {
                editable: None,
                offset,
                spans: spans.take().expect("single read"),
                more: false,
            })
        }
    });
    let read = inspection.take_read().expect("page").execute();
    assert!(inspection.deliver(read));
    inspection
}

#[test]
fn mixed_runs_preserve_kind_and_absolute_offsets_at_scalar_boundaries() {
    let text = "1234567🦀港aé\r\n";
    let raw: Vec<_> = (0..=255).collect();
    let expected = [text.as_bytes(), &raw, b"tail"].concat();
    let offset = u64::MAX - expected.len() as u64;
    let inspection = page(
        offset,
        vec![
            SourceSpan::Text(text.into()),
            SourceSpan::Raw(raw),
            SourceSpan::Text("tail".into()),
        ],
    );
    let open = OpenId::new();
    let key = inspection.surface_key(open).expect("loaded");
    assert_eq!(key.display, Display::Bytes);
    for width in [8, 16] {
        let rows = inspection
            .byte_rows(open, key, width, 0..usize::MAX)
            .expect("rows");
        let mut bytes = Vec::new();
        for row in &rows {
            let start = bytes.len();
            assert_eq!(row.offset, offset + start as u64);
            for run in &row.runs {
                let is_raw = (text.len()..text.len() + 256).contains(&bytes.len());
                assert_eq!(matches!(run, ByteRun::Raw(_)), is_raw);
                bytes.extend_from_slice(match run {
                    ByteRun::Text(value) => value.as_bytes(),
                    ByteRun::Raw(value) => value,
                });
            }
            assert!((1..=width).contains(&(bytes.len() - start)));
        }
        assert_eq!(bytes, expected);
        assert_eq!(rows[1].offset, offset + if width == 8 { 7 } else { 15 });
        assert_eq!(
            inspection
                .byte_rows(open, key, width, 1..3)
                .expect("middle"),
            rows[1..3]
        );
        let last = rows.len() - 1;
        assert_eq!(
            inspection
                .byte_rows(open, key, width, last..usize::MAX)
                .expect("tail"),
            rows[last..]
        );
    }
}

#[test]
fn bounded_requests_and_invalid_inputs() {
    let open = OpenId::new();
    for spans in [vec![], vec![SourceSpan::Raw(vec![0; 8192])]] {
        let inspection = page(0, spans);
        let key = inspection.surface_key(open).expect("key");
        for range in [2..2, 1024..usize::MAX, usize::MAX..usize::MAX] {
            assert_eq!(inspection.byte_rows(open, key, 8, range), Some(vec![]));
        }
        for width in [0, 1, usize::MAX] {
            assert_eq!(inspection.byte_rows(open, key, width, 0..1), None);
        }
        assert_eq!(inspection.byte_rows(OpenId::new(), key, 8, 0..1), None);
        let count = if inspection.present().spans.is_empty() {
            0
        } else {
            1024
        };
        assert_eq!(
            inspection
                .byte_rows(open, key, 8, 0..usize::MAX)
                .expect("rows")
                .len(),
            count
        );
    }
    for (offset, len) in [(0, 8193), (u64::MAX, 1)] {
        let inspection = page(offset, vec![SourceSpan::Raw(vec![0; len])]);
        let key = inspection.surface_key(open).expect("key");
        assert_eq!(inspection.byte_rows(open, key, 8, 0..1), None);
    }
}

#[test]
fn invalid_tail_rejects_even_empty_and_prefix_requests() {
    let open = OpenId::new();
    for (offset, tail) in [(0, 8177), (u64::MAX - 16, 1)] {
        let inspection = page(
            offset,
            vec![
                SourceSpan::Text("a".repeat(16)),
                SourceSpan::Raw(vec![0xff; tail]),
            ],
        );
        let key = inspection.surface_key(open).expect("key");
        for range in [0..1, 0..0, 0..usize::MAX, usize::MAX..usize::MAX] {
            assert_eq!(inspection.byte_rows(open, key, 8, range), None);
        }
    }
}

#[test]
fn returning_to_zoom_display_or_text_never_revives_a_key() {
    let mut presenter = Presenter::source_fixture();
    let open = OpenId::new();
    let initial = presenter.surface_key(open).expect("source");
    let source = presenter.source_input().expect("input");
    let zoom = source.viewport.zoom;
    presenter.zoom_source(&source, zoom).expect("unchanged");
    assert_eq!(presenter.surface_key(open), Some(initial));
    presenter.zoom_source(&source, zoom.larger()).expect("zoom");
    let larger = presenter.surface_key(open).expect("larger");
    assert_ne!(larger, initial);
    let input = presenter.source_capture().expect("input");
    presenter.zoom_source(&input, zoom).expect("restore");
    let restored = presenter.surface_key(open).expect("restored");
    assert_ne!(restored, initial);
    assert_ne!(restored, larger);
    for showing_note in [true, false] {
        let switch = presenter.present().view_destination().expect("switch");
        presenter.activate(switch.activation.expect("enabled"));
        assert_eq!(presenter.surface_key(open).is_none(), showing_note);
    }
    let returned = presenter.surface_key(open).expect("source again");
    assert_ne!(returned, restored);
    assert_eq!(returned.content, initial.content);
    assert!(presenter.present().undo.activation.is_none());
    let input = presenter.source_capture().expect("input");
    presenter.replace_source(&input, "x").expect("edit");
    let edited = presenter.surface_key(open).expect("edited");
    assert_ne!(edited.content, returned.content);
    presenter.activate(presenter.present().undo.activation.expect("undo"));
    let undone = presenter.surface_key(open).expect("undone");
    assert_ne!(undone.content, returned.content);
    assert_ne!(undone.content, edited.content);
    assert_eq!(presenter.source_input().expect("source").text, source.text);
}
