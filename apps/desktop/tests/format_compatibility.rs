//! File compatibility cases for the CSV and TSV descriptors, driven through the
//! same desktop entry as `format_contract.rs`. These tests register the
//! descriptors directly, for test purposes only, and assert nothing about which
//! formats the shipped Desktop registers or about other tests. Each case runs
//! once per adapter. Weakness reasons, scanner grammar and layout are covered
//! below this level, so these cases only pin what a person can observe in a
//! file.

use pell_actions::{EDITABLE_LIMIT, OpenId, files::UnsafeKind};
use pell_views::{
    operations::{FileCompletion, FileLifecycle},
    presentation::{
        Presenter,
        files::{Files, Opened},
    },
    surface::{Builtin, Display, DisplayReason, PLAIN_TEXT, Raw},
    window::{Screen, WindowSessions},
};
use std::{fs, io, path::PathBuf};

const CSV: Builtin = Builtin::Delimited(&pell_format_csv::DEFAULT);
const TSV: Builtin = Builtin::Delimited(&pell_format_tsv::DEFAULT);
const FORMATS: &[Builtin] = &[Builtin::Plain(&PLAIN_TEXT), CSV, TSV];

/// The shared cases: file name, adapter and separator for each real descriptor.
const ADAPTERS: [(&str, Builtin, char); 2] = [("rows.csv", CSV, ','), ("rows.tsv", TSV, '\t')];

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> io::Result<Self> {
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-format-compat-{name}-{}", std::process::id()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)?;
        }
        #[cfg(not(unix))]
        fs::create_dir(&path)?;
        Ok(Self(path))
    }

    fn write(&self, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
        let path = self.0.join(name);
        fs::write(&path, bytes)?;
        Ok(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn editor(window: &mut WindowSessions) -> &mut Presenter {
    let Some(Screen::Example(p)) = window.active_mut() else {
        panic!("expected editable file")
    };
    p
}

/// Delimited text sized to exactly `len` bytes, one two-field record per four bytes.
fn sized(separator: char, len: usize) -> Vec<u8> {
    format!("x{separator}y\n").repeat(len / 4).into_bytes()
}

#[test]
fn the_128_kib_limit_is_inclusive_for_tables_and_one_byte_more_is_inspection() -> io::Result<()> {
    let dir = Folder::new("limit")?;
    for (name, adapter, separator) in ADAPTERS {
        let exact = sized(separator, EDITABLE_LIMIT);
        assert_eq!(exact.len(), EDITABLE_LIMIT);
        let path = dir.write(name, &exact)?;
        let Some(Opened::Editable(p)) = Files::native(FORMATS).open(path.clone()) else {
            panic!("exactly 128 KiB must stay editable")
        };
        let shown = p.shown().expect("display");
        assert_eq!(shown.recognized, Some(adapter));
        assert_eq!(shown.display, Display::Table);
        assert_eq!(shown.offered, &[Display::Table, Display::Text]);
        assert!(p.table(OpenId::new()).is_some());
        assert_eq!(p.draft().expect("draft").text().len(), EDITABLE_LIMIT);
        assert!(!p.file_identity().expect("file").modified);

        // The extra byte is a valid final record, so only the size refuses the table.
        let mut over = exact.clone();
        over.push(b'z');
        let path = dir.write(name, &over)?;
        let Some(Opened::ReadOnly(i)) = Files::native(FORMATS).open(path.clone()) else {
            panic!("one byte over 128 KiB must be inspection")
        };
        assert_eq!(i.access_reason(), None);
        assert!(i.content_reasons().oversized);
        assert_eq!(i.content_reasons().raw, None);
        assert!(i.table(OpenId::new()).is_none());
        let shown = i.shown().expect("display");
        assert_eq!(shown.display, Display::Text);
        assert_eq!(shown.offered, &[Display::Text]);
        assert!(i.present().edit_copy.is_none());
        assert_eq!(fs::read(&path)?, over);
    }
    Ok(())
}

#[test]
fn only_the_final_registered_extension_gives_delimited_text_a_table() -> io::Result<()> {
    let dir = Folder::new("inert")?;
    for (_, adapter, separator) in ADAPTERS {
        let confident = format!("a{separator}b\n1{separator}2\n3{separator}4\n");
        let exact = String::from_utf8(sized(separator, EDITABLE_LIMIT)).expect("ASCII");
        for text in [&confident, &exact] {
            // Names the adapters must never claim, including one with an unsafe stem.
            for name in [
                "notes.txt",
                "NOTES.TXT",
                "notes",
                ".csv",
                ".tsv",
                "rows.csv.bak",
                "rows.tsv.txt",
                "rows.csv.",
                "rows.other",
            ] {
                let path = dir.write(name, text.as_bytes())?;
                let Some(Opened::Editable(p)) = Files::native(FORMATS).open(path.clone()) else {
                    panic!("{name}: expected editable text")
                };
                let shown = p.shown().expect("display");
                let plain = name.to_ascii_lowercase().ends_with(".txt");
                assert_eq!(shown.recognized, plain.then_some(FORMATS[0]), "{name}");
                assert_ne!(shown.recognized, Some(adapter), "{name}");
                assert_eq!(shown.display, Display::Text, "{name}");
                assert_eq!(shown.offered, &[Display::Text], "{name}");
                assert_eq!(shown.reason, None, "{name}");
                assert!(p.table(OpenId::new()).is_none(), "{name}");
                assert_eq!(p.draft().expect("draft").text(), text.as_str());
                assert!(!p.file_identity().expect("file").modified);
                assert_eq!(fs::read(&path)?, text.as_bytes());
            }
        }
    }
    // An unregistered build leaves the same names as unknown text.
    let path = dir.write("rows.csv", b"a,b\n1,2\n3,4\n")?;
    let Some(Opened::Editable(p)) = Files::native(&[]).open(path) else {
        panic!("expected editable text")
    };
    let shown = p.shown().expect("display");
    assert_eq!((shown.recognized, shown.display), (None, Display::Text));
    assert!(p.table(OpenId::new()).is_none());
    Ok(())
}

#[test]
fn unsafe_bytes_stay_raw_inspection_for_both_registered_adapters() -> io::Result<()> {
    let dir = Folder::new("unsafe")?;
    let mut late = sized(',', 70_000);
    late.push(0xff);
    let mut bom_nul = b"\xef\xbb\xbfa,b\n1,2\n".to_vec();
    bom_nul.push(0);
    for (bytes, kind) in [
        (b"a,b\n1,\0\n".to_vec(), UnsafeKind::Nul),
        (bom_nul, UnsafeKind::Nul),
        (b"a,b\n1,\xff\n".to_vec(), UnsafeKind::InvalidUtf8),
        (b"a,b\n1,\xe2\x82".to_vec(), UnsafeKind::InvalidUtf8),
        (b"a,b\n1,\x01\n".to_vec(), UnsafeKind::Control),
        (b"\xff\xfea\0,\0b\0".to_vec(), UnsafeKind::Utf16),
        (b"\xff\xfe\0\0a\0\0\0".to_vec(), UnsafeKind::Utf32),
        (late, UnsafeKind::InvalidUtf8),
    ] {
        for (name, _, _) in ADAPTERS {
            let path = dir.write(name, &bytes)?;
            let Some(Opened::ReadOnly(i)) = Files::native(FORMATS).open(path.clone()) else {
                panic!("expected read-only bytes")
            };
            let shown = i.shown().expect("display");
            assert_eq!(shown.display, Display::Bytes, "{name}");
            assert_eq!(shown.offered, &[Display::Bytes], "{name}");
            assert!(shown.recognized.is_none(), "{name}");
            assert_eq!(i.content_reasons().raw, Some(Raw::Unsafe(kind)), "{name}");
            assert!(i.table(OpenId::new()).is_none());
            assert!(i.present().edit_copy.is_none());
            assert_eq!(fs::read(&path)?, bytes);
        }
    }
    Ok(())
}

#[test]
fn mixed_endings_quotes_and_a_final_terminator_open_as_one_table() -> io::Result<()> {
    let dir = Folder::new("grammar")?;
    for (name, adapter, s) in ADAPTERS {
        // CR, CRLF and LF end records. Quoted CR and doubled quotes stay in their cells.
        let text = format!("\u{feff}a{s}b\r1{s}\"x\"\"y\"\r\n\"p\rq\"{s}\nlast{s}z\r");
        let path = dir.write(name, text.as_bytes())?;
        let Some(Opened::Editable(p)) = Files::native(FORMATS).open(path.clone()) else {
            panic!("expected editable table")
        };
        let shown = p.shown().expect("display");
        assert_eq!(
            (shown.recognized, shown.display),
            (Some(adapter), Display::Table)
        );
        assert_eq!(shown.reason, None);
        let id = OpenId::new();
        let grid = p.table(id).expect("table");
        assert_eq!(grid.index().records(), 4);
        let window = grid.width_sample(grid.surface_key()).expect("sample");
        assert_eq!(window.cell(1, 1).expect("doubled quote").value, "x\"y");
        assert_eq!(window.cell(2, 0).expect("quoted CR").value, "p\rq");
        assert_eq!(window.cell(3, 1).expect("final record").value, "z");
        assert_eq!(p.draft().expect("draft").text(), text);
        assert!(!p.file_identity().expect("file").modified);
        assert_eq!(fs::read(&path)?, text.as_bytes());
    }
    Ok(())
}

#[test]
fn weak_and_ambiguous_files_keep_their_reason_and_save_only_the_edit() -> io::Result<()> {
    let dir = Folder::new("weak")?;
    // Each file is one adapter's weak case, including the other adapter's grammar.
    // The flag marks the one ambiguous file. Reason variants are covered in the family.
    for (name, text, ambiguous) in [
        ("a.csv", "a,b;c", true),
        ("b.csv", "\u{feff}a\tb\r1\t2\n", false),
        ("c.tsv", "a,b\n1,2\r\n", false),
        ("d.tsv", "\u{feff}a\tb\r\n1\t\"open\r", false),
    ] {
        let path = dir.write(name, text.as_bytes())?;
        let files = Files::native(FORMATS);
        let Some(opened) = files.open(path.clone()) else {
            panic!("{name}: expected a file")
        };
        let mut window = WindowSessions::new(opened.into());
        let id = window.active_id().expect("tab");
        let p = editor(&mut window);
        let shown = p.shown().expect("display");
        assert_eq!(shown.display, Display::Text, "{name}");
        match shown.reason {
            Some(DisplayReason::Ambiguous) => assert!(ambiguous, "{name}"),
            Some(DisplayReason::Weak(_)) => assert!(!ambiguous, "{name}"),
            other => panic!("{name}: expected a weak reason, got {other:?}"),
        }
        assert_eq!(shown.offered, &[Display::Text], "{name}");
        assert!(p.table(OpenId::new()).is_none());
        assert!(p.present().view_destination().is_none(), "{name}");
        assert_eq!(p.draft().expect("draft").text(), text);
        assert!(!p.file_identity().expect("file").modified);

        // Append one character in Source. Everything else must keep its bytes.
        let input = p.source_capture().expect("source");
        let end = p.source_input().expect("source").text.len();
        p.insert_source(&input, Some(end..end), "!")
            .expect("append");
        assert!(p.file_identity().expect("file").modified);
        let expected = format!("{text}!");
        assert_eq!(p.draft().expect("draft").text(), expected);
        assert_eq!(fs::read(&path)?, text.as_bytes(), "{name}: before Save");

        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let job = flow.start_save(window.file_source()).expect("save");
        let write = window.start_write(&mut flow, job).expect("writer");
        assert!(matches!(
            window.deliver_write(&mut flow, write.execute(files)),
            Some((owner, FileCompletion::Saved)) if owner == id
        ));
        assert_eq!(fs::read(&path)?, expected.as_bytes(), "{name}");
        assert!(!window.active().expect("saved tab").dirty());
    }
    Ok(())
}
