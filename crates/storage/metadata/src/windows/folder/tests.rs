use super::*;
use windows_sys::Win32::Storage::FileSystem::FILE_ID_128;

const NAME: usize = offset_of!(FILE_FULL_DIR_INFO, FileName);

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
    }
    let long = "a".repeat(40_000);
    let error = folder.open_child(OsStr::new(&long)).err();
    assert_eq!(
        error.map(|error| error.kind()),
        Some(io::ErrorKind::InvalidInput)
    );
}

#[test]
fn identity_uses_the_volume_and_all_128_bits() {
    let identity = |volume: u64, low: u64, high: u64| {
        let mut bytes = [0; 16];
        bytes[..8].copy_from_slice(&low.to_le_bytes());
        bytes[8..].copy_from_slice(&high.to_le_bytes());
        FolderIdentity::new(&FILE_ID_INFO {
            VolumeSerialNumber: volume,
            FileId: FILE_ID_128 { Identifier: bytes },
        })
    };
    let first = identity(1, 7, 0).expect("identity");
    assert_eq!(first, identity(1, 7, 0).expect("same folder"));
    // ReFS can give two live folders the same low half.
    assert_ne!(first, identity(1, 7, 1).expect("other high half"));
    assert_ne!(first, identity(1, 8, 0).expect("other low half"));
    assert_ne!(first, identity((1 << 32) | 1, 7, 0).expect("other volume"));

    for missing in [0, u64::MAX] {
        let error = identity(1, missing, missing).expect_err("no identifier");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
    }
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
