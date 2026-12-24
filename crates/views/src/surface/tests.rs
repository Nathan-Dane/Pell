use super::*;
use crate::presentation::{
    Inspection, SourceSpan,
    files::{CheckedFiles, Files, Opened},
};
use pell_actions::{
    EDITABLE_LIMIT,
    files::{Fixture, Script, UnsafeKind},
};
use pell_format_core::Format;
use std::{cell::RefCell, fs, io, path::PathBuf};

#[derive(Debug, Eq, PartialEq)]
pub struct TestBinary {
    pub(super) format: Format,
    magic: &'static [u8],
}

thread_local! {
    static RECEIVED: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

impl TestBinary {
    fn rows(&self, bytes: &[u8]) -> Vec<(std::ops::Range<usize>, String)> {
        let start = self.magic.len() + 8;
        bytes[start..]
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let at = start + index * 4;
                (at..at + 4, format!("{:02X}", record[0]))
            })
            .collect()
    }

    pub(super) fn confirm(&self, bytes: &[u8], len: u64) -> bool {
        RECEIVED.set(bytes.to_vec());
        let Some(header) = bytes
            .strip_prefix(self.magic)
            .and_then(|tail| tail.first_chunk::<8>())
        else {
            return false;
        };
        let count = u64::from_le_bytes(*header);
        let expected = count
            .checked_mul(4)
            .and_then(|size| size.checked_add(self.magic.len() as u64 + 8));
        (1..=1024).contains(&count) && expected == Some(len)
    }
}

const BINARY: TestBinary = TestBinary {
    format: Format {
        id: "records",
        extensions: &[],
    },
    magic: b"\0\xff\xc3(",
};
const TEXT: &[Builtin] = &[
    Builtin::Plain(&PLAIN_TEXT),
    Builtin::Plain(&Format {
        id: "csv",
        extensions: &["csv"],
    }),
    Builtin::Plain(&Format {
        id: "tsv",
        extensions: &["tsv"],
    }),
];
const ALL: &[Builtin] = &[TEXT[0], TEXT[1], TEXT[2], Builtin::Binary(&BINARY)];

fn files(formats: &'static [Builtin]) -> Files {
    Files {
        checked: CheckedFiles::Fixture(Fixture {
            same_destination: |_, _| unreachable!(),
            same_object: |_, _| unreachable!(),
            probe: |_| panic!("unexpected write probe"),
            create: |_, _| unreachable!(),
            replace: |_, _, _| unreachable!(),
        }),
        ..Files::native(formats)
    }
}

fn inspect(files: Files, path: PathBuf) -> Inspection {
    let Some(Opened::ReadOnly(inspection)) = files.open(path) else {
        panic!("expected read-only inspection");
    };
    inspection
}

fn records(count: u64, body: &[u8]) -> Vec<u8> {
    [BINARY.magic, &count.to_le_bytes(), body].concat()
}

#[test]
fn original_signature_precedes_text_and_name() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("pell-signature-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let bytes = records(2, b"abcd\xff\0xy");
    for name in ["file.txt", "file.csv", "file.tsv", "file"] {
        let path = dir.join(name);
        fs::write(&path, &bytes)?;
        RECEIVED.set(Vec::new());
        let binary = inspect(files(ALL), path.clone());
        assert_eq!(RECEIVED.take(), bytes);
        let shown = binary.shown().expect("display");
        assert_eq!(shown.recognized, Some(Builtin::Binary(&BINARY)));
        assert_eq!(shown.display, Display::Table);
        assert_eq!(shown.offered, &[Display::Table, Display::Bytes]);
        let view = binary.present();
        assert_eq!(view.spans, &[SourceSpan::Raw(bytes.clone())]);
        assert!(view.edit_copy.is_none());
        let [SourceSpan::Raw(raw)] = view.spans else {
            unreachable!()
        };
        assert_eq!(
            BINARY.rows(raw),
            [(12..16, "61".into()), (16..20, "FF".into())]
        );
        drop(binary);
        let fallback = inspect(files(TEXT), path.clone());
        assert_eq!(fallback.shown(), Some(Shown::BYTES));
        assert!(fallback.present().edit_copy.is_none());
        assert_eq!(fs::read(path)?, bytes);
    }
    let path = dir.join("file.txt");
    for invalid in [
        bytes[..7].to_vec(),
        bytes[..bytes.len() - 1].to_vec(),
        records(0, &[]),
        records(1025, &[0; 4100]),
        records(u64::MAX, &[]),
        records(1 << 62, &[]),
        records(1, b"too many"),
    ] {
        fs::write(&path, &invalid)?;
        let fallback = inspect(files(ALL), path.clone());
        assert_eq!(fallback.shown(), Some(Shown::BYTES));
        assert_eq!(fs::read(&path)?, invalid);
    }
    let mut large = vec![b'x'; EDITABLE_LIMIT + 1];
    fs::write(&path, &large)?;
    let oversized = inspect(files(ALL), path.clone());
    assert!(oversized.content_reasons().oversized);
    assert!(oversized.present().edit_copy.is_none());
    drop(oversized);
    large[0] = 0xff;
    fs::write(&path, &large)?;
    let both = inspect(files(ALL), path.clone());
    assert_eq!(both.shown(), Some(Shown::BYTES));
    assert!(both.content_reasons().oversized);
    drop(both);
    fs::remove_dir_all(dir)
}

#[test]
fn one_physical_request_keeps_lookahead_out_of_recognition() {
    for raw in [false, true] {
        let script = Script::new(EDITABLE_LIMIT as u64 + 1, move |_, size| {
            let mut bytes = vec![b'a'; size];
            bytes[8192..].fill(0xff);
            if raw {
                bytes[0] = 0;
            }
            Ok(bytes)
        });
        let mut inspection = Inspection::scripted(script.clone())
            .with_path("notes.txt".into())
            .with_formats(ALL);
        let read = inspection.take_read().expect("opening").execute();
        assert!(inspection.deliver(read));
        assert_eq!(script.requests(), [(0, 8195)]);
        let seen = RECEIVED.take();
        assert_eq!(seen.len(), 8192);
        assert_eq!(seen[8191], b'a');
        assert_eq!(
            inspection.content_reasons(),
            ContentReasons {
                raw: raw.then_some(Raw::Unsafe(UnsafeKind::Nul)),
                oversized: true
            }
        );
        let writing = &inspection.file_facts()[4].value;
        assert!(writing.contains("edit limit"));
        assert_eq!(writing.contains("NUL"), raw);
        assert!(inspection.present().edit_copy.is_none());
    }
}

#[test]
fn display_and_access_reasons_are_shown_independently() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("pell-ambiguous-{}.csv", std::process::id()));
    let mut disk = fs::File::create_new(&path)?;
    io::Write::write_all(&mut disk, b"a;b\n1,5;2,5")?;
    drop(disk);
    let mut files = files(ALL);
    let CheckedFiles::Fixture(ref mut checked) = files.checked else {
        unreachable!()
    };
    checked.probe = |_| Err(io::ErrorKind::PermissionDenied.into());
    let mut inspection = inspect(files, path.clone()).with_display_reason(DisplayReason::Ambiguous);
    assert_eq!(inspection.content_reasons(), ContentReasons::default());
    let view = inspection.present();
    assert!(view.reason.expect("display").contains("delimiter"));
    assert!(inspection.file_facts()[4].value.contains("not writable"));
    let copy = inspection
        .promote(view.edit_copy.expect("copy").0.activation.expect("intent"))
        .expect("copy");
    assert_eq!(
        copy.draft().expect("draft").text().as_bytes(),
        fs::read(&path)?
    );
    fs::remove_file(path)
}

fn large_text(bytes: Vec<u8>) -> Inspection {
    let script = Script::new(bytes.len() as u64, move |offset, size| {
        let start = offset as usize;
        Ok(bytes[start..start + size].to_vec())
    });
    let mut inspection = Inspection::scripted(script.clone())
        .with_path("notes.txt".into())
        .with_formats(ALL);
    let read = inspection.take_read().expect("opening").execute();
    assert!(inspection.deliver(read));
    assert_eq!(script.requests(), [(0, 8195)]);
    assert_eq!(inspection.shown(), Some(Shown::text(Some(TEXT[0]))));
    assert!(inspection.present().edit_copy.is_none());
    inspection
}

fn turn(inspection: &mut Inspection, direction: usize) {
    let action = inspection.present().navigation[direction]
        .activation
        .expect("page");
    inspection.activate(action);
    let read = inspection.take_read().expect("read").execute();
    assert!(inspection.deliver(read));
    assert!(inspection.present().edit_copy.is_none());
}

#[test]
fn paging_lookahead_cannot_decide_the_first_display() {
    for tail in [0xa9, 0xff] {
        let mut bytes = vec![b'a'; EDITABLE_LIMIT + 1];
        bytes[8191..8193].copy_from_slice(&[0xc3, tail]);
        let mut inspection = large_text(bytes.clone());
        let shown = inspection.shown();
        let mut first = vec![SourceSpan::Text("a".repeat(8191))];
        if tail == 0xff {
            first.push(SourceSpan::Raw(vec![0xc3]));
        }
        assert_eq!(inspection.present().spans, first);
        let mut recovered = Vec::new();
        for page in 0..2 {
            if page == 1 {
                turn(&mut inspection, 1);
            }
            for span in inspection.present().spans {
                recovered.extend_from_slice(match span {
                    SourceSpan::Text(text) => text.as_bytes(),
                    SourceSpan::Raw(raw) => raw,
                });
            }
        }
        assert_eq!(recovered, bytes[..16381]);
        assert_eq!(inspection.shown(), shown);
        assert_eq!(inspection.content_reasons().raw.is_some(), tail == 0xff);
    }
}

#[test]
fn later_raw_bytes_restrict_content_without_replacing_recognition() {
    let mut bytes = vec![b'a'; EDITABLE_LIMIT + 1];
    bytes[9000] = 0xff;
    let mut inspection = large_text(bytes);
    let shown = inspection.shown();
    assert_eq!(inspection.content_reasons().raw, None);
    turn(&mut inspection, 1);
    assert_eq!(inspection.shown(), shown);
    assert_eq!(inspection.present().spans[1], SourceSpan::Raw(vec![0xff]));
    assert_eq!(inspection.content_reasons().raw, Some(Raw::Bytes));
    turn(&mut inspection, 0);
    assert_eq!(inspection.shown(), shown);
    assert_eq!(
        inspection.present().spans,
        &[SourceSpan::Text("a".repeat(8192))]
    );
    assert_eq!(
        inspection.content_reasons(),
        ContentReasons {
            raw: Some(Raw::Bytes),
            oversized: true
        }
    );
    assert!(inspection.file_facts()[4].value.contains("raw bytes"));
}

#[test]
fn byte_rows_follow_page_tickets_but_keep_the_held_generation() {
    let mut bytes = vec![0xff; EDITABLE_LIMIT + 1];
    bytes[8191..8195].copy_from_slice("🦀".as_bytes());
    let script = Script::new(bytes.len() as u64, move |offset, size| {
        let start = offset as usize;
        Ok(bytes[start..start + size].to_vec())
    });
    let open = OpenId::new();
    let mut inspection = Inspection::scripted(script.clone());
    let read = inspection.take_read().expect("opening").execute();
    assert!(inspection.deliver(read));
    let first = inspection.surface_key(open).expect("first");
    assert!(matches!(first.content, ContentKey::File(_)));
    assert_eq!(script.requests(), [(0, 8195)]);
    let next = inspection.present().navigation[1].activation.expect("next");
    inspection.activate(next);
    assert!(inspection.surface_key(open).is_none());
    assert!(inspection.byte_rows(open, first, 8, 0..1).is_none());
    let read = inspection.take_read().expect("next page").execute();
    assert!(inspection.deliver(read));
    let second = inspection.surface_key(open).expect("second");
    assert_eq!(second.content, first.content);
    assert!(inspection.byte_rows(open, first, 8, 0..1).is_none());
    let rows = inspection.byte_rows(open, second, 8, 0..1).expect("row");
    assert_eq!(rows[0].offset, 8191);
    assert_eq!(
        rows[0].runs,
        [ByteRun::Text("🦀"), ByteRun::Raw(&[0xff; 4])]
    );
    turn(&mut inspection, 0);
    let back = inspection.surface_key(open).expect("first again");
    assert_eq!(back.content, first.content);
    assert!(inspection.byte_rows(open, first, 8, 0..1).is_none());
    assert!(inspection.byte_rows(open, second, 8, 0..1).is_none());
    let mut other = Inspection::scripted(script);
    let read = other.take_read().expect("another opening").execute();
    assert!(other.deliver(read));
    assert_ne!(
        other.surface_key(open).expect("other").content,
        first.content
    );
    assert!(other.byte_rows(open, back, 8, 0..1).is_none());
}
