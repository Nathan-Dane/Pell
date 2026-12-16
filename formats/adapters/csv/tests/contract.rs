use pell_format_csv::DEFAULT;

#[test]
fn metadata_matches_defaults() {
    let manifest = include_str!("../format.toml")
        .parse::<toml::Table>()
        .expect("valid format manifest");
    assert_eq!(manifest["id"].as_str(), Some(DEFAULT.format.id));
    assert_eq!(
        manifest["extensions"][0].as_str(),
        Some(DEFAULT.format.extensions[0])
    );
    let sample = include_bytes!("../fixtures/sample.csv");
    assert_eq!(sample[2], DEFAULT.delimiter);
}
