use super::TextField;
use gpui::{
    Div, Entity, Stateful,
    accesskit::{Action, ActionData, Node, NodeId, Role, TextPosition, TextSelection},
    prelude::*,
};
use std::{cell::Cell, rc::Rc};

pub(super) fn actions(
    face: Stateful<Div>,
    entity: &Entity<TextField>,
    field: &TextField,
) -> Stateful<Div> {
    let run = Rc::new(Cell::new(None));
    let render_run = run.clone();
    let value = field.model.value().to_owned();
    let selection = field.model.projection().selection;
    let committed = field.accepts_edits();
    let face = face.a11y_synthetic_children(move |builder| {
        let mut node = Node::new(Role::TextRun);
        node.set_value(value.clone());
        node.set_character_lengths(
            value
                .chars()
                .map(|ch| ch.len_utf8() as u8)
                .collect::<Vec<_>>(),
        );
        // Old selection requests must not address changed text. The field
        // itself keeps its stable ID and focus.
        let id = builder.synthetic_node_id(&value);
        if builder.push_child(id, node) {
            render_run.set(Some(id));
            if committed {
                let position = |byte| TextPosition {
                    node: id,
                    character_index: value[..byte].chars().count(),
                };
                builder.parent_node().set_text_selection(TextSelection {
                    anchor: position(selection.anchor.byte),
                    focus: position(selection.head.byte),
                });
            }
        }
    });
    let target = field.model.target();
    let selection_target = target.clone();
    let select = entity.clone();
    let change = entity.clone();
    face.when(committed, |face| {
        face.on_a11y_action(Action::SetTextSelection, move |data, window, cx| {
            let (Some(ActionData::SetTextSelection(selection)), Some(run)) = (data, run.get())
            else {
                return;
            };
            select.update(cx, |field, cx| {
                if !field.active(window)
                    || !field.accepts_edits()
                    || !field.model.is_current(&selection_target)
                {
                    return;
                }
                let Some((anchor, head)) = selection_bytes(field.model.value(), run, selection)
                else {
                    return;
                };
                field.edit(window, cx, |model, target| {
                    model.select(target, anchor, head).map(|()| false)
                });
            });
        })
        .on_a11y_action(Action::SetValue, move |data, window, cx| {
            let Some(ActionData::Value(value)) = data else {
                return;
            };
            change.update(cx, |field, cx| {
                if !field.active(window)
                    || !field.accepts_edits()
                    || !field.model.is_current(&target)
                {
                    return;
                }
                let length = field.model.value().encode_utf16().count();
                field.edit(window, cx, |model, target| {
                    model.replace(target, Some(0..length), value)
                });
            });
        })
    })
}

fn selection_bytes(value: &str, run: NodeId, selection: &TextSelection) -> Option<(usize, usize)> {
    let byte = |position: &TextPosition| {
        if position.node != run {
            return None;
        }
        value
            .char_indices()
            .map(|(byte, _)| byte)
            .chain(std::iter::once(value.len()))
            .nth(position.character_index)
    };
    Some((byte(&selection.anchor)?, byte(&selection.focus)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversed_accesskit_selection_requires_this_run_and_valid_scalar_indices() {
        let run = NodeId(42);
        let mut selection = TextSelection {
            anchor: TextPosition {
                node: run,
                character_index: 3,
            },
            focus: TextPosition {
                node: run,
                character_index: 1,
            },
        };
        assert_eq!(selection_bytes("a🙂z", run, &selection), Some((6, 1)));
        selection.focus.character_index = 4;
        assert_eq!(selection_bytes("a🙂z", run, &selection), None);
        selection.focus.character_index = 1;
        selection.focus.node = NodeId(43);
        assert_eq!(selection_bytes("a🙂z", run, &selection), None);
    }
}
