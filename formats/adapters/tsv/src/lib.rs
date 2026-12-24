//! TSV defaults for the shared tabular family.

pub const DEFAULT: pell_format_tabular::Delimited = pell_format_tabular::Delimited {
    format: pell_format_core::Format {
        id: "tsv",
        extensions: &["tsv"],
    },
    delimiter: b'\t',
    quote: Some(b'"'),
    alternates: &[],
};
