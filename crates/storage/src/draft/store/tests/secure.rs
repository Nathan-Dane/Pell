use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn verify_reopens_by_name_without_writing_or_relocking() -> io::Result<()> {
    for damage in [
        "root",
        "folder",
        "lock",
        "lease",
        "readonly",
        "linked",
        "content",
        "shared journal",
        "shared",
        "foreign",
        "higher",
        "many",
        "missing",
        "truncated",
        "replaced",
        "different",
    ] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let mut writer = store.create("old")?;
        writer.checkpoint_with_label("current", "note")?;
        let folder = store.folder(writer.id());
        let lease = folder.join(LEASE);
        let base = journal_path(&folder, 2);
        FAULT.set(Some((0, false)));
        store.verify(&writer)?;
        assert!(!disarm(), "verification changed the draft");
        assert_eq!(
            store.recover(writer.id()).err().expect("held").kind(),
            ErrorKind::WouldBlock
        );
        match damage {
            "root" => fs::set_permissions(&store.root, fs::Permissions::from_mode(0o755))?,
            "folder" => fs::set_permissions(&folder, fs::Permissions::from_mode(0o750))?,
            "lock" => {
                fs::rename(store.root.join(LOCK), dir.path().join("old-lock"))?;
                fs::create_dir(store.root.join(LOCK))?;
            }
            "lease" => replace_file(&lease)?,
            "readonly" => fs::set_permissions(lease, fs::Permissions::from_mode(0o400))?,
            "linked" => fs::hard_link(lease, dir.path().join("second"))?,
            "content" => fs::write(lease, "other")?,
            "shared journal" => fs::set_permissions(base, fs::Permissions::from_mode(0o644))?,
            "shared" => fs::set_permissions(lease, fs::Permissions::from_mode(0o644))?,
            "foreign" => fs::write(folder.join("extra"), "")?,
            "higher" => fs::write(
                journal_path(&folder, 3),
                encode(writer.id(), 3, None, b"", "later"),
            )?,
            "many" => {
                for n in 0..FOLDER_ENTRIES {
                    fs::write(folder.join(n.to_string()), "")?;
                }
            }
            "missing" => fs::remove_file(base)?,
            "truncated" => fs::write(base, "PD03")?,
            "replaced" => replace_file(&base)?,
            "different" => fs::write(base, encode(writer.id(), 2, None, b"note", "different"))?,
            _ => unreachable!(),
        }
        assert!(store.verify(&writer).is_err(), "{damage}");
    }
    Ok(())
}

#[test]
fn truncated_listing_never_secures_even_a_visible_draft() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let writers = [store.create("first")?, store.create("second")?];
    let limited = Store::open_existing(&store.root, 1)?.expect("present");
    let list = limited.list()?;
    assert!(list.truncated);
    let visible = writers
        .iter()
        .find(|writer| list.ids.contains(&writer.id()))
        .expect("one visible");
    assert!(limited.verify(visible).is_err());
    Ok(())
}

#[test]
fn a_new_checkpoint_heals_a_lost_base_and_reopens_exactly() -> io::Result<()> {
    for missing in [true, false] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let mut writer = store.create("old")?;
        let id = writer.id();
        let base = journal_path(&store.folder(id), 1);
        if missing {
            fs::remove_file(base)?;
        } else {
            fs::write(base, "")?;
        }
        assert!(store.verify(&writer).is_err());
        let exact = "\u{feff}é\r\n";
        writer.checkpoint_with_label(exact, "label")?;
        store.verify(&writer)?;
        drop(writer);
        let reopened = Store::open_existing(&store.root, 8)?.expect("root");
        assert_eq!(reopened.list()?.ids, [id]);
        let prefix = reopened.recover(id)?.prefix.expect("current");
        assert_eq!(prefix.text, exact);
        assert_eq!(prefix.label, "label");
    }
    Ok(())
}

#[test]
fn append_refuses_an_exposed_or_detached_base_before_writing() -> io::Result<()> {
    for case in ["link", "permissions", "name", "folder", "root", "lease"] {
        let dir = tempfile::tempdir()?;
        let store = store(&dir);
        let mut writer = store.create("one")?;
        let id = writer.id();
        let folder = store.folder(id);
        let base = journal_path(&folder, 1);
        let before = fs::read(&base)?;
        let outside = dir.path().join("outside");
        match case {
            "link" => fs::hard_link(&base, &outside)?,
            "permissions" => fs::set_permissions(&base, fs::Permissions::from_mode(0o644))?,
            "name" => {
                fs::rename(&base, &outside)?;
                fs::write(&base, &before)?;
            }
            "folder" => fs::set_permissions(&folder, fs::Permissions::from_mode(0o755))?,
            "root" => fs::set_permissions(&store.root, fs::Permissions::from_mode(0o755))?,
            "lease" => replace_file(&folder.join(LEASE))?,
            _ => unreachable!(),
        }
        assert!(writer.append(3..3, "!").is_err(), "{case}");
        assert_eq!(writer.durable(), 1);
        assert_eq!(writer.append(3..3, "?")?, None);
        assert_eq!(fs::read(&base)?, before, "{case}");
        if outside.exists() {
            assert_eq!(fs::read(&outside)?, before, "{case}");
        }
        if case == "link" {
            assert_eq!(writer.checkpoint("one!")?, 2);
            drop(writer);
            assert_eq!(text(&store, id), ("one!".into(), 2));
            assert_eq!(fs::read(outside)?, before);
        }
    }
    Ok(())
}

#[test]
fn an_alias_added_before_sync_prevents_a_durability_claim() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store(&dir);
    let mut writer = store.create("one")?;
    let base = journal_path(&store.folder(writer.id()), 1);
    assert_eq!(writer.append(3..3, "!")?, Some(2));
    fs::hard_link(base, dir.path().join("alias"))?;
    assert!(writer.sync().is_err());
    assert_eq!(writer.durable(), 1);
    assert_eq!(writer.append(4..4, "?")?, None);
    Ok(())
}
