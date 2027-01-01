//! Native input and paint translation for portable menu frames.
//! Window owners keep the typed requests and the checked operation leases.
use crate::{
    Host,
    controls::{self, ButtonKind, MenuStyle},
    icon::{Hint, Icon, lead},
};
use gpui::{
    Context, Div, FocusHandle, KeyDownEvent, Role, SharedString, Stateful, Toggled, prelude::*,
};
use pell_interface::{
    Event, Frame, FrameId, Id, Mount, Role as Meaning, Row, Update, WindowPort, layout::Area,
};

pub type Factory = Mount<usize, Icon>;

pub(crate) fn boxes<I>(frame: &Frame<I>, width: f32, heights: &[f32], caption: f32) -> Vec<Area> {
    frame.boxes(width, heights, caption)
}

pub(crate) fn key<I>(port: &mut dyn WindowPort<I>, frame: FrameId, event: &KeyDownEvent) -> Update {
    let stroke = &event.keystroke;
    port.input(
        frame,
        Event::Key {
            key: &stroke.key,
            shift: stroke.modifiers.shift,
            repeat: event.is_held,
        },
    )
}

pub(crate) fn activate<I>(port: &mut dyn WindowPort<I>, frame: FrameId, id: Id) -> Update {
    port.input(frame, Event::Activate(id))
}

pub(crate) fn accessible<I>(port: &mut dyn WindowPort<I>, frame: FrameId, id: Id) -> Update {
    port.input(frame, Event::Accessible(id))
}

fn semantics(role: Meaning) -> (Role, Option<Toggled>) {
    match role {
        Meaning::Radio(on) => (
            Role::MenuItemRadio,
            Some(if on { Toggled::True } else { Toggled::False }),
        ),
        Meaning::Button(_) => (Role::Button, None),
        Meaning::Quantity { .. } => (Role::Slider, None),
        Meaning::Branch | Meaning::Command => (Role::MenuItem, None),
    }
}

pub(crate) fn row(
    entry: &Row<Icon>,
    lines: Option<Div>,
    menu: MenuStyle,
    focus: &FocusHandle,
    navigation: bool,
    cx: &Context<Host>,
) -> Stateful<Div> {
    let p = menu.palette;
    let kind = if !entry.enabled {
        ButtonKind::Disabled
    } else if lines.is_some() && entry.role == Meaning::Radio(true) {
        ButtonKind::Selected
    } else {
        ButtonKind::Quiet
    };
    let (role, checked) = semantics(entry.role);
    let name = SharedString::from(entry.name.clone());
    let ink = p.theme.menu_row(kind).foreground.rgb;
    let row = controls::styled_menu_row(navigation, cx, menu, entry.id, entry.id, kind, focus)
        .justify_start()
        .role(role)
        .aria_label(name.clone())
        .map(|row| match entry.role {
            Meaning::Quantity { value, .. } => {
                row.aria_value(SharedString::from(value.to_string()))
            }
            Meaning::Branch => row.aria_expanded(false),
            _ => row,
        })
        .when_some(checked, |row, value| row.aria_toggled(value))
        .when_some(entry.description.clone(), |row, text| {
            let hint = SharedString::from(text);
            row.aria_description(hint.clone())
                .tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone())).into())
        })
        .children(entry.icon.map(|icon| lead(icon, ink)));
    match lines {
        Some(lines) => row.child(lines),
        None => row.child(gpui::Text::new_inaccessible(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_interface::{
        Adjustment, Entry, Node, Purpose, Settlement, Surface, Window as MenuWindow,
    };
    use pell_trace_renderer::Screen;

    type TestWindow = dyn MenuWindow<u8, ()>;

    fn entry(name: Id, action: u8) -> Entry<u8, ()> {
        Entry::new(name, action, name, None)
    }

    fn cells(port: &TestWindow) -> Screen {
        let f = port.frame();
        Screen::paint(f, 224, 240, &vec![28.; f.rows.len()], 17.).expect("test viewport")
    }

    fn compare(native: &TestWindow, trace: &TestWindow) {
        let frame = native.frame();
        let screen = cells(trace);
        assert_eq!(frame.focus, screen.focus);
        assert_eq!(frame.rows.len(), screen.nodes.len());
        let areas = boxes(frame, 224., &vec![28.; frame.rows.len()], 17.);
        let visual = areas.iter().zip(&frame.parts).filter_map(|(area, part)| {
            matches!(part, pell_interface::layout::Part::Item(_)).then_some(*area)
        });
        for ((entry, area), node) in frame.rows.iter().zip(visual).zip(screen.nodes) {
            assert_eq!(entry.id, node.id);
            assert_eq!(entry.name, node.name);
            assert_eq!(entry.description, node.description);
            assert_eq!(entry.enabled, node.enabled);
            assert_eq!(entry.role, node.role);
            assert_eq!(area, node.bounds);
            let (role, checked) = semantics(entry.role);
            assert_eq!(role == Role::MenuItemRadio, checked.is_some());
            assert_eq!(
                role == Role::Slider,
                matches!(node.role, Meaning::Quantity { .. })
            );
            assert_eq!(
                role == Role::Button,
                matches!(node.role, Meaning::Button(_))
            );
        }
    }

    fn paired_key(native: &mut TestWindow, trace: &mut TestWindow, name: &'static str) -> Update {
        let event = KeyDownEvent {
            keystroke: gpui::Keystroke::parse(name).expect("key"),
            is_held: false,
            prefer_character_input: false,
        };
        let stamp = native.frame().id;
        let result = key(native, stamp, &event);
        let screen = cells(trace);
        assert_eq!(
            result,
            screen.key(trace, &event.keystroke.key, event.keystroke.modifiers.shift)
        );
        compare(native, trace);
        result
    }

    #[test]
    fn native_and_cells_share_role_order_and_reach_an_unfamiliar_seventh_action() {
        for (left, right, offset) in [("cancel", "save", 1), ("back", "export", 3)] {
            let mut roles = [
                (Purpose::Cancel, entry(left, offset)),
                (Purpose::Execute, entry(right, offset + 1)),
            ];
            if offset == 1 {
                roles.reverse();
            }
            let (mut native, mut trace) = (
                pell_host::mount(Surface::Decision(roles.clone())).expect("native"),
                pell_host::mount(Surface::Decision(roles)).expect("trace"),
            );
            compare(&*native, &*trace);
            assert_eq!(native.frame().focus, Some(left));
            assert_eq!(
                paired_key(&mut *native, &mut *trace, "tab"),
                Update::Focus(right)
            );
            assert_eq!(
                paired_key(&mut *native, &mut *trace, "shift-tab"),
                Update::Focus(left)
            );
            let screen = cells(&*trace);
            let frame = native.frame().id;
            assert_eq!(
                accessible(&mut *native, frame, left),
                screen.accessible(&mut *trace, 0)
            );
            assert_eq!(native.take_request(), Some(offset));
            assert_eq!(trace.take_request(), Some(offset));
        }
        let menu = || {
            let nodes = ["one", "two", "three", "four", "five", "six", "unfamiliar"]
                .into_iter()
                .enumerate()
                .map(|(i, name)| Node::Command(entry(name, i as u8)))
                .collect();
            pell_host::mount(Surface::Menu(nodes)).expect("seven")
        };
        let (mut native, mut trace) = (menu(), menu());
        assert_eq!(
            paired_key(&mut *native, &mut *trace, "end"),
            Update::Focus("unfamiliar")
        );
        let screen = cells(&*trace);
        let stamp = native.frame().id;
        let area = screen.nodes[6].bounds;
        assert_eq!(
            activate(&mut *native, stamp, "unfamiliar"),
            Update::Requested
        );
        assert_eq!(
            screen.click(&mut *trace, area.left as usize, area.top as usize),
            Update::Requested
        );
        for window in [&mut native, &mut trace] {
            assert_eq!(window.take_request(), Some(6));
            assert_eq!(window.settle(Settlement::Accepted), Update::Dismiss);
        }
    }

    #[test]
    fn nested_escape_and_denied_adjustment_agree_after_relocation() {
        let surface = |moved| {
            let q = Node::Quantity(
                entry("scale", 4),
                Adjustment {
                    value: 2,
                    decrease: None,
                    increase: Some(5),
                },
            );
            let branch = Node::Branch(
                entry("more", 1),
                vec![Node::Branch(entry("tools", 2), vec![q])],
            );
            let mut group = vec![branch, Node::Command(entry("other", 3))];
            if moved {
                group.reverse();
            }
            Surface::Menu(group)
        };
        let mut native = pell_host::mount(surface(false)).expect("native");
        let mut trace = pell_host::mount(surface(false)).expect("trace");
        let stamp = native.frame().id;
        let old = cells(&*trace);
        for name in ["tools", "scale"] {
            assert_eq!(
                paired_key(&mut *native, &mut *trace, "right"),
                Update::Focus(name)
            );
        }
        assert_eq!(
            paired_key(&mut *native, &mut *trace, "up"),
            Update::Requested
        );
        for menu in [&mut native, &mut trace] {
            assert_eq!(menu.take_request(), Some(5));
            assert_eq!(menu.settle(Settlement::Denied), Update::Consumed);
            assert_eq!(menu.frame().focus, Some("scale"));
            assert!(matches!(
                menu.frame().rows[0].role,
                Meaning::Quantity { value: 2, .. }
            ));
            menu.replace(surface(true)).expect("move");
        }
        assert_eq!(accessible(&mut *native, stamp, "more"), Update::Ignored);
        assert_eq!(old.accessible(&mut *trace, 0), Update::Ignored);
        for name in ["tools", "more"] {
            assert_eq!(
                paired_key(&mut *native, &mut *trace, "escape"),
                Update::Focus(name)
            );
        }
        assert_eq!(native.frame().index("more"), Some(1));
    }
}
