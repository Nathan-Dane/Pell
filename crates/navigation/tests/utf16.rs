use pell_document::Rejection::InvalidRange;
use pell_navigation::utf16::IndexedText;

#[test]
fn conversions_match_every_scalar_and_reject_interior_offsets() {
    for text in [
        String::new(),
        "🌱".into(),
        "a".repeat(256),
        format!("{}🌱", "a".repeat(255)),
        format!(
            "{}🌱{}末{}",
            "a".repeat(255),
            "b".repeat(254),
            "ø🌱e\u{301}\r\n".repeat(100)
        ),
    ] {
        let indexed = IndexedText::new(&text);
        assert_eq!(indexed.as_str(), text);
        let mut units = 0;
        for (byte, ch) in text.char_indices() {
            let end = byte + ch.len_utf8();
            let next = units + ch.len_utf16();
            assert_eq!(indexed.byte_to_utf16(byte), Ok(units));
            assert_eq!(indexed.byte_range(units..next), Ok(byte..end));
            for interior in byte + 1..end {
                assert_eq!(indexed.byte_to_utf16(interior), Err(InvalidRange));
            }
            if ch.len_utf16() == 2 {
                assert_eq!(indexed.byte_range(units..units + 1), Err(InvalidRange));
                assert_eq!(indexed.byte_range(units + 1..next), Err(InvalidRange));
            }
            units = next;
        }
        let len = text.len();
        assert_eq!(indexed.len_utf16(), units);
        assert_eq!(indexed.byte_to_utf16(len), Ok(units));
        assert_eq!(indexed.byte_range(units..units), Ok(len..len));
        assert_eq!(indexed.byte_range(0..units), Ok(0..len));
        assert_eq!(indexed.byte_range(units + 1..units), Err(InvalidRange));
        assert_eq!(indexed.byte_range(0..usize::MAX), Err(InvalidRange));
        assert_eq!(indexed.byte_to_utf16(usize::MAX), Err(InvalidRange));
    }
}
