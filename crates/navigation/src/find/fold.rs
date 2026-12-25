//! The comparison key for case-insensitive Find.
//!
//! Two scalars are equal under Unicode simple case folding (CaseFolding.txt
//! statuses C and S, without the Turkic T entries) exactly when their keys are
//! equal. The key is a representative of that class, not the folded scalar
//! CaseFolding names: for Cherokee it is lowercase where CaseFolding picks
//! uppercase. Never expose it as "the case fold".
//!
//! `std` supplies the case mappings, so no table ships with Pell. Single-scalar
//! uppercase followed by single-scalar lowercase reproduces simple folding
//! except for the entries handled explicitly below. The test pins the Unicode
//! version these exceptions were checked against.

/// One scalar to one scalar, idempotent, so equal keys form an equivalence.
pub(super) fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    match c {
        // Only a Turkic entry exists, which this mode excludes.
        'ı' => return c,
        // Simple folding pairs these, but their uppercase mappings expand.
        '\u{1FD3}' => return '\u{390}',
        '\u{1FE3}' => return '\u{3B0}',
        '\u{FB05}' => return '\u{FB06}',
        '\u{1DF95}' => return 'ß',
        _ => {}
    }
    let mut upper = c.to_uppercase();
    let base = match (upper.next(), upper.next()) {
        (Some(single), None) => single,
        _ => c,
    };
    single_lowercase(base)
        .or_else(|| single_lowercase(c))
        .unwrap_or(c)
}

fn single_lowercase(c: char) -> Option<char> {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => Some(single),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn exceptions_were_checked_against_this_unicode_version() {
        assert_eq!(
            char::UNICODE_VERSION,
            (18, 0, 0),
            "std's case mappings changed. For the new version, compare the \
             classes `fold` induces over every scalar with CaseFolding.txt \
             statuses C and S (Turkic T excluded), adjust the exceptions in \
             `fold` until no class differs, extend `classes_follow_simple_folding` \
             with any new exception, then update this pin."
        );
    }

    #[test]
    fn key_is_idempotent_for_every_scalar() {
        for c in (0..=u32::from(char::MAX)).filter_map(char::from_u32) {
            let key = fold(c);
            assert_eq!(fold(key), key, "U+{:04X}", u32::from(c));
        }
    }

    fn same(class: &[char]) {
        for &c in class {
            assert_eq!(fold(c), fold(class[0]), "{class:?} at {c:?}");
        }
    }

    fn apart(a: char, b: char) {
        assert_ne!(fold(a), fold(b), "{a:?} {b:?}");
    }

    #[test]
    fn classes_follow_simple_folding() {
        same(&['K', 'k', '\u{212A}']);
        same(&['S', 's', 'ſ']);
        same(&['Σ', 'σ', 'ς']);
        same(&['ß', 'ẞ', '\u{1DF95}']);
        same(&['\u{390}', '\u{1FD3}']);
        same(&['\u{3B0}', '\u{1FE3}']);
        same(&['\u{FB05}', '\u{FB06}']);
        same(&['I', 'i']);
        same(&['Θ', 'θ', 'ϑ', 'ϴ']);
        same(&['Ⱥ', 'ⱥ']);
        same(&['Ω', 'ω', '\u{2126}']);
        same(&['Å', 'å', '\u{212B}']);
        same(&['𐐀', '𐐨']);
        same(&['Ꭰ', 'ꭰ']);
        same(&['Ǆ', 'ǅ', 'ǆ']);
        same(&['Ṡ', 'ṡ', 'ẛ']);
        same(&['Ι', 'ι', '\u{345}', '\u{1FBE}']);
        same(&['µ', 'Μ', 'μ']);
        apart('ı', 'i');
        apart('ı', 'I');
        apart('İ', 'i');
        apart('İ', 'I');
        apart('ß', 's');
        apart('\u{3AC}', '\u{1F71}');
        apart('é', 'e');
    }
}
