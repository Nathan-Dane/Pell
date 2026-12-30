use super::*;

const NAME: usize = offset_of!(FILE_FULL_DIR_INFO, FileName);

#[test]
fn create_preflight_never_reaches_the_attempt() {
    let refuse = |strict, name: &OsStr| {
        create_once(strict, name, |_| -> io::Result<()> {
            panic!("unexpected create")
        })
        .expect_err("preflight")
        .kind()
    };
    assert_eq!(
        refuse(false, OsStr::new("regular")),
        io::ErrorKind::Unsupported
    );
    for name in [
        "",
        ".",
        "..",
        "a\\b",
        "a/b",
        "a:b",
        "a\0",
        "a.",
        "a ",
        "a?",
        "con.txt",
        "NUL .txt",
        "Aux",
        "COM9",
        "lpt².doc",
        "CONOUT$",
    ] {
        assert_eq!(refuse(true, OsStr::new(name)), io::ErrorKind::InvalidInput);
    }
    assert_eq!(
        refuse(true, &OsString::from_wide(&[0xd800])),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        refuse(true, OsStr::new(&"🚀".repeat(128))),
        io::ErrorKind::InvalidInput
    );
}

#[test]
fn failed_postcheck_keeps_the_created_handle() {
    for kind in [
        io::ErrorKind::AlreadyExists,
        io::ErrorKind::PermissionDenied,
    ] {
        let held = Box::new(42);
        let original = std::ptr::from_ref(held.as_ref());
        let (created, warning) = create_once(true, OsStr::new("new"), |_| {
            Ok(postcheck(held, |_| Err(kind.into())))
        })
        .expect("preflight")
        .expect("creation succeeded");
        assert_eq!(std::ptr::from_ref(created.as_ref()), original);
        assert_eq!(warning.expect("postcheck failed").kind(), kind);
    }
}

#[test]
fn attempted_create_errors_are_distinct_and_never_retried() {
    let mut calls = 0;
    let result = create_once(true, OsStr::new("Com10.é"), |units| -> io::Result<()> {
        calls += 1;
        assert_eq!(OsString::from_wide(&units), "Com10.é");
        Err(io::ErrorKind::AlreadyExists.into())
    })
    .expect("valid preflight");
    assert_eq!(calls, 1);
    assert_eq!(
        result.expect_err("collision").kind(),
        io::ErrorKind::AlreadyExists
    );
}

#[test]
fn strict_paths_start_at_a_drive_and_preserve_every_component() {
    for path in [r"C:\", r"\\?\C:\"] {
        let (drive, mut names) = strict_path(Path::new(path)).expect("drive root");
        assert_eq!(drive, r"C:\");
        assert_eq!(names.next(), None);
    }
    let (_, names) = strict_path(Path::new(r"\\?\D:\Notes\été\")).expect("drive path");
    assert_eq!(names.collect::<Vec<_>>(), ["Notes", "été"]);
    for path in [
        r"C:leaf",
        r"\leaf",
        r"\\share\leaf",
        r"\\?\UNC\server\share",
        r"\\.\C:\leaf",
        r"C:\a\.\b",
        r"C:\a\..\b",
        r"C:\a\\b",
        r"C:\a/b",
        r"C:\NUL",
    ] {
        assert!(strict_path(Path::new(path)).is_err(), "{path}");
    }
}

#[test]
fn drive_substitutions_and_different_volumes_are_distinct() {
    let parse = |path: &str| volume_prefix(&path.encode_utf16().collect::<Vec<_>>());
    let root = r"\\?\Volume{01234567-89ab-cdef-0123-456789abcdef}\";
    let (id, is_root) = parse(root).expect("volume root");
    assert!(is_root);
    assert_eq!(
        parse(&format!("{root}folder")).expect("subfolder"),
        (id, false)
    );
    assert_ne!(parse(&root.replace('7', "8")).expect("other volume").0, id);
    assert!(parse(r"\\?\UNC\server\share\").is_err());
}

#[test]
fn single_link_requires_one_live_file_entry() {
    let mut info = FILE_STANDARD_INFO {
        NumberOfLinks: 1,
        ..Default::default()
    };
    assert!(single_link(&info));
    info.DeletePending = true;
    assert!(!single_link(&info));
    info.DeletePending = false;
    info.Directory = true;
    assert!(!single_link(&info));
    info.Directory = false;
    for count in [0, 2] {
        info.NumberOfLinks = count;
        assert!(!single_link(&info));
    }
}

fn record(next: u32, attributes: u32, length: u32, name: &[u16]) -> Vec<u8> {
    let mut bytes = vec![0; NAME];
    let mut set = |at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_ne_bytes());
    set(offset_of!(FILE_FULL_DIR_INFO, NextEntryOffset), next);
    set(offset_of!(FILE_FULL_DIR_INFO, FileAttributes), attributes);
    set(offset_of!(FILE_FULL_DIR_INFO, FileNameLength), length);
    bytes.extend(name.iter().flat_map(|unit| unit.to_ne_bytes()));
    bytes
}

#[test]
fn records_keep_native_names_even_when_unaligned() {
    let first = [0x6e, 0xd800];
    // An offset that is only 2-byte aligned must still be read.
    let next = NAME + 6;
    let mut buffer = record(next as u32, 16, 4, &first);
    buffer.resize(next, 0);
    buffer.extend(record(0, 32, 2, &[0x62]));

    let (entry, offset) = parse(&buffer, 0).expect("first record");
    assert_eq!(entry.name, OsString::from_wide(&first));
    assert_eq!(entry.attributes, 16);
    assert_eq!(offset, Some(next));
    let (entry, offset) = parse(&buffer, next).expect("last record");
    assert_eq!((entry.name, entry.attributes), (OsString::from("b"), 32));
    assert_eq!(offset, None);
}

#[test]
fn malformed_records_are_refused() {
    let end = NAME as u32 + 2;
    let malformed = [
        // An empty, odd or overlong name.
        record(0, 0, 0, &[0x61]),
        record(0, 0, 1, &[0x61]),
        record(0, 0, 4, &[0x61]),
        record(0, 0, u32::MAX, &[0x61]),
        // A next record that overlaps this one or starts outside the buffer.
        record(1, 0, 2, &[0x61]),
        record(end - 1, 0, 2, &[0x61]),
        record(end, 0, 2, &[0x61]),
        record(u32::MAX, 0, 2, &[0x61]),
    ];
    for buffer in malformed {
        assert_eq!(parse(&buffer, 0), None);
    }
    assert_eq!(parse(&[0; 8], 0), None);
    assert_eq!(parse(&[0; 8], 9), None);
}

#[test]
fn only_one_component_can_be_opened() {
    let folder = Folder::open(&std::env::temp_dir()).expect("temporary folder");
    for name in ["", ".", "..", "a\\b", "a/b", "a:b", "a\0"] {
        let error = folder.open_child(OsStr::new(name)).err().expect(name);
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let error = folder.open_file(OsStr::new(name)).expect_err(name);
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }
    let long = "a".repeat(40_000);
    let error = folder.open_child(OsStr::new(&long)).err();
    assert_eq!(
        error.map(|error| error.kind()),
        Some(io::ErrorKind::InvalidInput)
    );
}

#[test]
fn separate_handles_agree_on_a_folder() {
    let path = std::env::temp_dir();
    let identity = |path: &Path| Folder::open(path).and_then(|folder| folder.identity());
    let first = identity(&path).expect("temporary folder");
    assert_eq!(first, identity(&path).expect("same folder"));
    let parent = path.parent().expect("parent folder");
    assert_ne!(first, identity(parent).expect("another folder"));
}
