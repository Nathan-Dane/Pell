use pell_storage::inspection::{Failure, Reader, Span};
use std::fs::{self, File};
use std::io::{self, Write};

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
    let input = format!("a{}", "🌱".repeat(3100));
    writer.write_all(input.as_bytes())?;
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
    assert_eq!(offsets, [0, 4093, 8189, 12281, 12401]);
    for (index, pair) in offsets.windows(2).enumerate().rev() {
        let page = reader.page(index as u64).expect("back");
        let text = &input[pair[0] as usize..pair[1] as usize];
        assert_eq!(
            page.spans().collect::<Vec<_>>(),
            [(pair[0], Span::Text(text))]
        );
    }
    writer.set_len(0)?;
    assert!(matches!(reader.page(0), Err(Failure::Changed)));
    drop(reader);
    drop(writer);
    fs::remove_file(path)
}
