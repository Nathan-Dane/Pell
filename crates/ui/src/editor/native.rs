use super::{Host, Layout, Presenter, Selection, SourceInput, at};
use gpui::{
    Bounds, Context, EntityId, EntityInputHandler, Pixels, Point, UTF16Selection, WeakEntity,
    Window,
};
use std::ops::Range;

// The platform may retain a handler after focus changes. Its entity identity
// lasts for one focus interval, independently of frames and pane revisions.
pub(super) struct Native(pub WeakEntity<Host>);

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

impl Native {
    fn host<'a>(&self, window: &Window, cx: &'a Context<Self>) -> Option<&'a Host> {
        let host = self.0.upgrade()?.read(cx);
        let registered = host
            .editor
            .handler
            .as_ref()
            .map(|entity| entity.entity_id());
        accepts(host.editor.active(window), registered, cx.entity_id()).then_some(host)
    }

    fn input(&self, window: &Window, cx: &Context<Self>) -> Option<SourceInput> {
        self.host(window, cx)?.input(window)
    }

    fn update_input(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Presenter, &SourceInput),
    ) {
        if self.host(window, cx).is_some() {
            let _ = self
                .0
                .update(cx, |host, cx| host.update_input(window, cx, change));
        }
    }

    fn layout(
        &self,
        window: &Window,
        cx: &Context<Self>,
        bounds: Option<Bounds<Pixels>>,
    ) -> Option<(SourceInput, Layout)> {
        let host = self.host(window, cx)?;
        let input = host.input(window)?;
        let layout = Layout::new(&input, bounds.or(host.editor.bounds)?, &host.editor, window);
        Some((input, layout))
    }
}

impl EntityInputHandler for Native {
    fn accepts_text_input(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.input(window, cx).is_some()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let input = self.input(window, cx)?;
        let bytes = input.byte_range(range.clone())?;
        *actual = Some(range);
        Some(input.text[bytes].to_owned())
    }

    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        Some(self.input(window, cx)?.text.encode_utf16().count())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let input = self.input(window, cx)?;
        Some(UTF16Selection {
            range: input.utf16_range(input.selected())?,
            reversed: input.selection.head.byte < input.selection.anchor.byte,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_input(window, cx, |p, input| {
            if let Some(bytes) = input.byte_range(range) {
                let _ = p.select_source(
                    input,
                    Selection {
                        anchor: at(bytes.start),
                        head: at(bytes.end),
                    },
                );
            }
        });
    }

    fn marked_text_range(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let input = self.input(window, cx)?;
        input.utf16_range(input.marked.clone()?)
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.update_input(window, cx, |p, input| {
            let _ = p.unmark_source(input);
        });
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_input(window, cx, |p, input| {
            let _ = p.insert_source(input, range, text);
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
        self.update_input(window, cx, |p, input| {
            let _ = p.mark_source(input, range, text, selected);
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (input, layout) = self.layout(window, cx, Some(bounds))?;
        let bytes = input.byte_range(range)?;
        // Windows asks for the selected range to position its candidate window.
        // Return the moving end even for a backwards or multiline selection.
        if cfg!(windows) && bytes == input.selected() {
            return Some(layout.caret(input.selection.head.byte));
        }
        // GPUI also probes the start of the mark on the caret's visual line.
        // A long preedit can scroll that position out of the viewport.
        if let Some(mark) = &input.marked
            && (bytes == *mark
                || (bytes.is_empty()
                    && mark.contains(&bytes.start)
                    && (bytes.start == mark.start || layout.is_row_start(bytes.start))))
            && !layout
                .content_bounds()
                .contains(&layout.caret(bytes.start).origin)
        {
            return Some(layout.caret(input.selection.head.byte));
        }
        layout.visible_rects(bytes).into_iter().next()
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let Some((input, layout)) = self.layout(window, cx, Some(bounds)) else {
            return Vec::new();
        };
        let Some(bytes) = input.byte_range(range) else {
            return Vec::new();
        };
        layout.visible_rects(bytes)
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let (input, layout) = self.layout(window, cx, None)?;
        if !layout.content_bounds().contains(&point) {
            return None;
        }
        let byte = layout.hit(point)?;
        Some(input.utf16_range(byte..byte)?.start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
