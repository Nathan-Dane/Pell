use pell_format_csv::DEFAULT;

#[test]
fn metadata_matches_defaults() {
    let manifest = include_str!("../format.toml")
        .parse::<toml::Table>()
        .expect("valid format manifest");
    assert_eq!(manifest["id"].as_str(), Some(DEFAULT.format.id));
    let extensions: Vec<_> = manifest["extensions"]
        .as_array()
        .expect("extension list")
        .iter()
        .map(|extension| extension.as_str().expect("extension text"))
        .collect();
    assert_eq!(extensions, DEFAULT.format.extensions);
    let sample = include_bytes!("../fixtures/sample.csv");
    assert_eq!(sample[2], DEFAULT.delimiter);
}
