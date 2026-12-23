#![cfg(feature = "test-support")]

use pell_actions::Session;
use pell_actions::files::{
    ByteSource, PageReader, ReadError, Script, SourceSpan, TextCheck, Unsafe, UnsafeKind,
};
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn same_logical_prefix_different_page_boundaries() {
    let mut prefix = vec![b'a'; 8191];
    prefix.push(0xf0);
    for (tail, crossing) in [([0x9f, 0x8c, 0xb1], true), ([0x9f, 0x8c, 0], false)] {
        let mut input = prefix.clone();
        input.extend_from_slice(&tail);
        input.resize(131073, b'x');
        let script = Script::new(input.len() as u64, move |offset, count| {
            let at = offset as usize;
            Ok(input[at..at + count].to_vec())
        });
        let mut pages = PageReader::scripted(script.clone());
        let held = pages.held().expect("held");
        let opening = held.opening().expect("opening");
        assert_eq!(opening.len, 131073);
        assert!(opening.window.more);
        assert_eq!(&*opening.window.bytes, prefix);
        let mut check = TextCheck::default();
        check.push(&opening.window.bytes).expect("unfinished");
        let page = pages.page(0).expect("cached");
        assert!(page.more && page.editable.is_none());
        let mut expected = vec![SourceSpan::Text("a".repeat(8191))];
        if !crossing {
            expected.push(SourceSpan::Raw(vec![0xf0]));
        }
        assert_eq!(page.spans, expected);
        assert_eq!(script.requests(), [(0, 8195)]);
        let source = ByteSource::Windows(held.clone());
        let next = source.window(8192).expect("next");
        assert_eq!(&next.bytes[..3], tail);
        let result = check.push(&next.bytes);
        assert_eq!(
            result,
            if crossing {
                Ok(())
            } else {
                Err(Unsafe {
                    at: 8191,
                    kind: UnsafeKind::InvalidUtf8,
                })
            }
        );
        for i in 2..8 {
            let window = held.window(i * 8192).expect("window");
            assert_eq!(window.offset, i * 8192);
            assert_eq!(window.bytes.len(), 8192);
        }
        let requests = script.requests();
        assert_eq!(requests.len(), 8);
        assert_eq!(requests.iter().map(|(_, n)| n).sum::<usize>(), 65536 + 3);
        assert_eq!(requests[7], (57344, 8192));
        let next = pages.page(1).expect("second page");
        assert_eq!(next.offset, if crossing { 8191 } else { 8192 });
        assert_eq!(held.generation(), pages.held().expect("same").generation());
    }
}

#[test]
fn complete_opening_reuses_the_read_even_for_late_unsafe_bytes() {
    for unsafe_at in [None, Some(65535), Some(65536), Some(65537), Some(131071)] {
        let script = Script::new(131072, move |_, _| {
            let mut input = vec![b'a'; 131072];
            if let Some(at) = unsafe_at {
                input[at] = 0;
            }
            Ok(input)
        });
        let mut reader = PageReader::scripted(script.clone());
        let opening = reader.opening().expect("complete");
        assert!(!opening.window.more);
        let mut check = TextCheck::default();
        let result = check
            .push(&opening.window.bytes)
            .and_then(|_| check.finish());
        assert_eq!(
            result.err(),
            unsafe_at.map(|at| Unsafe {
                at: at as u64,
                kind: UnsafeKind::Nul
            })
        );
        let page = reader.page(0).expect("derived");
        assert_eq!(page.editable.is_some(), unsafe_at.is_none());
        assert_eq!(page.more, unsafe_at.is_some());
        assert_eq!(script.requests(), [(0, 131073)]);
    }
}

#[test]
fn session_bytes_include_one_prefix_and_can_split_scalars() {
    let body = format!("\u{feff}{}🌱z", "a".repeat(8185));
    let session = Session::new(body.clone());
    let prefix = "\u{feff}".as_bytes();
    let source = ByteSource::Session {
        text: session.capture().expect("capture"),
        prefix,
    };
    let expected = [prefix, body.as_bytes()].concat();
    for at in [0, 1, 2, 3, 8191, 8192, 8193, 8194, 8195, 8196, 8197] {
        let window = source.window(at as u64).expect("slice");
        let end = (at + 8192).min(expected.len());
        assert_eq!(&*window.bytes, &expected[at.min(end)..end]);
        assert_eq!(window.more, end < expected.len());
    }
    assert_eq!(source.session_range(3..6), Some(0..3));
    assert_eq!(source.session_range(8191..8195), Some(8188..8192));
    assert_eq!(source.session_range(0..3), None);
    assert_eq!(source.session_range(8192..8195), None);
    assert_eq!(source.session_range(3..u64::MAX), None);
}

#[test]
fn delayed_windows_do_not_hold_up_other_offsets_or_reuse_generations() {
    let (start, started) = mpsc::channel();
    let (resume, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let script = Script::new(20000, move |at, count| {
        if at == 8192 {
            start.send(()).expect("started");
            wait.lock()
                .expect("wait")
                .recv_timeout(Duration::from_secs(5))
                .expect("released");
        }
        Ok(vec![b'x'; count.min(20000 - at as usize)])
    });
    let mut reader = PageReader::scripted(script.clone());
    let held = reader.held().expect("held");
    let old = held.generation();
    let job = std::thread::spawn(move || held.window(8192));
    started
        .recv_timeout(Duration::from_secs(5))
        .expect("started");
    assert_eq!(
        reader
            .held()
            .expect("held")
            .window(16384)
            .expect("tail")
            .bytes
            .len(),
        3616
    );
    let new = PageReader::scripted(script.clone()).held().expect("reopen");
    assert_ne!(old, new.generation());
    assert_eq!(script.requests(), [(8192, 8192), (16384, 3617)]);
    resume.send(()).expect("release");
    assert_eq!(job.join().expect("joined").expect("read").offset, 8192);
}

#[test]
fn failures_and_short_reads_are_not_empty_successes() {
    let script = Script::new(30000, |at, _| match at {
        0 => Err(ReadError::Failed),
        8192 => Err(ReadError::Changed),
        16384 => Ok(vec![0; 7]),
        _ => Err(ReadError::Unsupported),
    });
    let mut pages = PageReader::scripted(script.clone());
    assert_eq!(pages.opening().expect_err("io"), ReadError::Failed);
    let held = pages.held().expect("held");
    assert_eq!(held.window(8192).expect_err("changed"), ReadError::Changed);
    assert_eq!(held.window(16384).expect_err("short"), ReadError::Changed);
    assert_eq!(
        held.window(24576).expect_err("unsupported"),
        ReadError::Unsupported
    );
    assert_eq!(
        script.requests(),
        [(0, 30001), (8192, 8192), (16384, 8192), (24576, 5425)]
    );
}

#[test]
fn empty_opening_needs_one_eof_request_and_no_page_reread() {
    let script = Script::new(0, |_, _| Ok(Vec::new()));
    let mut pages = PageReader::scripted(script.clone());
    let opening = pages.opening().expect("verified empty");
    assert!(opening.window.bytes.is_empty());
    assert!(!opening.window.more);
    let page = pages.page(0).expect("reuse empty opening");
    assert_eq!(page.editable, Some((b"".as_slice(), String::new())));
    assert_eq!(script.requests(), [(0, 1)]);
}
