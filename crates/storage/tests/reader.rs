use pell_storage::inspection::{Failure, Reader, Span, read_page};
use std::fs::{self, File};
use std::io::{self, Write};

#[test]
fn only_a_complete_stamped_first_page_can_be_copied() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("pell-admission-{}", std::process::id()));
    let mut writer = File::create_new(&path)?;
    let input = "a".repeat(8192);
    writer.write_all(input.as_bytes())?;
    let raw = read_page(&mut File::open(&path)?, 0, 8192)?;
    assert!(raw.editable_copy().is_none());

    let mut reader = Reader::open(&path).expect("regular file");
    let first = reader.page(0).expect("exact window");
    writer.write_all(b"\xff")?;
    assert!(matches!(reader.page(0), Err(Failure::Changed)));
    let (prefix, body) = first.editable_copy().expect("original page");
    assert!(prefix.is_empty());
    assert_eq!(body, input);
    drop(reader);
    drop(writer);

    let mut reader = Reader::open(&path).expect("raw byte after the first window");
    assert!(reader.page(0).expect("partial").editable_copy().is_none());
    let last = reader.page(1).expect("later page");
    assert_eq!(last.next_offset(), None);
    assert!(last.editable_copy().is_none());
    assert_eq!(
        last.spans().collect::<Vec<_>>(),
        [(8192, Span::Raw(b"\xff"))]
    );
    drop(reader);
    fs::remove_file(path)
}

#[test]
fn editable_copy_separates_one_bom_and_refuses_raw_spans() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("pell-prefix-{}", std::process::id()));
    let bom = "\u{feff}".as_bytes();
    for (input, expected) in [
        (b"".as_slice(), Some((b"".as_slice(), ""))),
        (bom, Some((bom, ""))),
        (
            "\u{feff}\u{feff}\t日".as_bytes(),
            Some((bom, "\u{feff}\t日")),
        ),
        (b"text\xf0\x9f", None),
        (b"text\0", None),
        (b"text\xc2\x85", None),
    ] {
        File::create_new(&path)?.write_all(input)?;
        let page = Reader::open(&path)
            .expect("regular file")
            .page(0)
            .expect("inspection");
        fs::remove_file(&path)?;
        assert_eq!(
            page.editable_copy(),
            expected.map(|(prefix, body)| (prefix, body.to_owned()))
        );
    }
    Ok(())
}

#[test]
fn rejects_directories_before_opening() {
    assert!(matches!(
        Reader::open(&std::env::temp_dir()),
        Err(Failure::Unsupported)
    ));
}

#[test]
fn overlapping_windows_match_in_both_directions_and_stop_on_change() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("pell-window-{}", std::process::id()));
    let mut writer = File::create_new(&path)?;
    // Cuts fall both inside and between four-byte scalars.
    let seedlings = "🌱".repeat(6199);
    let input = [b"\xef\xbb\xbf\xffa".as_slice(), seedlings.as_bytes()].concat();
    writer.write_all(&input)?;
    let mut reader = Reader::open(&path).expect("regular file");
    let mut offsets = vec![0];
    while let Some(next) = reader
        .page(offsets.len() as u64 - 1)
        .expect("page")
        .next_offset()
    {
        offsets.push(next);
    }
    offsets.push(input.len() as u64);
    assert_eq!(offsets, [0, 8189, 16381, 24569, 24801]);
    for (index, pair) in offsets.windows(2).enumerate().rev() {
        let page = reader.page(index as u64).expect("back");
        let bytes = &input[pair[0] as usize..pair[1] as usize];
        let spans = page.spans().collect::<Vec<_>>();
        if index == 0 {
            let text = std::str::from_utf8(&bytes[4..]).expect("first page after the raw byte");
            assert_eq!(
                spans,
                [
                    (0, Span::Text("\u{feff}")),
                    (3, Span::Raw(b"\xff")),
                    (4, Span::Text(text)),
                ]
            );
        } else {
            let text = std::str::from_utf8(bytes).expect("later pages contain whole UTF-8 scalars");
            assert_eq!(spans, [(pair[0], Span::Text(text))]);
        }
    }
    writer.set_len(0)?;
    assert!(matches!(reader.page(0), Err(Failure::Changed)));
    drop(reader);
    drop(writer);
    fs::remove_file(path)
}
