//! CSV defaults for the shared tabular family.

pub const DEFAULT: pell_format_tabular::Delimited = pell_format_tabular::Delimited {
    format: pell_format_core::Format {
        id: "csv",
        extensions: &["csv"],
    },
    delimiter: b',',
    quote: Some(b'"'),
    alternates: b";",
};
