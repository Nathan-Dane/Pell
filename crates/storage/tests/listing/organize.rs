use pell_storage::listing::Root;
use std::io;

#[cfg(windows)]
#[test]
fn nested_windows_creation_keeps_identity_and_refuses_collisions() -> io::Result<()> {
    use pell_storage::listing::{CreateResult, Kind};
    use std::{ffi::OsStr, fs, path::Path};
    let temp = tempfile::tempdir()?;
    let path = temp.path().canonicalize()?;
    let root = Root::open(&path)?.pin()?;
    let top = root.directory(Path::new(""))?;
    assert!(matches!(
        top.create_folder(OsStr::new("notes")),
        CreateResult::Applied {
            location_unconfirmed: None,
            ..
        }
    ));
    top.source(OsStr::new("notes"), Kind::Directory)?
        .revalidate()?;
    let notes = root.directory(Path::new("notes"))?;
    let leaf = OsStr::new("note-🌱.txt");
    let CreateResult::Applied {
        result,
        location_unconfirmed: None,
    } = notes.create_file(leaf)
    else {
        panic!("expected a verified empty file");
    };
    let disk = path.join("notes").join(leaf);
    assert_eq!(result.listed_file()?.path(), disk);
    assert!(fs::read(&disk)?.is_empty());
    fs::write(&disk, b"original")?;
    result.revalidate()?;
    assert!(
        matches!(notes.create_file(leaf),CreateResult::Refused(e) if e.kind()==io::ErrorKind::AlreadyExists)
    );
    assert!(
        matches!(top.create_folder(OsStr::new("notes")),CreateResult::Refused(e) if e.kind()==io::ErrorKind::AlreadyExists)
    );
    for name in [r"..\escape", "note:stream", "CON.txt", "trailing."] {
        assert!(matches!(
            notes.create_file(OsStr::new(name)),
            CreateResult::Refused(_)
        ));
    }
    assert_eq!(fs::read(disk)?, b"original");
    Ok(())
}

#[cfg(unix)]
mod unix {
    use super::*;
    use pell_storage::listing::{CreateResult, Kind};
    use std::ffi::OsStr;
    use std::fs;
    #[cfg(target_os = "linux")]
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{MetadataExt, symlink};
    use std::path::Path;

    fn applied<T>(outcome: CreateResult<T>) -> T {
        match outcome {
            CreateResult::Applied {
                result,
                location_unconfirmed: None,
            } => result,
            CreateResult::Applied {
                location_unconfirmed: Some(e),
                ..
            } => panic!("unconfirmed location: {e}"),
            CreateResult::Refused(e) => panic!("refused: {e}"),
            CreateResult::OutcomeUnknown(e) => panic!("unknown outcome: {e}"),
        }
    }

    fn refused<T>(outcome: CreateResult<T>, expected: io::ErrorKind) {
        assert!(matches!(outcome, CreateResult::Refused(e) if e.kind() == expected));
    }

    #[test]
    fn exclusive_creation_preserves_occupied_names_and_native_bytes() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?;
        let root = Root::open(&path)?.pin()?;
        let top = root.directory(Path::new(""))?;
        applied(top.create_folder(OsStr::new("sub")));
        // Compare with the ordinary directory mode under the same process umask.
        fs::create_dir(path.join("reference"))?;
        assert_eq!(
            fs::metadata(path.join("sub"))?.mode() & 0o777,
            fs::metadata(path.join("reference"))?.mode() & 0o777
        );
        top.source(OsStr::new("sub"), Kind::Directory)?
            .revalidate()?;
        let sub = root.directory(Path::new("sub"))?;
        #[cfg(target_os = "linux")]
        let name = OsStr::from_bytes(b"note-\xff");
        #[cfg(not(target_os = "linux"))]
        let name = OsStr::new("note-🌱");
        let file = applied(sub.create_file(name));
        assert_eq!(file.kind(), Kind::File);
        assert_eq!(file.relative(), Path::new("sub").join(name));
        file.listed_file()?;
        let disk = path.join(file.relative());
        assert_eq!(fs::metadata(&disk)?.mode() & 0o177, 0);
        assert!(fs::read(&disk)?.is_empty());
        fs::write(&disk, b"preserve")?;
        for (parent, occupied) in [(&top, OsStr::new("sub")), (&sub, name)] {
            refused(parent.create_file(occupied), io::ErrorKind::AlreadyExists);
            refused(parent.create_folder(occupied), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(fs::read(disk)?, b"preserve");
        Ok(())
    }

    #[test]
    fn rejects_traversal_and_normalized_spellings() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?;
        fs::create_dir_all(path.join("a/b"))?;
        let root = Root::open(&path)?.pin()?;
        let top = root.directory(Path::new(""))?;
        for input in [
            ".", "..", "/a", "a/", "a/.", "a/./b", "a//b", "a/../a", "a\0",
        ] {
            assert!(
                matches!(root.directory(Path::new(input)), Err(e) if e.kind() == io::ErrorKind::InvalidInput)
            );
        }
        for input in ["", ".", "..", "a/b", "a/", "a\0"] {
            let name = OsStr::new(input);
            assert!(
                matches!(top.source(name, Kind::Directory), Err(e) if e.kind() == io::ErrorKind::InvalidInput)
            );
            refused(top.create_file(name), io::ErrorKind::InvalidInput);
            refused(top.create_folder(name), io::ErrorKind::InvalidInput);
        }
        Ok(())
    }

    #[test]
    fn links_and_ambiguous_sources_are_ineligible() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().canonicalize()?;
        fs::create_dir_all(path.join("real/sub"))?;
        fs::write(path.join("real/note"), b"keep")?;
        fs::hard_link(path.join("real/note"), path.join("alias"))?;
        symlink("real", path.join("link"))?;
        symlink("real/note", path.join("leaf"))?;
        assert!(Root::open(&path.join("link"))?.pin().is_err());
        assert!(Root::open(&path.join("link/sub"))?.pin().is_err());
        let root = Root::open(&path)?.pin()?;
        assert!(root.directory(Path::new("link/sub")).is_err());
        let top = root.directory(Path::new(""))?;
        for name in ["alias", "leaf", "link"] {
            let name = OsStr::new(name);
            assert!(top.source(name, Kind::File).is_err());
            assert!(top.source(name, Kind::Directory).is_err());
            refused(top.create_file(name), io::ErrorKind::AlreadyExists);
            refused(top.create_folder(name), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(fs::read(path.join("real/note"))?, b"keep");
        Ok(())
    }
}
