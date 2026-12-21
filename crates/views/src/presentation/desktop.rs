//! Source outline labels and their UTF-8 navigation targets.
pub fn headings(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    text.split_inclusive('\n').filter_map(move |line| {
        let start = offset;
        offset += line.len();
        let body = line.trim_end();
        let heading = body.trim_start_matches('#');
        let depth = body.len() - heading.len();
        let name = heading.strip_prefix(' ')?.trim();
        ((1..=6).contains(&depth) && !name.is_empty()).then_some((start, name))
    })
}

#[test]
fn outline_keeps_native_newlines_and_utf8_offsets() {
    let src = "# Ø\r\nnot a heading\n## Second\n#tag\n";
    assert_eq!(
        headings(src).collect::<Vec<_>>(),
        vec![(0, "Ø"), (src.find("##").expect("heading"), "Second")]
    );
}
