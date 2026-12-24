mod support;

use pell_actions::{EDITABLE_LIMIT, files::UnsafeKind};
use pell_views::{
    operations::FileSource,
    presentation::{
        Presenter, SourceCommand,
        files::{Files, Opened},
    },
    surface::{Builtin, Display, PLAIN_TEXT, Raw, Shown, resolve},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use support::{job, receipt};

const FORMATS: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT)];
const NOTE: &str = "\u{feff}a,b\r\n港,2\r";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!("pell-recognition-{name}-{}", std::process::id()));
        fs::create_dir(&path).expect("new folder");
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn open(path: &Path, formats: &'static [Builtin]) -> Presenter {
    let Some(Opened::Editable(p)) = Files::native(formats).open(path.to_owned()) else {
        panic!("expected editable source");
    };
    p
}

fn format(p: &Presenter) -> String {
    let [format, ..] = p.file_facts().expect("file details");
    format.value
}

#[test]
fn only_a_registered_final_extension_identifies_plain_text() {
    let dir = Folder::new("names");
    for name in [
        "notes.txt",
        "Notes.TXT",
        "notes.xyz",
        "notes",
        ".txt",
        "a.txt.bak",
    ] {
        let path = dir.0.join(name);
        fs::write(&path, NOTE).expect("write fixture");
        for formats in [FORMATS, &[]] {
            let known = !formats.is_empty() && matches!(name, "notes.txt" | "Notes.TXT");
            assert_eq!(
                resolve(&path, formats),
                known.then_some(Builtin::Plain(&PLAIN_TEXT))
            );
            let p = open(&path, formats);
            assert_eq!(
                format(&p),
                if known {
                    "Plain text"
                } else {
                    "Unknown file type"
                }
            );
            assert_eq!(p.source_input().expect("source").text, &NOTE[3..]);
            assert_eq!(p.draft().expect("draft").text(), NOTE);
            assert!(!p.file_identity().expect("file").modified);
            assert_eq!(fs::read(&path).expect("unchanged"), NOTE.as_bytes());
        }
    }
}

#[cfg(unix)]
#[test]
fn non_utf8_stem_does_not_hide_the_extension() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let path = Path::new(OsStr::from_bytes(b"\xff.TxT"));
    assert_eq!(resolve(path, FORMATS), Some(Builtin::Plain(&PLAIN_TEXT)));
    assert_eq!(
        resolve(Path::new(OsStr::from_bytes(b"note.\xff")), FORMATS),
        None
    );
}

#[test]
fn unsafe_opening_never_claims_plain_text_even_when_the_first_page_looks_safe() {
    let dir = Folder::new("bytes");
    let mut late = vec![b'x'; 9000];
    late.push(0xff);
    for (bytes, kind, reason) in [
        (vec![0], UnsafeKind::Nul, "NUL"),
        (vec![0xff], UnsafeKind::InvalidUtf8, "invalid UTF-8"),
        (vec![0xe2, 0x82], UnsafeKind::InvalidUtf8, "invalid UTF-8"),
        (vec![1], UnsafeKind::Control, "control character"),
        (b"\xff\xfea\0".to_vec(), UnsafeKind::Utf16, "UTF-16"),
        (b"\xfe\xff\0a".to_vec(), UnsafeKind::Utf16, "UTF-16"),
        (b"\xff\xfe\0\0".to_vec(), UnsafeKind::Utf32, "UTF-32"),
        (b"\0\0\xfe\xff".to_vec(), UnsafeKind::Utf32, "UTF-32"),
        (late, UnsafeKind::InvalidUtf8, "invalid UTF-8"),
    ] {
        for name in ["notes.txt", "notes.csv", "notes.tsv", "notes"] {
            let path = dir.0.join(name);
            fs::write(&path, &bytes).expect("fixture");
            let Some(Opened::ReadOnly(i)) = Files::native(FORMATS).open(path.clone()) else {
                panic!("expected read-only bytes")
            };
            let shown = i.shown().expect("loaded");
            assert_eq!(shown.display, Display::Bytes);
            assert!(shown.recognized.is_none());
            assert_eq!(i.content_reasons().raw, Some(Raw::Unsafe(kind)));
            assert_eq!(i.file_facts()[0].value, "Not determined");
            assert!(i.file_facts()[4].value.contains(reason));
            assert!(i.present().edit_copy.is_none());
            assert_eq!(fs::read(&path).expect("unchanged"), bytes);
        }
    }
}

#[test]
fn large_text_keeps_its_page_and_status_with_or_without_recognition() {
    let dir = Folder::new("large");
    let path = dir.0.join("notes.txt");
    fs::write(&path, vec![b'x'; EDITABLE_LIMIT + 1]).expect("fixture");
    for formats in [FORMATS, &[]] {
        let Some(Opened::ReadOnly(i)) = Files::native(formats).open(path.clone()) else {
            panic!("expected pages")
        };
        assert_eq!(
            i.shown(),
            Some(Shown {
                display: Display::Text,
                reason: None,
                recognized: formats.first().copied(),
                offered: &[Display::Text],
            })
        );
        assert_eq!(i.present().status, "Byte offsets 0–8191");
        assert_eq!(
            i.file_facts()[0].value,
            if formats.is_empty() {
                "Unknown file type"
            } else {
                "Plain text"
            }
        );
    }
}

#[test]
fn save_as_refreshes_both_format_hints_only_when_the_receipt_is_accepted() {
    use pell_format_core::Format;

    const TYPES: &[Builtin] = &[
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
    const TEXT: &str = "Plain text";
    const CSV: &str = "Plain text · CSV by extension only";
    const TSV: &str = "Plain text · TSV by extension only";

    fn check(p: &Presenter, [file, document]: [&str; 2]) {
        assert_eq!(format(p), file);
        let row = p
            .document_facts()
            .expect("document details")
            .into_iter()
            .flat_map(|group| group.facts)
            .find(|fact| fact.id == "file-format")
            .expect("format row");
        assert_eq!(row.value, document);
    }

    let dir = Folder::new("hints");
    let path = dir.0.join("original.xyz");
    fs::write(&path, NOTE).expect("fixture");
    let mut p = open(&path, TYPES);
    let mut before = ["Unknown file type", TEXT];
    for (name, after) in [
        ("first.CSV", [CSV, CSV]),
        ("second.tsv", [TSV, TSV]),
        ("third.txt", [TEXT, TEXT]),
        ("last.xyz", ["Unknown file type", TEXT]),
    ] {
        let target = dir.0.join(name);
        let path = target.to_str().expect("test path");
        let delivery = job(1, FileSource::Document(&p), true, path).execute(Files::native(TYPES));
        let saved = receipt(delivery, 1, path, &p);
        check(&p, before);
        assert!(saved.record(&mut p));
        check(&p, after);
        assert_eq!(fs::read(target).expect("saved"), NOTE.as_bytes());
        before = after;
    }
}

#[test]
fn only_the_accepted_save_changes_recognition_and_history_survives() {
    let dir = Folder::new("save");
    let path = dir.0.join("notes.xyz");
    fs::write(&path, NOTE).expect("fixture");
    let mut p = open(&path, FORMATS);
    p.insert_source(&p.source_input().expect("source"), None, "edit")
        .expect("insert");
    let edited = p.draft().expect("edited").text().to_owned();
    for (name, before, after) in [
        ("new.txt", "Unknown file type", "Plain text"),
        ("again.xyz", "Plain text", "Unknown file type"),
    ] {
        let target = dir.0.join(name);
        let name = target.to_str().expect("test path");
        let delivery = job(1, FileSource::Document(&p), true, name).execute(Files::native(FORMATS));
        let saved = receipt(delivery, 1, name, &p);
        assert_eq!(format(&p), before);
        assert!(saved.record(&mut p));
        assert_eq!(format(&p), after);
        assert_eq!(fs::read(target).expect("saved"), edited.as_bytes());
    }
    p.source_command(&p.source_input().expect("source"), SourceCommand::Undo)
        .expect("undo");
    assert_eq!(p.draft().expect("restored").text(), NOTE);
    assert_eq!(fs::read(path).expect("original"), NOTE.as_bytes());
}
