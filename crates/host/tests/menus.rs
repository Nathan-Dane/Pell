use pell_host::mount;
use pell_interface::{
    Adjustment, Entry, Event, Id, Invalid, Node, Purpose, Role, Settlement, Surface, Update, Window,
};
use pell_trace_renderer::Screen;

type Example = dyn Window<u8, ()>;

fn entry(id: Id, action: u8) -> Entry<u8, ()> {
    Entry::new(id, action, id, None)
}

fn render(host: &Example) -> Screen {
    let frame = host.frame();
    Screen::paint(frame, 160, 240, &vec![28.; frame.rows.len()], 17.).expect("bounded screen")
}

#[test]
fn different_decisions_share_button_order_gap_and_traversal() {
    let mut previous = None;
    for (cancel, execute, offset) in [("cancel", "save", 0), ("back", "export", 5)] {
        let mut pair = [
            (Purpose::Execute, entry(execute, offset + 1)),
            (Purpose::Cancel, entry(cancel, offset)),
        ];
        if offset != 0 {
            pair.reverse();
        }
        let mut host = mount(Surface::Decision(pair)).expect("decision");
        let port = host.as_mut();
        let screen = render(port);
        let left = screen.nodes[0].bounds;
        let right = screen.nodes[1].bounds;
        assert!(right.left > left.left + left.width);
        if let Some(prior) = previous.replace([left, right]) {
            assert_eq!(prior, [left, right]);
        }
        assert_eq!(screen.focus, Some(cancel));
        assert_eq!(screen.key(port, "tab", false), Update::Focus(execute));
        assert_eq!(screen.key(port, "tab", true), Update::Focus(cancel));
        assert_eq!(screen.key(port, "enter", false), Update::Requested);
        assert_eq!(port.take_request(), Some(offset));
        assert_eq!(port.take_request(), None);
        assert_eq!(port.settle(Settlement::Accepted), Update::Dismiss);
        assert_eq!(screen.accessible(port, 1), Update::Ignored);
    }
}

#[test]
fn a_seventh_occurrence_works_by_click_key_and_accessibility() {
    let actions = ["a", "b", "c", "d", "e", "f", "seventh"];
    let surface = || {
        Surface::Menu(
            actions
                .iter()
                .enumerate()
                .map(|(i, id)| Node::Command(entry(id, i as u8)))
                .collect(),
        )
    };
    for input in 0..3 {
        let mut host = mount(surface()).expect("menu");
        let port = host.as_mut();
        let screen = render(port);
        let last = screen.nodes.last().expect("last").bounds;
        assert!(
            screen
                .line(last.top as usize)
                .expect("line")
                .contains("seventh")
        );
        let result = match input {
            0 => screen.click(port, last.left as usize, last.top as usize),
            1 => {
                assert_eq!(screen.key(port, "end", false), Update::Focus("seventh"));
                screen.key(port, "enter", false)
            }
            _ => screen.accessible(port, 6),
        };
        assert_eq!(result, Update::Requested);
        assert_eq!(port.take_request(), Some(6));
        assert_eq!(port.settle(Settlement::Accepted), Update::Dismiss);
    }
}

#[test]
fn escape_finds_a_moved_trigger_and_quantity_waits_for_its_owner() {
    let surface = |moved| {
        let quantity = Node::Quantity(
            entry("size", 0),
            Adjustment {
                value: 3,
                decrease: None,
                increase: Some(4),
            },
        );
        let mut nodes = vec![
            Node::Branch(
                entry("more", 1),
                vec![Node::Branch(entry("inner", 2), vec![quantity])],
            ),
            Node::Command(entry("other", 3)),
        ];
        if moved {
            nodes.reverse();
        }
        Surface::Menu(nodes)
    };
    let mut host = mount(surface(false)).expect("menu");
    let port = host.as_mut();
    let original = render(port);
    assert_eq!(original.accessible(port, 0), Update::Focus("inner"));
    assert_eq!(
        render(port).key(port, "right", false),
        Update::Focus("size")
    );
    let child = render(port);
    assert_eq!(child.key(port, "left", false), Update::Consumed);
    assert_eq!(port.take_request(), None);
    for result in [Settlement::Denied, Settlement::Value(4)] {
        assert_eq!(child.key(port, "up", false), Update::Requested);
        assert_eq!(port.take_request(), Some(4));
        let outcome = port.settle(result);
        assert_ne!(outcome, Update::Dismiss);
        let expected = if result == Settlement::Denied { 3 } else { 4 };
        assert_eq!(
            render(port).nodes[0].role,
            Role::Quantity {
                value: expected,
                decrease: false,
                increase: true
            }
        );
    }
    assert_eq!(port.replace(surface(true)), Ok(Update::Focus("size")));
    assert_eq!(child.key(port, "escape", false), Update::Ignored);
    assert_eq!(
        render(port).key(port, "escape", false),
        Update::Focus("inner")
    );
    assert_eq!(
        render(port).key(port, "escape", false),
        Update::Focus("more")
    );
    assert_eq!(port.frame().index("more"), Some(1));
    assert_eq!(original.accessible(port, 0), Update::Ignored);
}

#[test]
fn a_replacement_drops_old_presses_even_with_same_keys_and_count() {
    let surface = |action| Surface::Menu(vec![Node::Command(entry("same", action))]);
    let mut host = mount(surface(1)).expect("menu");
    let old = host.frame().id;
    host.input(old, Event::Press("same"));
    host.replace(surface(2)).expect("replace");
    assert_eq!(host.input(old, Event::Release("same")), Update::Ignored);
    let next = host.frame().id;
    assert_eq!(host.input(next, Event::Release("same")), Update::Consumed);
    assert_eq!(host.take_request(), None);
    let duplicate = Surface::Menu(vec![
        Node::Command(entry("same", 1)),
        Node::Command(entry("same", 2)),
    ]);
    assert_eq!(host.replace(duplicate), Err(Invalid::DuplicateId));
    assert_eq!(host.frame().id, next);
}

#[test]
fn clipping_limits_pointer_hits_but_preserves_names_and_keyboard_reach() {
    let mut disabled = entry("first", 1);
    disabled.enabled = false;
    let mut host = mount(Surface::Menu(vec![
        Node::Command(disabled),
        Node::Command(Entry::new("second", 2, "Étage — مرحبا", None)),
    ]))
    .expect("menu");
    let port = host.as_mut();
    let screen = Screen::paint(port.frame(), 40, 32, &[28., 28.], 0.).expect("clipped");
    assert_eq!(screen.focus, Some("second"));
    assert_eq!(screen.nodes[1].name, "Étage — مرحبا");
    assert_eq!(screen.click(port, 5, 33), Update::Ignored);
    assert_eq!(screen.click(port, 5, 5), Update::Consumed);
    assert_eq!(port.take_request(), None);
    assert_eq!(screen.key(port, "enter", false), Update::Requested);
    assert_eq!(port.take_request(), Some(2));
}

#[test]
fn missing_trigger_and_duplicate_roles_never_redirect_the_old_release() {
    let mut host = mount(Surface::Menu(vec![Node::Branch(
        entry("more", 1),
        vec![Node::Command(entry("child", 2))],
    )]))
    .expect("menu");
    let port = host.as_mut();
    assert_eq!(render(port).accessible(port, 0), Update::Focus("child"));
    let old = render(port);
    assert_eq!(
        port.replace(Surface::Menu(vec![Node::Command(entry("new", 3))])),
        Ok(Update::Focus("new"))
    );
    assert_eq!(old.accessible(port, 0), Update::Ignored);
    assert_eq!(port.take_request(), None);
    assert_eq!(
        port.replace(Surface::Decision([
            (Purpose::Execute, entry("one", 1)),
            (Purpose::Execute, entry("two", 2))
        ])),
        Err(Invalid::Role)
    );
}
