use super::{Host, Layout, Presenter, SourceCapture};
use gpui::{
    Bounds, Context, EntityId, EntityInputHandler, Pixels, Point, UTF16Selection, WeakEntity,
    Window,
};
use pell_views::presentation::SourceWindow;
use std::{ops::Range, rc::Rc};

// The platform may retain a handler after focus changes. Its entity identity
// lasts for one focus interval, independently of frames and pane revisions.
pub(super) struct Native {
    host: WeakEntity<Host>,
    rejected: RejectedMark,
}

// A rejected first preedit can leave no projected mark. Only its native
// handler can carry that paint attribution, and only for the same target.
#[derive(Default)]
struct RejectedMark(Option<SourceCapture>);

impl RejectedMark {
    fn mark(
        &mut self,
        p: &mut Presenter,
        input: &SourceCapture,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
    ) {
        let rejected = p.mark_source(input, range, text, selected).is_err();
        self.0 = (rejected && !text.is_empty() && !input.is_marked()).then(|| input.clone());
    }

    fn insert(
        &mut self,
        p: &mut Presenter,
        input: &SourceCapture,
        range: Option<Range<usize>>,
        text: &str,
    ) -> bool {
        let owned = self
            .0
            .take()
            .is_some_and(|mark| p.source_utf16_offset(&mark, 0).is_ok());
        let accepted = p.insert_source(input, range, text).is_ok();
        owned
            && accepted
            && !text.is_empty()
            && p.source_capture().is_some_and(|after| {
                after.change_from(input) != pell_views::presentation::SourceChange::Unchanged
            })
    }

    fn unmark(&mut self, p: &mut Presenter, input: &SourceCapture) {
        self.0 = None;
        let _ = p.unmark_source(input);
    }
}

pub(super) fn registration<T>(
    handler: &mut Option<T>,
    eligible: bool,
    create: impl FnOnce() -> T,
) -> Option<&T> {
    if !eligible {
        return None;
    }
    Some(handler.get_or_insert_with(create))
}

// Drop registration before cancellation. A later blur for the same departure
// must not cancel again.
pub(super) fn retire<T>(handler: &mut Option<T>, cancel: impl FnOnce()) {
    if handler.take().is_some() {
        cancel();
    }
}

fn accepts(active: bool, registered: Option<EntityId>, caller: EntityId) -> bool {
    active && registered == Some(caller)
}

fn read_text(
    presenter: &Presenter,
    range: Range<usize>,
    actual: &mut Option<Range<usize>>,
) -> Option<String> {
    // A BMP scalar needs at most three UTF-8 bytes, a pair at most four.
    let budget = range.len().saturating_mul(3);
    let input = presenter.source_capture()?;
    let slice = presenter.source_window(&input, range, budget).ok()?;
    *actual = Some(slice.utf16_range);
    Some(slice.text)
}

struct Geometry<'a> {
    presenter: &'a Presenter,
    input: SourceCapture,
    layout: Rc<Layout>,
}

// Empty windows resolve absolute endpoints without copying the selected text.
fn endpoints(
    p: &Presenter,
    input: &SourceCapture,
    range: &Range<usize>,
) -> Option<(Range<usize>, SourceWindow)> {
    if range.start > range.end {
        return None;
    }
    let start = p.source_window(input, range.start..range.start, 0).ok()?;
    let end = if range.is_empty() {
        start.byte_range.start
    } else {
        p.source_window(input, range.end..range.end, 0)
            .ok()?
            .byte_range
            .start
    };
    Some((start.byte_range.start..end, start))
}

impl Native {
    pub(super) fn new(host: WeakEntity<Host>) -> Self {
        Self {
            host,
            rejected: RejectedMark::default(),
        }
    }

    fn host<'a>(&self, window: &Window, cx: &'a Context<Self>) -> Option<&'a Host> {
        let host = self.host.upgrade()?.read(cx);
        let registered = host
            .editor
            .handler
            .as_ref()
            .map(|entity| entity.entity_id());
        accepts(host.editor.active(window), registered, cx.entity_id()).then_some(host)
    }

    fn metadata(&self, window: &Window, cx: &Context<Self>) -> Option<SourceWindow> {
        let presenter = self.host(window, cx)?.input_presenter(window)?;
        presenter
            .source_window(&presenter.source_capture()?, 0..0, 0)
            .ok()
    }

    fn update_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Presenter, &SourceCapture, &mut RejectedMark) -> bool,
    ) {
        if self.host(window, cx).is_some() {
            let rejected = &mut self.rejected;
            let _ = self.host.update(cx, |host, cx| {
                let mut ime_commit = false;
                host.update_input(window, cx, |p, input| {
                    ime_commit = change(p, input, rejected);
                });
                host.editor.event.composing |= ime_commit;
            });
        }
    }

    fn layout<'a>(
        &self,
        window: &Window,
        cx: &'a Context<Self>,
        bounds: Option<Bounds<Pixels>>,
    ) -> Option<Geometry<'a>> {
        let host = self.host(window, cx)?;
        let presenter = host.input_presenter(window)?;
        let editor = &host.editor;
        let bounds = bounds.or(editor.bounds)?;
        if let Some(frame) = &editor.measured
            && let Some(input) = frame.reuse(presenter, bounds, editor, window)
        {
            return Some(Geometry {
                presenter,
                input,
                layout: frame.layout.clone(),
            });
        }
        let input = presenter.source_capture()?;
        let layout = Layout::for_interaction_in(presenter, &input, bounds, editor, window);
        Some(Geometry {
            presenter,
            input,
            layout: Rc::new(layout),
        })
    }
}

impl EntityInputHandler for Native {
    fn accepts_text_input(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.host(window, cx)
            .and_then(|host| host.capture(window))
            .is_some()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let presenter = self.host(window, cx)?.input_presenter(window)?;
        read_text(presenter, range, actual)
    }

    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        Some(self.metadata(window, cx)?.total_utf16)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let input = self.metadata(window, cx)?;
        let (anchor, head) = (input.anchor_utf16, input.head_utf16);
        Some(UTF16Selection {
            range: anchor.min(head)..anchor.max(head),
            reversed: head < anchor,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_input(window, cx, |p, input, _| {
            let _ = p.select_source_utf16(input, range);
            false
        });
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.metadata(window, cx)?.marked_utf16
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_input(window, cx, |p, input, rejected| {
            rejected.unmark(p, input);
            false
        });
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_input(window, cx, |p, input, rejected| {
            rejected.insert(p, input, range, text)
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_input(window, cx, |p, input, rejected| {
            rejected.mark(p, input, range, text, selected);
            false
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let Geometry {
            presenter,
            input,
            layout,
        } = self.layout(window, cx, Some(bounds))?;
        let (bytes, metadata) = endpoints(presenter, &input, &range)?;
        let (anchor, head) = (metadata.anchor_utf16, metadata.head_utf16);
        // Windows asks for the selected range to position its candidate window.
        // Return the moving end even for a backwards or multiline selection.
        if cfg!(windows) && range == (anchor.min(head)..anchor.max(head)) {
            return Some(layout.caret(input.selection().head.byte));
        }
        // GPUI also probes the start of the mark on the caret's visual line.
        // A long preedit can scroll that position out of the viewport.
        if let Some(mark) = metadata.marked_utf16
            && (range == mark
                || (range.is_empty()
                    && mark.contains(&range.start)
                    && (range.start == mark.start || layout.is_row_start(bytes.start))))
            && !layout
                .content_bounds()
                .intersects(&layout.caret(bytes.start))
        {
            return Some(layout.caret(input.selection().head.byte));
        }
        layout.visible_rects(bytes).next()
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let Some(geometry) = self.layout(window, cx, Some(bounds)) else {
            return Vec::new();
        };
        let Some((bytes, _)) = endpoints(geometry.presenter, &geometry.input, &range) else {
            return Vec::new();
        };
        geometry.layout.visible_rects(bytes).collect()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let geometry = self.layout(window, cx, None)?;
        let byte = geometry.layout.hit(point)?;
        geometry
            .presenter
            .source_utf16_offset(&geometry.input, byte)
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejected_emoji() -> (Presenter, RejectedMark) {
        let mut p = Presenter::untitled();
        let initial = p.source_capture().expect("active note");
        p.insert_source(&initial, None, "old").expect("seed text");
        let typed = p.source_capture().expect("seeded note");
        p.select_source_utf16(&typed, 0..3)
            .expect("select old text");
        let input = p.source_capture().expect("selection");
        let mut rejected = RejectedMark::default();
        rejected.mark(&mut p, &input, None, "🌱", Some(1..1));
        let current = p.source_capture().expect("unchanged target");
        assert!(!current.is_marked());
        assert_eq!(current.selected(), 0..3);
        assert!(rejected.0.is_some());
        (p, rejected)
    }

    #[test]
    fn rejected_note_preedit_attributes_only_its_live_commit_across_paints() {
        for paint in [false, true] {
            let (mut p, mut rejected) = rejected_emoji();
            if paint {
                let frame = p.source_capture().expect("unmarked projection");
                p.adopt_source_frame(&frame, frame.viewport().reading)
                    .expect("paint");
            }
            let input = p.source_capture().expect("commit target");
            assert!(rejected.insert(&mut p, &input, None, "ab"));
            let after = p.source_input().expect("committed projection");
            assert_eq!(after.text, "ab");
            assert!(!rejected.insert(&mut p, &after, None, "cd"));
            assert_eq!(p.source_input().expect("ordinary typing").text, "abcd");
        }
    }

    #[test]
    fn cancelled_or_retired_note_preedit_does_not_claim_later_typing() {
        for end in 0..4 {
            let (mut p, mut rejected) = rejected_emoji();
            let input = p.source_capture().expect("cancel target");
            match end {
                0 => rejected.unmark(&mut p, &input),
                1 => assert!(!rejected.insert(&mut p, &input, None, "")),
                2 => rejected.mark(&mut p, &input, None, "", None),
                _ => p.select_source_utf16(&input, 3..3).expect("retire target"),
            }
            let current = p.source_capture().expect("live typing target");
            assert!(!rejected.insert(&mut p, &current, None, "ab"));
            assert!(p.source_input().expect("typed").text.ends_with("ab"));
            assert!(rejected.0.is_none());
        }
    }

    #[test]
    fn native_endpoints_match_projected_ranges_and_reject_retired_marks() {
        let mut p = Presenter::untitled();
        let empty = p.source_capture().expect("active");
        p.insert_source(&empty, None, "øx🌊").expect("seed");
        let input = p.source_capture().expect("typed");
        p.mark_source(&input, Some(1..2), "🌱\n界", None)
            .expect("mark");
        let marked = p.source_input().expect("projection");
        for start in 0..=8 {
            for end in 0..=8 {
                let range = start..end;
                assert_eq!(
                    endpoints(&p, &marked, &range).map(|(bytes, _)| bytes),
                    marked.byte_range(range)
                );
            }
        }
        assert!(endpoints(&p, &marked, &(0..usize::MAX)).is_none());
        p.mark_source(&marked, None, "🌊\n界", None)
            .expect("update");
        assert!(endpoints(&p, &marked, &(1..5)).is_none());
    }

    #[test]
    fn actual_changes_only_for_exact_projected_utf16_reads() {
        let mut p = Presenter::untitled();
        let input = p.source_capture().expect("active source");
        p.insert_source(&input, None, "a🌱b").expect("seed");
        let input = p.source_capture().expect("typed");
        let mark = "界".repeat(32_768);
        p.mark_source(&input, Some(3..4), &mark, None)
            .expect("mark");
        let mut actual = Some(7..8);
        for invalid in [1..2, 2..3, 0..usize::MAX] {
            assert_eq!(read_text(&p, invalid, &mut actual), None);
            assert_eq!(actual, Some(7..8));
        }
        let range = 3..3 + 32_768;
        assert_eq!(read_text(&p, range.clone(), &mut actual), Some(mark));
        assert_eq!(actual, Some(range));
        assert_eq!(read_text(&p, 1..1, &mut actual), Some(String::new()));
        assert_eq!(actual, Some(1..1));
    }

    #[test]
    fn paint_uses_the_replacement_and_leaves_passive_surfaces_unregistered() {
        let old = EntityId::from(1u64);
        let new = EntityId::from(2u64);
        let mut handler = Some(old);
        let rendered = registration(&mut handler, true, || unreachable!()).copied();
        retire(&mut handler, || {});
        assert!(registration(&mut handler, false, || unreachable!()).is_none());
        handler = Some(new);
        assert!(registration(&mut handler, false, || unreachable!()).is_none());
        let queued = registration(&mut handler, true, || unreachable!()).copied();
        assert_ne!(queued, rendered);
        assert_eq!(queued, Some(new));
        assert!(!accepts(true, handler, old));
    }

    #[test]
    fn tab_handoff_registers_fresh_input_without_carrying_preedit() {
        let mut parked = Presenter::untitled();
        let mut current = Presenter::untitled();
        let input = parked.source_capture().expect("parked source");
        parked
            .mark_source(&input, None, "界", None)
            .expect("start preedit");
        let marked = parked.source_capture().expect("marked source");
        let old = EntityId::from(1u64);
        let mut handler = Some(old);
        retire(&mut handler, || {
            parked.cancel_source(&marked).expect("retire preedit")
        });
        let queued =
            *registration(&mut handler, true, || EntityId::from(2u64)).expect("fresh handler");
        assert!(!accepts(true, handler, old));
        assert!(accepts(true, handler, queued));
        assert!(current.insert_source(&marked, None, "!").is_err());
        let input = current.source_capture().expect("current source");
        current
            .insert_source(&input, None, "🌱")
            .expect("immediate input");
        assert_eq!(current.source_input().expect("edited tab").text, "🌱");
        assert_eq!(parked.source_input().expect("parked tab").text, "");
        assert!(!parked.source_capture().expect("cancelled mark").is_marked());
    }

    #[test]
    fn outside_press_then_refocus_before_paint_retires_once() {
        let old = EntityId::from(1u64);
        let new = EntityId::from(2u64);
        let mut handler = Some(old);
        let mut marked = Some(0..2);
        assert!(accepts(true, handler, old));
        assert!(!accepts(false, handler, old));
        retire(&mut handler, || assert_eq!(marked.take(), Some(0..2)));
        assert!(marked.is_none());
        assert!(!accepts(true, handler, old));
        retire(&mut handler, || panic!("duplicate cancellation"));
        let fresh = *handler.get_or_insert(new);
        assert!(!accepts(true, handler, old));
        assert!(accepts(true, handler, fresh));
    }
}
