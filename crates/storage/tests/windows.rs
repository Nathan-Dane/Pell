use pell_storage::inspection::{Failure, Reader, TextCheck, Unsafe, UnsafeKind::*, WINDOW};
use std::fs::{self, File};
use std::io;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::SystemTime;

#[test]
fn windows_join_and_opening_keeps_even_unsafe_bytes() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("input");
    for len in [0, 1, 8191, 8192, 8193, 131071, 131072, 131073] {
        let input: Vec<_> = (0..=255u8).cycle().take(len).collect();
        fs::write(&path, &input)?;
        let mut reader = Reader::open(&path).expect("open");
        let opening = reader.opening().expect("opening");
        let large = len > 131072;
        assert_eq!(opening.len, len as u64);
        assert_eq!(opening.window.offset, 0);
        assert_eq!(opening.window.more, large);
        assert_eq!(
            &*opening.window.bytes,
            if large { &input[..8192] } else { &input }
        );
        let mut joined = Vec::new();
        loop {
            let at = joined.len();
            let window = reader.window(at as u64).expect("window");
            assert_eq!(window.offset, at as u64);
            assert_eq!(window.bytes.len(), WINDOW.min(len - at));
            joined.extend_from_slice(&window.bytes);
            if !window.more {
                break;
            }
        }
        assert_eq!(joined, input);
        assert!(reader.window(u64::MAX).expect("past EOF").bytes.is_empty());
        let first = reader.page(0).expect("page");
        assert_eq!(first.next_offset(), (len > 8192).then_some(8192));
        assert_eq!(first.editable_copy().is_some(), len == 0);
    }
    Ok(())
}

#[test]
fn safety_reports_the_first_unsafe_lead_at_every_split() {
    for (input, expected) in [
        (b"".as_slice(), None),
        ("\u{feff}a\t日\r\n🌱".as_bytes(), None),
        (b"ab\0\xff", Some((2, Nul))),
        (b"ab\x7f\0", Some((2, Control))),
        ("日\u{85}x".as_bytes(), Some((3, Control))),
        (b"a\xc2\x85\xff", Some((1, Control))),
        (b"abc\xf0\x9f", Some((3, InvalidUtf8))),
        (b"a\xf0\x9f\0", Some((1, InvalidUtf8))),
        (b"a\xed\xa0\x80", Some((1, InvalidUtf8))),
        (b"\xff", Some((0, InvalidUtf8))),
        (b"\xfe\xff\0", Some((0, Utf16))),
        (b"\xff\xfe", Some((0, Utf16))),
        (b"\xff\xfe\0", Some((0, Utf16))),
        (b"\xff\xfe\0\0", Some((0, Utf32))),
        (b"\0\0\xfe\xff", Some((0, Utf32))),
        (b"\0\0\xfe", Some((0, Nul))),
        (b"x\xff\xfe\0\0", Some((1, InvalidUtf8))),
    ] {
        let expected = expected
            .map(|(at, kind)| Unsafe { at, kind })
            .map_or(Ok(()), Err);
        for i in 0..=input.len() {
            for j in i..=input.len() {
                let mut check = TextCheck::default();
                let result = [&input[..i], &input[i..j], &input[j..]]
                    .into_iter()
                    .try_for_each(|part| check.push(part))
                    .and_then(|_| check.finish());
                assert_eq!(result, expected, "{input:?} at {i}, {j}");
            }
        }
    }
}

#[test]
fn bytewise_admission_matches_complete_text_policy() {
    for input in (0..=255u8)
        .map(|byte| vec![byte])
        .chain((0..=255u8).map(|byte| vec![0xc2, byte]))
    {
        let safe =
            std::str::from_utf8(&input).is_ok_and(|s| !s.contains(pell_document::is_raw_control));
        let mut check = TextCheck::default();
        let result = input
            .chunks(1)
            .try_for_each(|part| check.push(part))
            .and_then(|_| check.finish());
        assert_eq!(result.is_ok(), safe, "{input:?}");
    }
}

#[test]
fn cutoffs_keep_partial_scalars_until_verified_eof() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("crossing");
    for edge in [8192, 65536, 131072] {
        for split in 1..=3 {
            let at = edge - split;
            let mut input = vec![b'a'; at];
            input.extend_from_slice("🌱".as_bytes());
            fs::write(&path, &input)?;
            let reader = Reader::open(&path).expect("open");
            let mut check = TextCheck::default();
            for offset in (0..edge).step_by(WINDOW) {
                let window = reader.window(offset as u64).expect("window");
                assert_eq!(&*window.bytes, &input[offset..offset + WINDOW]);
                check.push(&window.bytes).expect("unfinished");
            }
            check
                .push(&reader.window(edge as u64).expect("tail").bytes)
                .expect("completed");
            check.finish().expect("safe");
            let mut cut = TextCheck::default();
            cut.push(&input[..edge]).expect("incomplete");
            assert_eq!(
                cut.finish(),
                Err(Unsafe {
                    at: at as u64,
                    kind: InvalidUtf8
                })
            );
        }
    }
    Ok(())
}

#[test]
fn replacement_and_unlink_stay_on_the_held_file() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("name");
    let old = dir.path().join("old");
    fs::write(&path, vec![b'a'; 16384])?;
    let reader = Reader::open(&path).expect("open");
    reader.window(0).expect("first");
    fs::rename(&path, &old)?;
    fs::write(&path, vec![b'b'; 16384])?;
    assert_eq!(reader.window(8192).expect("original").bytes[0], b'a');
    fs::remove_file(old)?;
    assert_eq!(reader.window(8192).expect("unlinked").bytes[0], b'a');
    assert_eq!(
        Reader::open(&path)
            .expect("replacement")
            .window(8192)
            .expect("new")
            .bytes[0],
        b'b'
    );
    Ok(())
}

#[test]
fn growth_and_shrink_invalidate_windows_and_pending_page() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("file");
    let file = File::create(&path)?;
    for size in [131074, 8192] {
        file.set_len(131073)?;
        let mut reader = Reader::open(&path).expect("open");
        reader.opening().expect("first");
        file.set_len(size)?;
        assert!(matches!(reader.window(8192), Err(Failure::Changed)));
        assert!(matches!(reader.page(0), Err(Failure::Changed)));
    }
    Ok(())
}

#[test]
fn changed_during_read_and_early_eof_never_publish() {
    let size = Arc::new(AtomicU64::new(9000));
    let before = size.clone();
    let reader = Reader::from_source(
        move || Ok((before.load(Ordering::Relaxed), SystemTime::UNIX_EPOCH)),
        move |_, bytes| {
            size.store(9001, Ordering::Relaxed);
            Ok(bytes.len())
        },
    )
    .expect("open");
    assert!(matches!(reader.window(0), Err(Failure::Changed)));
    let reader = Reader::from_source(
        || Ok((9000, SystemTime::UNIX_EPOCH)),
        |_, _| Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
    )
    .expect("open");
    assert!(matches!(reader.opening(), Err(Failure::Changed)));
}

// Seeking past EOF on Windows does not create a sparse file by default.
#[cfg(unix)]
#[test]
fn sparse_offsets_stay_wide() -> io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut file = tempfile::NamedTempFile::new()?;
    let at = (1u64 << 32) + 77;
    file.seek(SeekFrom::Start(at))?;
    file.write_all(b"tail")?;
    let reader = Reader::open(file.path()).expect("open");
    assert_eq!(reader.opening().expect("opening").len, at + 4);
    let tail = reader.window(at).expect("last");
    assert_eq!(tail.offset, at);
    assert_eq!(&*tail.bytes, b"tail");
    assert!(!tail.more);
    Ok(())
}

#[test]
fn understated_lengths_cannot_admit_an_empty_file_or_a_prefix() {
    for len in [0, 3, 8192, 131072] {
        let mut reader = Reader::from_source(
            move || Ok((len, SystemTime::UNIX_EPOCH)),
            move |offset, bytes| {
                assert_eq!(offset, 0);
                assert_eq!(bytes.len(), len as usize + 1);
                bytes.fill(b'a');
                Ok(bytes.len())
            },
        )
        .expect("open");
        assert!(matches!(reader.opening(), Err(Failure::Changed)));
        assert!(matches!(reader.page(0), Err(Failure::Changed)));
    }
}

#[test]
fn errors_reading_a_zero_length_handle_are_not_eof() {
    let mut reader = Reader::from_source(
        || Ok((0, SystemTime::UNIX_EPOCH)),
        |_, bytes| {
            assert_eq!(bytes.len(), 1);
            Err(io::Error::from(io::ErrorKind::PermissionDenied).into())
        },
    )
    .expect("open");
    assert!(
        matches!(reader.opening(), Err(Failure::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied)
    );
    assert!(
        matches!(reader.page(0), Err(Failure::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied)
    );
    assert!(
        matches!(reader.window(0), Err(Failure::Io(e)) if e.kind() == io::ErrorKind::PermissionDenied)
    );
}
