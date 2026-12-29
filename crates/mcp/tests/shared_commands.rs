use pell_actions::{
    Edit, OpenId, Rejection,
    command::{Access, DocumentText},
};
use pell_mcp::{Client, Grant, Refusal};
use pell_views::{
    presentation::Presenter,
    window::{HostInput, Screen, WindowSessions},
};

fn granted_window() -> (WindowSessions, OpenId, Grant) {
    let mut window = WindowSessions::new(Screen::Example(Presenter::untitled()));
    let id = window.active_id().expect("first tab");
    let grant = Grant::new(&window.document_port(id, HostInput::Idle), Access::Edit)
        .expect("editable note");
    (window, id, grant)
}

fn editor(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("expected editor")
    };
    p
}

fn read(window: &mut WindowSessions, id: OpenId, grant: &Grant) -> DocumentText {
    Client::new(grant, &mut window.document_port(id, HostInput::Idle))
        .read()
        .expect("granted read")
}

#[test]
fn native_and_client_edits_share_one_undo_history() {
    let (mut window, id, grant) = granted_window();
    let text = "港🌱";
    let p = editor(&mut window);
    p.insert_source(&p.source_capture().expect("source"), None, text)
        .expect("native edit");
    let typed = read(&mut window, id, &grant);
    assert_eq!(typed.text, text);

    let undone = Client::new(&grant, &mut window.document_port(id, HostInput::Idle))
        .invoke(typed.snapshot, Edit::Undo)
        .expect("undo typing");
    assert_eq!(editor(&mut window).draft().expect("draft").text(), "");
    assert!(!window.active().expect("tab").dirty());

    Client::new(&grant, &mut window.document_port(id, HostInput::Idle))
        .invoke(
            undone.snapshot(),
            Edit::Replace {
                range: 0..0,
                value: text,
            },
        )
        .expect("client edit");
    let p = editor(&mut window);
    assert_eq!(p.draft().expect("draft").text(), text);
    p.activate(p.present().undo.activation.expect("native undo"));
    assert_eq!(read(&mut window, id, &grant).text, "");
    assert!(!window.active().expect("tab").dirty());
}

#[test]
fn grants_and_targets_are_isolated_across_fresh_windows() {
    let (mut first, a, grant) = granted_window();
    let (mut second, b, other) = granted_window();
    assert_ne!(a, b);
    let left = read(&mut first, a, &grant);
    let right = read(&mut second, b, &other);
    let insert = || Edit::Replace {
        range: 0..0,
        value: "x",
    };

    // The second window has a live first tab at the same initial revision.
    {
        let mut port = second.document_port(b, HostInput::Idle);
        let mut client = Client::new(&grant, &mut port);
        assert_eq!(client.read(), Err(Refusal::Denied));
        assert_eq!(
            client.invoke(right.snapshot, insert()),
            Err(Refusal::Denied)
        );
    }

    // The granted ID itself cannot resolve in another window.
    {
        let mut port = second.document_port(a, HostInput::Idle);
        let mut client = Client::new(&grant, &mut port);
        let stale = Refusal::Rejected(Rejection::Stale);
        assert_eq!(client.read(), Err(stale));
        assert_eq!(
            client.invoke(left.snapshot, insert()),
            Err(Refusal::Rejected(Rejection::Stale))
        );
    }

    assert_eq!(read(&mut first, a, &grant), left);
    assert_eq!(read(&mut second, b, &other), right);
    assert!(editor(&mut second).present().undo.activation.is_none());
}
