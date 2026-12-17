use pell_storage::inspection::{Span, read_page};
use std::fs::{self, File};
use std::io::{self, Write};

#[test]
fn inspection_preserves_original_bytes_and_positions() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("pell-inspection-{}", std::process::id()));
    let mut writer = File::create_new(&path)?;
    let mut file = File::open(&path)?;
    let empty = read_page(&mut file, 0, 4096)?;
    assert_eq!(empty.spans().next(), None);
    assert_eq!(empty.next_offset(), None);

    let input = b"\xef\xbb\xbf\\xFF\r\n\xff\0\xc2\x85\xc3\xa6!\xf0\x9f";
    writer.write_all(input)?;
    drop(writer);
    let page = read_page(&mut file, 0, 4096)?;
    assert_eq!(
        page.spans().collect::<Vec<_>>(),
        [
            (0, Span::Text("\u{feff}\\xFF\r\n")),
            (9, Span::Raw(b"\xff")),
            (10, Span::Raw(b"\0")),
            (11, Span::Raw(b"\xc2\x85")),
            (13, Span::Text("æ!")),
            (16, Span::Raw(b"\xf0\x9f")),
        ]
    );
    assert_eq!(page.next_offset(), None);

    let interior = read_page(&mut file, 14, 4)?;
    assert_eq!(
        interior.spans().collect::<Vec<_>>(),
        [
            (14, Span::Raw(b"\xa6")),
            (15, Span::Text("!")),
            (16, Span::Raw(b"\xf0\x9f")),
        ]
    );
    let beyond = read_page(&mut file, input.len() as u64 + 1, 4)?;
    assert_eq!(beyond.spans().next(), None);
    assert_eq!(beyond.next_offset(), None);
    drop(file);
    let after = fs::read(&path)?;
    fs::remove_file(path)?;
    assert_eq!(after, input);
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejects_a_nonregular_handle() -> io::Result<()> {
    let mut null = File::open("/dev/null")?;
    assert!(read_page(&mut null, 0, 4096).is_err());
    Ok(())
}
