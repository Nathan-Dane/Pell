use super::TextField;
use gpui::{
    Bounds, ClipboardEntry, ClipboardItem, Context, EntityInputHandler, Pixels, Point,
    UTF16Selection, WeakEntity, Window,
};
use pell_views::presentation::{
    Rejection,
    field::{Field, Projection, Target, byte_range},
};
use std::ops::Range;

/// The entity ID is unique to one focus interval. Native callbacks can
/// survive focus changes and even return after the field is focused again.
pub(super) struct Native(pub WeakEntity<TextField>);

impl Native {
    fn field<'a>(&self, window: &Window, cx: &'a Context<Self>) -> Option<&'a TextField> {
        let field = self.0.upgrade()?.read(cx);
        let handler = field.handler.as_ref()?;
        (field.active(window) && handler.entity_id() == cx.entity_id()).then_some(field)
    }

    fn input(&self, window: &Window, cx: &Context<Self>) -> Option<Projection> {
        Some(self.field(window, cx)?.model.projection())
    }

    fn update_field(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut TextField, &mut Window, &mut Context<TextField>),
    ) {
        if self.field(window, cx).is_some() {
            let _ = self.0.update(cx, |field, cx| update(field, window, cx));
        }
    }

    fn edit(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Field, &Target) -> Result<bool, Rejection>,
    ) {
        self.update_field(window, cx, |field, window, cx| field.edit(window, cx, edit));
    }
}

impl EntityInputHandler for Native {
    fn accepts_text_input(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.field(window, cx).is_some()
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let input = self.input(window, cx)?;
        let bytes = byte_range(&input.text, range.clone())?;
        *actual = Some(range);
        Some(input.text[bytes].to_owned())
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

    fn text_length_utf16(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<usize> {
        Some(self.input(window, cx)?.text.encode_utf16().count())
    }

    fn set_selected_text_range(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit(window, cx, |field, target| {
            let input = field.projection();
            let bytes = byte_range(&input.text, range).ok_or(Rejection::InvalidRange)?;
            field.select(target, bytes.start, bytes.end).map(|()| false)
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
        self.update_field(window, cx, |field, window, cx| {
            let owned = std::mem::take(&mut field.composing);
            field.edit_for_paint(window, cx, owned, Field::unmark);
        });
    }

    fn paste(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        let [ClipboardEntry::String(text)] = item.entries() else {
            return;
        };
        let Some(limit) = self
            .field(window, cx)
            .filter(|field| field.accepts_edits())
            .and_then(|field| field.model.paste_budget())
        else {
            return;
        };
        if text.text().len() <= limit {
            self.edit(window, cx, |field, target| {
                field.replace(target, None, text.text())
            });
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_field(window, cx, |field, window, cx| {
            let owned = std::mem::take(&mut field.composing);
            field.edit_for_paint(window, cx, owned, |model, target| {
                // An empty implicit native result cancels IME. An explicit
                // native deletion range is still a replacement.
                if text.is_empty() && range.is_none() {
                    model.cancel();
                    Ok(false)
                } else {
                    model.replace(target, range, text)
                }
            });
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
        self.update_field(window, cx, |field, window, cx| {
            // The input service may still own Enter and Escape after an
            // oversized or malformed update that cannot be displayed.
            field.composing = !text.is_empty();
            field.edit(window, cx, |model, target| {
                if model.mark(target, range, text, selected).is_err() {
                    model.cancel();
                }
                Ok(false)
            });
        });
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let field = self.field(window, cx)?;
        let input = field.model.projection();
        let bytes = byte_range(&input.text, range)?;
        let layout = field.layout(window, Some(bounds))?;
        let head = input.selection.head.byte;
        let rect = layout.rect(bytes.clone());
        if (cfg!(windows) && bytes == input.selected()) || !bounds.contains(&rect.origin) {
            Some(layout.rect(head..head))
        } else {
            Some(rect)
        }
    }

    fn selection_bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        let Some(field) = self.field(window, cx) else {
            return Vec::new();
        };
        let input = field.model.projection();
        let Some(bytes) = byte_range(&input.text, range) else {
            return Vec::new();
        };
        field
            .layout(window, Some(bounds))
            .map(|layout| vec![layout.rect(bytes)])
            .unwrap_or_default()
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<usize> {
        let field = self.field(window, cx)?;
        let (bounds, _) = field.viewport.as_ref()?;
        if !bounds.contains(&point) {
            return None;
        }
        let byte = field.layout(window, None)?.hit(point);
        Some(field.model.projection().utf16_range(byte..byte)?.start)
    }
}
