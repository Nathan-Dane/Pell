mod support;

use pell_actions::{EDITABLE_LIMIT, OpenId, files::Fixture};
use pell_format_core::Format;
use pell_format_tabular::{Delimited, Weakness};
use pell_views::{
    operations::FileSource,
    presentation::{
        Presenter,
        files::{CheckedFiles, Files, Opened, ReadOnlyReason},
    },
    surface::{
        Builtin, ContentKey, ContentReasons, Display, DisplayReason, PLAIN_TEXT, table::TableState,
    },
};
use std::{fs, io, path::PathBuf};

const CSV: Builtin = Builtin::Delimited(&Delimited {
    format: Format {
        id: "csv",
        extensions: &["csv"],
    },
    delimiter: b',',
    quote: Some(b'"'),
    alternates: b";",
});
const TSV: Builtin = Builtin::Delimited(&Delimited {
    format: Format {
        id: "tsv",
        extensions: &["tsv"],
    },
    delimiter: b'\t',
    quote: Some(b'"'),
    alternates: &[],
});
const FORMATS: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT), CSV, TSV];

struct Folder(PathBuf);
impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .expect("temporary folder")
            .join(format!("pell-table-{name}-{}", std::process::id()));
        fs::create_dir(&path).expect("new folder");
        Self(path)
    }

    fn open(&self, name: &str, bytes: &[u8], writable: bool) -> Opened {
        let path = self.0.join(name);
        fs::write(&path, bytes).expect("fixture");
        let mut files = Files::native(FORMATS);
        if !writable {
            files.checked = CheckedFiles::Fixture(Fixture {
                same_destination: |_, _| unreachable!(),
                same_object: |_, _| unreachable!(),
                probe: |_| Err(io::ErrorKind::PermissionDenied.into()),
                create: |_, _| unreachable!(),
                replace: |_, _, _| unreachable!(),
            });
        }
        let opened = files.open(path.clone()).expect("readable");
        assert_eq!(fs::read(path).expect("unchanged"), bytes);
        opened
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn check_format(p: &Presenter, expected: &str) {
    assert_eq!(p.file_facts().expect("file details")[0].value, expected);
    let format = p
        .document_facts()
        .expect("document details")
        .into_iter()
        .flat_map(|group| group.facts)
        .find(|fact| fact.id == "file-format")
        .expect("format");
    assert_eq!(format.value, expected);
}

#[test]
fn confirmed_format_follows_the_file_across_views_and_access_modes() {
    let dir = Folder::new("facts");
    for (name, text, expected) in [
        ("rows.csv", "a,b\n1,2", "CSV table"),
        ("rows.tsv", "a\tb\n1\t2", "TSV table"),
    ] {
        let Opened::ReadOnly(i) = dir.open(name, text.as_bytes(), false) else {
            panic!("inspection")
        };
        assert_eq!(i.file_facts()[0].value, expected);
        let Opened::Editable(mut p) = dir.open(name, text.as_bytes(), true) else {
            panic!("editor")
        };
        check_format(&p, expected);
        let source = p.present().view_destination().expect("Source");
        p.activate(source.activation.expect("enabled"));
        assert!(p.source_input().is_some());
        check_format(&p, expected);
    }
}

#[test]
fn save_as_keeps_confirmation_only_for_the_matching_descriptor() {
    let dir = Folder::new("save-facts");
    let Opened::Editable(mut p) = dir.open("rows.csv", b"a,b\n1,2", true) else {
        panic!("editor")
    };
    for (name, expected) in [
        ("copy.csv", "CSV table"),
        ("copy.tsv", "Plain text · TSV by extension only"),
        ("copy.txt", "Plain text"),
    ] {
        let target = dir.0.join(name);
        let path = target.to_str().expect("fixture path");
        let job = support::job(1, FileSource::Document(&p), true, path);
        let saved = support::receipt(job.execute(Files::native(FORMATS)), 1, path, &p);
        assert!(saved.record(&mut p));
        check_format(&p, expected);
    }
}

/// Every offered display must be reachable, and no others. Read-only input has
/// no view command, so it reaches only the display it opened with.
fn assert_offers_are_reachable(opened: Opened) {
    let shown = match &opened {
        Opened::Editable(p) => p.shown(),
        Opened::ReadOnly(i) => i.shown(),
    }
    .expect("display");
    let mut reached = vec![shown.display];
    if let Opened::Editable(mut p) = opened {
        while let Some(control) = p.present().view_destination() {
            let action = control.activation.expect("enabled");
            assert!(p.accepts_document_intent(action));
            p.activate(action);
            let display = p.shown().expect("switched").display;
            if reached.contains(&display) {
                break;
            }
            reached.push(display);
        }
    }
    assert_eq!(shown.offered, reached);
}

#[test]
fn the_same_complete_index_opens_with_and_without_write_access() {
    let dir = Folder::new("access");
    let id = OpenId::new();
    for (name, entry, separator) in [
        ("A.CsV", CSV, ','),
        ("b.csv", CSV, ';'),
        ("c.tsv", TSV, '\t'),
    ] {
        // Only the alternate delimiter needs consistent widths throughout.
        let last = if separator == ';' { "x;y" } else { "x" };
        let text = format!("\u{feff}港{separator}0042\r\n\"a\nb\"{separator}3\r\n{last}\n");
        for writable in [false, true] {
            let opened = dir.open(name, text.as_bytes(), writable);
            let (shown, grid) = match &opened {
                Opened::Editable(p) => {
                    assert!(writable);
                    assert_eq!(p.draft().expect("draft").text(), text);
                    assert!(!p.file_identity().expect("file").modified);
                    assert!(p.source_input().is_none());
                    assert!(p.present().undo.activation.is_none());
                    (p.shown(), p.table(id))
                }
                Opened::ReadOnly(i) => {
                    assert!(!writable);
                    assert_eq!(i.access_reason(), Some(ReadOnlyReason::NotWritable));
                    assert_eq!(i.content_reasons(), ContentReasons::default());
                    assert!(i.present().edit_copy.is_some());
                    (i.shown(), i.table(id))
                }
            };
            let shown = shown.expect("first display");
            assert_eq!(shown.display, Display::Table);
            let offered: &[Display] = if writable {
                &[Display::Table, Display::Text]
            } else {
                &[Display::Table]
            };
            assert_eq!(shown.offered, offered);
            assert_eq!(shown.recognized, Some(entry));
            assert_eq!(shown.reason, None);
            let grid = grid.expect("index delivered on open");
            assert_eq!(grid.index_key().dialect.delimiter, separator as u8);
            assert_eq!(grid.index_key().open, id);
            assert_eq!(
                matches!(grid.index_key().content, ContentKey::Session(_)),
                writable
            );
            assert_eq!(
                matches!(grid.index_key().content, ContentKey::File(_)),
                !writable
            );
            assert_eq!(grid.index().state(), TableState::Complete);
            assert_eq!(grid.index().records(), 3);
            let window = grid.width_sample(grid.surface_key()).expect("sample");
            assert_eq!(window.cell(0, 0).expect("first").range, Some(3..6));
            assert_eq!(window.cell(0, 1).expect("second").value, "0042");
            assert_eq!(window.cell(1, 0).expect("quoted").value, "a\nb");
            assert_offers_are_reachable(opened);
        }
    }
}

#[test]
fn weak_evidence_keeps_its_reason_through_both_probe_results() {
    let dir = Folder::new("weak");
    for (name, text, reason) in [
        ("one.csv", "one", DisplayReason::Weak(Weakness::OneField)),
        (
            "uneven.csv",
            "a;b\n1;2\nx\n",
            DisplayReason::Weak(Weakness::OneField),
        ),
        ("empty.tsv", "", DisplayReason::Weak(Weakness::Empty)),
        ("decimal.csv", "a;b\n1,5;2,5", DisplayReason::Ambiguous),
        (
            "open.tsv",
            "a\tb\n\"missing",
            DisplayReason::Weak(Weakness::Unclosed),
        ),
        (
            "late.csv",
            &format!("a,b\n{}\n\"open", "a".repeat(65536)),
            DisplayReason::Weak(Weakness::Unclosed),
        ),
        (
            "wide.csv",
            &",".repeat(4096),
            DisplayReason::Weak(Weakness::Limit),
        ),
    ] {
        for writable in [false, true] {
            let opened = dir.open(name, text.as_bytes(), writable);
            let hint = if name.ends_with(".csv") {
                "CSV by extension only"
            } else {
                "TSV by extension only"
            };
            let shown = match &opened {
                Opened::Editable(p) => {
                    assert!(writable);
                    check_format(p, &format!("Plain text · {hint}"));
                    assert_eq!(p.source_input().expect("source").text, text);
                    p.shown()
                }
                Opened::ReadOnly(i) => {
                    assert!(!writable);
                    assert_eq!(i.file_facts()[0].value, hint);
                    assert_eq!(i.access_reason(), Some(ReadOnlyReason::NotWritable));
                    assert_eq!(i.content_reasons(), ContentReasons::default());
                    i.shown()
                }
            }
            .expect("display");
            assert_eq!(shown.display, Display::Text);
            assert_eq!(shown.reason, Some(reason));
            assert_eq!(shown.offered, &[Display::Text]);
            assert_offers_are_reachable(opened);
        }
    }
}

#[test]
fn only_safe_complete_delimited_openings_are_candidates() {
    let dir = Folder::new("selection");
    assert!(
        Files::native(FORMATS)
            .open(dir.0.join("missing.csv"))
            .is_none()
    );
    for name in ["notes.txt", "notes", "notes.other"] {
        let Opened::Editable(p) = dir.open(name, b"a,b\n", true) else {
            panic!("text")
        };
        let shown = p.shown().expect("display");
        assert_eq!(shown.offered, &[Display::Text]);
        assert_eq!(
            shown.recognized,
            (name == "notes.txt").then_some(FORMATS[0])
        );
    }
    let mut late = b"a,b\n".repeat(20000);
    late.push(0xff);
    let mut large = b"a,b\n".repeat(EDITABLE_LIMIT / 4 + 1);
    for bytes in [&late, &large] {
        let Opened::ReadOnly(i) = dir.open("data.csv", bytes, false) else {
            panic!("inspection")
        };
        assert_eq!(i.access_reason(), None);
        assert!(i.table(OpenId::new()).is_none());
        let shown = i.shown().expect("display");
        assert_eq!(i.file_facts()[0].value, "CSV by extension only");
        if bytes.len() > EDITABLE_LIMIT {
            assert!(i.content_reasons().oversized);
            assert_eq!(shown.offered, &[Display::Text]);
        } else {
            assert!(i.content_reasons().raw.is_some());
            assert_eq!(shown.recognized, None);
            assert_eq!(shown.offered, &[Display::Bytes]);
        }
    }
    large[0] = 0;
    let Opened::ReadOnly(i) = dir.open("data.tsv", &large, false) else {
        panic!("bytes")
    };
    assert!(i.content_reasons().oversized && i.content_reasons().raw.is_some());
    assert_eq!(i.access_reason(), None);
}
