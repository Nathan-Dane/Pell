use pell_actions::{Edit, Session};
use pell_storage::inspection::Reader;
use pell_views::source::Pane;
use std::fs::{self, File};
use std::io::{self, Write};

fn body(session: &Session) -> String {
    let text = session.document().content();
    text.chunks(0..text.len_bytes())
        .expect("whole body")
        .collect()
}

#[test]
fn checked_edit_and_undo_preserve_prefix_and_disk_bytes() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("pell-detached-{}", std::process::id()));
    let original = "\u{feff}Orø\r\n🌱\re\u{301}\n日本".as_bytes();
    File::create_new(&path)?.write_all(original)?;
    let mut reader = Reader::open(&path).expect("regular file");
    let page = reader.page(0).expect("inspection");
    let (prefix, text) = page.editable_copy().expect("complete UTF-8");
    assert_eq!(prefix, b"\xef\xbb\xbf");
    let mut session = Session::new(text);
    let mut pane = Pane::new(&session);
    let change = pane
        .replace(&mut session, &pane.target(), "ø")
        .expect("insert at body start");
    assert_eq!(body(&session), "øOrø\r\n🌱\re\u{301}\n日本");
    assert_eq!(fs::read(&path)?, original);

    let undo = session.apply(change.snapshot(), Edit::Undo).expect("undo");
    pane.observe(&undo).expect("update pane");
    assert_eq!([prefix, body(&session).as_bytes()].concat(), original);
    assert!(!session.document().can_undo());
    drop(reader);
    let disk = fs::read(&path)?;
    fs::remove_file(path)?;
    assert_eq!(disk, original);
    Ok(())
}
