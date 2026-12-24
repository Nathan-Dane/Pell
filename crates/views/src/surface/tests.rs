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
