use pell_document::{Document, Rejection, Revision, TextSnapshot};
use pell_navigation::find::{self, Case, Error, Found, Matches, POLL_BYTES};
use std::ops::Range;

type Check = Result<(), Error>;

// Most cases pin Exact mode through these. Case-insensitive cases call the
// engine with `Case::Insensitive` directly.
fn all(
    text: &TextSnapshot,
    needle: &str,
    limit: usize,
    cancelled: impl FnMut() -> bool,
) -> Result<Matches, Error> {
    find::all(text, needle, Case::Exact, limit, cancelled)
}

fn next(
    text: &TextSnapshot,
    needle: &str,
    from: usize,
    wrap: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<Found>, Error> {
    find::next(text, needle, Case::Exact, from, wrap, cancelled)
}

fn previous(
    text: &TextSnapshot,
    needle: &str,
    from: usize,
    wrap: bool,
    cancelled: impl FnMut() -> bool,
) -> Result<Option<Found>, Error> {
    find::previous(text, needle, Case::Exact, from, wrap, cancelled)
}

fn matches(text: &TextSnapshot, needle: &str) -> Result<Vec<Range<usize>>, Error> {
    Ok(all(text, needle, usize::MAX, || false)?.ranges)
}

fn oracle(haystack: &str, needle: &str) -> Vec<Range<usize>> {
    haystack
        .match_indices(needle)
        .map(|(at, s)| at..at + s.len())
        .collect()
}

/// A single-element expectation; Clippy rejects `[a..b]` as an array of one range.
fn one(start: usize, end: usize) -> Vec<Range<usize>> {
    std::iter::once(start..end).collect()
}

fn found(range: Range<usize>, wrapped: bool, revision: Revision) -> Option<Found> {
    Some(Found {
        revision,
        range,
        wrapped,
    })
}

/// Interior chunk boundaries as observed from the snapshot.
fn seams(text: &TextSnapshot) -> Result<Vec<usize>, Rejection> {
    let mut at = 0;
    let mut seams = Vec::new();
    for chunk in text.chunks(0..text.len_bytes())? {
        at += chunk.len();
        seams.push(at);
    }
    seams.pop();
    Ok(seams)
}

fn chunk_count(text: &TextSnapshot) -> Result<usize, Rejection> {
    Ok(text.chunks(0..text.len_bytes())?.count())
}

/// Plant `needle` at `at` in ASCII filler. Chunking depends on length alone
/// for same-width text, which the caller asserts by comparing seams.
fn planted(len: usize, at: usize, needle: &str) -> String {
    let mut text = "x".repeat(len);
    text.replace_range(at..at + needle.len(), needle);
    text
}

#[test]
fn matches_exactly_across_every_observed_seam_offset() -> Check {
    let filler = Document::new(&"x".repeat(13_000));
    let seams = seams(filler.content())?;
    assert!(seams.len() >= 2);
    for &seam in &seams {
        for before in 1..6 {
            let at = seam - before;
            let doc = Document::new(&planted(13_000, at, "abcdef"));
            assert_eq!(seams, self::seams(doc.content())?);
            assert_eq!(matches(doc.content(), "abcdef")?, one(at, at + 6));
        }
    }
    Ok(())
}

#[test]
fn restarts_after_a_partial_match_that_ends_at_a_seam() -> Check {
    let filler = Document::new(&"a".repeat(9000));
    let seam = seams(filler.content())?[0];
    let text = format!("{}ab", "a".repeat(seam - 1));
    let doc = Document::new(&text);
    assert_eq!(seams(doc.content())?[0], seam);
    assert_eq!(matches(doc.content(), "aab")?, one(seam - 2, seam + 1));
    Ok(())
}

#[test]
fn matches_a_needle_spanning_three_chunks() -> Check {
    let digits = "0123456789".repeat(2000);
    let text = format!("{}{digits}{}", "z".repeat(100), "z".repeat(100));
    let doc = Document::new(&text);
    assert!(chunk_count(doc.content())? >= 3);
    assert_eq!(matches(doc.content(), &digits)?, one(100, 20_100));
    Ok(())
}

#[test]
fn matches_multibyte_scalars_over_a_seam() -> Check {
    // Shifting the start by whole ASCII bytes moves where two-scalar matches
    // fall relative to the seams, so some fixture must straddle one.
    let mut straddled = 0;
    for shift in 0..6 {
        let text = format!("{}{}", "a".repeat(shift), "界".repeat(4000));
        let doc = Document::new(&text);
        let stream = matches(doc.content(), "界界")?;
        assert_eq!(stream, oracle(&text, "界界"));
        for seam in seams(doc.content())? {
            assert!(text.is_char_boundary(seam));
            if let Some(hit) = stream.iter().find(|r| r.start < seam && seam < r.end) {
                straddled += 1;
                let found = next(doc.content(), "界界", hit.start, false, || false)?;
                assert_eq!(found.map(|f| f.range), Some(hit.clone()));
                let found = previous(doc.content(), "界界", hit.end, false, || false)?;
                assert_eq!(found.map(|f| f.range), Some(hit.clone()));
            }
        }
    }
    assert!(straddled > 0, "no match straddled a seam");
    Ok(())
}

#[test]
fn crlf_split_by_a_seam_is_matched_byte_exactly() -> Check {
    let filler = Document::new(&"x".repeat(9000));
    let seam = seams(filler.content())?[0];
    let text = format!("{}\r\ny", "x".repeat(seam - 1));
    let doc = Document::new(&text);
    assert_eq!(seams(doc.content())?[0], seam);
    assert_eq!(matches(doc.content(), "\r\n")?, one(seam - 1, seam + 1));
    assert_eq!(matches(doc.content(), "\n")?, one(seam, seam + 1));
    assert_eq!(matches(doc.content(), "\r")?, one(seam - 1, seam));
    Ok(())
}

#[test]
fn all_equals_match_indices_on_a_long_mixed_fixture() -> Check {
    let text = "aø🌱b\r\n🌱c\ne\u{301}é aaaa\rab ab\r\n".repeat(400);
    let doc = Document::new(&text);
    assert!(chunk_count(doc.content())? > 2);
    for needle in [
        "🌱",
        "ø🌱",
        "\r\n",
        "\n",
        "\r",
        "aa",
        "aaa",
        "ab",
        "e",
        "e\u{301}",
        "\u{301}",
        "É",
        "b\r\n🌱c\ne",
        "ab ab\r\naø",
        "missing",
    ] {
        assert_eq!(
            matches(doc.content(), needle)?,
            oracle(&text, needle),
            "{needle:?}"
        );
    }
    Ok(())
}

#[test]
fn unicode_matches_are_exact_scalars() -> Check {
    let doc = Document::new("aø🌱b🌱c");
    let text = doc.content();
    assert_eq!(matches(text, "🌱")?, [3..7, 8..12]);
    assert_eq!(matches(text, "ø🌱")?, one(1, 7));
    assert_eq!(matches(text, "b🌱c")?, one(7, 13));
    let doc = Document::new("é e\u{301}");
    let text = doc.content();
    assert_eq!(matches(text, "é")?, one(0, 2));
    assert_eq!(matches(text, "e")?, one(3, 4));
    assert_eq!(matches(text, "e\u{301}")?, one(3, 6));
    assert_eq!(matches(text, "\u{301}")?, one(4, 6));
    assert!(matches(text, "É")?.is_empty());
    Ok(())
}

#[test]
fn terminators_match_only_their_own_bytes() -> Check {
    let doc = Document::new("one\r\ntwo\nthree\rfour");
    let text = doc.content();
    assert_eq!(matches(text, "\n")?, [4..5, 8..9]);
    assert_eq!(matches(text, "\r")?, [3..4, 14..15]);
    assert_eq!(matches(text, "\r\n")?, one(3, 5));
    assert_eq!(matches(text, "one\r\ntwo")?, one(0, 8));
    assert_eq!(matches(text, "two\nthree")?, one(5, 14));
    assert!(matches(text, "two\r\nthree")?.is_empty());
    assert_eq!(matches(text, "e\rf")?, one(13, 16));
    Ok(())
}

#[test]
fn empty_needle_and_empty_text_match_nothing() -> Check {
    let doc = Document::new("abc");
    let empty = Document::new("");
    let text = doc.content();
    assert_eq!(
        all(text, "", 5, || true)?,
        Matches {
            revision: text.revision(),
            ranges: vec![],
            more: false
        }
    );
    assert_eq!(next(text, "", 1, true, || true)?, None);
    assert_eq!(previous(text, "", 1, true, || true)?, None);
    assert!(matches(empty.content(), "a")?.is_empty());
    assert_eq!(next(empty.content(), "a", 0, true, || false)?, None);
    assert_eq!(previous(empty.content(), "a", 0, true, || false)?, None);
    assert!(matches(text, "abcd")?.is_empty());
    Ok(())
}

#[test]
fn overlap_follows_one_forward_stream_for_all_next_and_previous() -> Check {
    let doc = Document::new("aaaa");
    assert_eq!(matches(doc.content(), "aa")?, [0..2, 2..4]);
    let doc = Document::new("aaa");
    let (text, rev) = (doc.content(), doc.revision());
    assert_eq!(matches(text, "aa")?, one(0, 2));
    assert_eq!(
        previous(text, "aa", 3, false, || false)?,
        found(0..2, false, rev)
    );
    assert_eq!(
        previous(text, "aa", 2, false, || false)?,
        found(0..2, false, rev)
    );
    assert_eq!(previous(text, "aa", 1, false, || false)?, None);
    assert_eq!(
        next(text, "aa", 0, false, || false)?,
        found(0..2, false, rev)
    );
    assert_eq!(next(text, "aa", 1, false, || false)?, None);
    assert_eq!(next(text, "aa", 1, true, || false)?, found(0..2, true, rev));
    Ok(())
}

#[test]
fn next_and_previous_step_and_wrap() -> Check {
    let doc = Document::new("ab ab ab");
    let (t, rev) = (doc.content(), doc.revision());
    let n = |from, wrap| next(t, "ab", from, wrap, || false);
    assert_eq!(n(0, false)?, found(0..2, false, rev));
    assert_eq!(n(2, false)?, found(3..5, false, rev));
    assert_eq!(n(3, false)?, found(3..5, false, rev));
    assert_eq!(n(6, false)?, found(6..8, false, rev));
    assert_eq!(n(7, true)?, found(0..2, true, rev));
    assert_eq!(n(7, false)?, None);
    assert_eq!(n(8, true)?, found(0..2, true, rev));
    let p = |from, wrap| previous(t, "ab", from, wrap, || false);
    assert_eq!(p(8, false)?, found(6..8, false, rev));
    assert_eq!(p(6, false)?, found(3..5, false, rev));
    assert_eq!(p(5, false)?, found(3..5, false, rev));
    assert_eq!(p(4, false)?, found(0..2, false, rev));
    assert_eq!(p(2, false)?, found(0..2, false, rev));
    assert_eq!(p(1, true)?, found(6..8, true, rev));
    assert_eq!(p(1, false)?, None);
    assert_eq!(p(0, true)?, found(6..8, true, rev));
    let doc = Document::new("xabx");
    assert_eq!(
        next(doc.content(), "ab", 3, true, || false)?,
        found(1..3, true, doc.revision())
    );
    assert_eq!(
        previous(doc.content(), "ab", 1, true, || false)?,
        found(1..3, true, doc.revision())
    );
    assert_eq!(next(doc.content(), "q", 0, true, || false)?, None);
    assert_eq!(previous(doc.content(), "q", 4, true, || false)?, None);
    Ok(())
}

#[test]
fn next_and_previous_agree_with_all_across_seams() -> Check {
    let text = "ab".repeat(5000);
    let doc = Document::new(&text);
    let stream = matches(doc.content(), "abab")?;
    assert_eq!(stream.len(), 2500);
    for seam in seams(doc.content())? {
        let n = next(doc.content(), "abab", seam, false, || false)?.map(|f| f.range);
        assert_eq!(n, stream.iter().find(|r| r.start >= seam).cloned());
        let p = previous(doc.content(), "abab", seam, false, || false)?.map(|f| f.range);
        assert_eq!(p, stream.iter().rev().find(|r| r.end <= seam).cloned());
    }
    Ok(())
}

#[test]
fn invalid_from_is_rejected_before_any_search() {
    let doc = Document::new("aø🌱b");
    let text = doc.content();
    for from in [2, 4, 5, 6, 9, usize::MAX] {
        let rejected = Err(Error::Range(Rejection::InvalidRange));
        assert_eq!(next(text, "a", from, true, || true), rejected);
        assert_eq!(previous(text, "a", from, true, || true), rejected);
        assert_eq!(next(text, "", from, true, || false), rejected);
    }
    assert!(next(text, "a", 8, false, || false).is_ok());
    assert!(previous(text, "a", 8, false, || false).is_ok());
}

#[test]
fn limits_report_more_reliably_and_stop_scanning() -> Check {
    let doc = Document::new(&"ab".repeat(10_000));
    let t = doc.content();
    let stats = |limit| -> Result<(Vec<Range<usize>>, bool, usize), Error> {
        let mut polls = 0;
        let m = all(t, "ab", limit, || {
            polls += 1;
            false
        })?;
        Ok((m.ranges, m.more, polls))
    };
    let (ranges, more, polls) = stats(3)?;
    assert_eq!((ranges, more), (vec![0..2, 2..4, 4..6], true));
    let (_, _, full) = stats(usize::MAX)?;
    assert!(polls < full / 4, "{polls} of {full}");
    assert_eq!(stats(1)?.0, one(0, 2));
    assert!(stats(1)?.1);
    assert_eq!(stats(0)?.0, Vec::<Range<usize>>::new());
    assert!(stats(0)?.1);
    let m = all(t, "ab", 10_000, || false)?;
    assert_eq!((m.ranges.len(), m.more), (10_000, false));
    let small = Document::new("ab ab");
    let m = all(small.content(), "ab", 2, || false)?;
    assert_eq!((m.ranges, m.more), (vec![0..2, 3..5], false));
    let m = all(small.content(), "zz", 0, || false)?;
    assert_eq!((m.ranges.len(), m.more), (0, false));
    Ok(())
}

#[test]
fn cancellation_polls_within_chunks_and_returns_no_partial_result() -> Check {
    let doc = Document::new(&"ab".repeat(20_000));
    let t = doc.content();
    let mut total = 0;
    all(t, "ab", usize::MAX, || {
        total += 1;
        false
    })?;
    assert!(total >= t.len_bytes() / POLL_BYTES);
    assert!(total > chunk_count(t)?);
    for trip in [1, 2, total / 2, total] {
        let mut polls = 0;
        let cancel = || {
            polls += 1;
            polls == trip
        };
        assert_eq!(all(t, "ab", usize::MAX, cancel), Err(Error::Cancelled));
        assert_eq!(polls, trip);
        let mut polls = 0;
        let cancel = || {
            polls += 1;
            polls == trip
        };
        assert_eq!(next(t, "bb", 0, true, cancel), Err(Error::Cancelled));
        assert_eq!(polls, trip);
        let mut polls = 0;
        let cancel = || {
            polls += 1;
            polls == trip
        };
        assert_eq!(previous(t, "bb", 4, true, cancel), Err(Error::Cancelled));
        assert_eq!(polls, trip);
    }
    assert_eq!(
        all(Document::new("").content(), "a", 1, || true),
        Err(Error::Cancelled)
    );
    Ok(())
}

/// Run `search` with a callback that cancels on poll `trip`, returning the
/// result and the number of polls made.
fn cancel_on<T>(trip: usize, search: impl FnOnce(&mut dyn FnMut() -> bool) -> T) -> (T, usize) {
    let mut polls = 0;
    let mut cancel = || {
        polls += 1;
        polls == trip
    };
    let result = search(&mut cancel);
    (result, polls)
}

/// Polls made by a complete, uncancelled search.
fn full_polls(text: &TextSnapshot, needle: &str, case: Case) -> Result<usize, Error> {
    let mut polls = 0;
    find::all(text, needle, case, usize::MAX, || {
        polls += 1;
        false
    })?;
    Ok(polls)
}

/// Each case cancels at a poll that only exists if the named work is counted.
/// `lower` is the polls guaranteed without it, so `trip > lower` proves the
/// poll came from the work under test and the full run must exceed `trip`.
fn assert_cancels_beyond(text: &TextSnapshot, needle: &str, case: Case, lower: usize) -> Check {
    let full = full_polls(text, needle, case)?;
    assert!(full > lower + 1, "{full} polls, expected more than {lower}");
    let trip = lower + 1;
    for wrap in [false, true] {
        let (result, polls) = cancel_on(trip, |c| find::all(text, needle, case, usize::MAX, c));
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(polls, trip);
        let (result, polls) = cancel_on(trip, |c| find::next(text, needle, case, 0, wrap, c));
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(polls, trip);
        let (result, polls) = cancel_on(trip, |c| find::previous(text, needle, case, 0, wrap, c));
        assert_eq!(result, Err(Error::Cancelled));
        assert_eq!(polls, trip);
    }
    Ok(())
}

const LONG: usize = 100_000;

#[test]
fn cancellation_reaches_prefix_preparation_of_a_long_needle() -> Check {
    // No text byte matches, so scanning needs LONG units and no fallbacks.
    // Preparing a^LONG consumes LONG more units without any fallback.
    let needle = "a".repeat(LONG);
    let doc = Document::new(&"x".repeat(LONG));
    let scan_only = 1 + LONG / POLL_BYTES;
    assert_cancels_beyond(doc.content(), &needle, Case::Exact, scan_only)
}

#[test]
fn cancellation_reaches_fallback_chains_during_preparation() -> Check {
    // Preparing a^LONG b consumes LONG bytes, then one chain of LONG fallback
    // steps when b meets a^LONG. Scanning the text needs LONG + 1 units.
    let needle = format!("{}b", "a".repeat(LONG));
    let doc = Document::new(&"x".repeat(LONG + 1));
    let without_fallbacks = 1 + (2 * LONG + 2) / POLL_BYTES;
    assert_cancels_beyond(doc.content(), &needle, Case::Exact, without_fallbacks)
}

#[test]
fn cancellation_reaches_deep_fallback_chains_while_scanning() -> Check {
    // Scanning a^LONG c against a^LONG b climbs LONG states, then falls back
    // LONG steps at c. Preparation costs about 2 * LONG units either way.
    let needle = format!("{}b", "a".repeat(LONG));
    let doc = Document::new(&format!("{}c", "a".repeat(LONG)));
    let without_fallbacks = 1 + (3 * LONG + 3) / POLL_BYTES;
    assert_cancels_beyond(doc.content(), &needle, Case::Exact, without_fallbacks)
}

#[test]
fn long_prefix_search_still_matches_canonically() -> Check {
    let needle = format!("{}b", "a".repeat(5000));
    let text = format!("{}c{}b{needle}", "a".repeat(5000), "a".repeat(4999));
    let doc = Document::new(&text);
    assert_eq!(matches(doc.content(), &needle)?, oracle(&text, &needle));
    assert_eq!(matches(doc.content(), &needle)?.len(), 1);
    Ok(())
}

#[test]
fn retained_snapshots_report_their_own_revision() -> Check {
    let mut doc = Document::new("ab ab");
    let old = doc.content().clone();
    let first = all(&old, "ab", 9, || false)?;
    assert_eq!(
        (first.revision, first.ranges.clone()),
        (Revision(0), vec![0..2, 3..5])
    );
    doc.replace(doc.revision(), 0..0, "zz")?;
    let new = all(doc.content(), "ab", 9, || false)?;
    assert_eq!((new.revision, new.ranges), (Revision(1), vec![2..4, 5..7]));
    let again = all(&old, "ab", 9, || false)?;
    assert_eq!(again, first);
    doc.undo(doc.revision())?;
    let undone = all(doc.content(), "ab", 9, || false)?;
    assert_eq!(undone.ranges, first.ranges);
    assert_ne!(undone.revision, first.revision);
    assert_eq!(
        next(&old, "ab", 1, false, || false)?,
        found(3..5, false, Revision(0))
    );
    Ok(())
}

#[test]
fn searching_leaves_the_document_and_history_unchanged() -> Check {
    let mut doc = Document::new("one\r\ntwo ab ab");
    doc.replace(doc.revision(), 0..3, "uno")?;
    let (rev, undo, redo) = (doc.revision(), doc.can_undo(), doc.can_redo());
    let before = doc.content().clone();
    let t = doc.content();
    all(t, "ab", 1, || false)?;
    next(t, "two", 0, true, || false)?;
    previous(t, "ab", 6, true, || false)?;
    let _ = all(t, "ab", 1, || true);
    assert_eq!(doc.revision(), rev);
    assert_eq!((doc.can_undo(), doc.can_redo()), (undo, redo));
    assert_eq!(
        before.chunks(0..before.len_bytes())?.collect::<String>(),
        t.chunks(0..t.len_bytes())?.collect::<String>()
    );
    assert_eq!(
        t.chunks(0..t.len_bytes())?.collect::<String>(),
        "uno\r\ntwo ab ab"
    );
    Ok(())
}

// Case-insensitive mode.

fn folded(text: &TextSnapshot, needle: &str) -> Result<Vec<Range<usize>>, Error> {
    Ok(find::all(text, needle, Case::Insensitive, usize::MAX, || false)?.ranges)
}

fn folded_in(text: &str, needle: &str) -> Result<Vec<Range<usize>>, Error> {
    folded(Document::new(text).content(), needle)
}

#[test]
fn exact_mode_keeps_case_and_compatibility_forms_apart() -> Check {
    let doc = Document::new("k K \u{212A} ß ẞ");
    assert_eq!(matches(doc.content(), "K")?, one(2, 3));
    assert_eq!(matches(doc.content(), "\u{212A}")?, one(4, 7));
    assert_eq!(matches(doc.content(), "ẞ")?, one(11, 14));
    Ok(())
}

#[test]
fn insensitive_ranges_are_original_bytes_of_any_width() -> Check {
    // KELVIN SIGN, ANGSTROM SIGN and OHM SIGN are three bytes; their letters
    // are one or two. Capital Ⱥ is two bytes and its lowercase three.
    assert_eq!(folded_in("a\u{212A}b", "k")?, one(1, 4));
    assert_eq!(folded_in("a\u{212A}b", "K")?, one(1, 4));
    assert_eq!(folded_in("STRAẞE", "ß")?, one(4, 7));
    assert_eq!(folded_in("straße", "STRAẞE")?, one(0, 7));
    assert_eq!(folded_in("xȺy", "ⱥ")?, one(1, 3));
    assert_eq!(folded_in("xⱥy", "Ⱥ")?, one(1, 4));
    assert_eq!(folded_in("\u{2126}\u{2126}", "ωω")?, one(0, 6));
    assert_eq!(folded_in("\u{212B}", "å")?, one(0, 3));
    assert_eq!(folded_in("x𐐀𐐨", "𐐨")?, [1..5, 5..9]);
    assert_eq!(
        folded_in(
            "\u{13E3}\u{13B3}\u{13A9} \u{ABB3}\u{AB83}\u{AB79}",
            "\u{ABB3}\u{AB83}\u{AB79}"
        )?,
        [0..9, 10..19]
    );
    assert_eq!(folded_in("Ǆ ǅ ǆ", "ǆ")?, [0..2, 3..5, 6..8]);
    Ok(())
}

#[test]
fn a_longer_needle_can_match_shorter_text() -> Check {
    // Three KELVIN SIGNs are nine bytes and match a three-byte text.
    assert_eq!(folded_in("kkk", "\u{212A}\u{212A}\u{212A}")?, one(0, 3));
    assert_eq!(folded_in("\u{212A}\u{212A}\u{212A}", "kkk")?, one(0, 9));
    assert_eq!(folded_in("ss", "ſſ")?, one(0, 2));
    assert!(folded_in("kk", "kkk")?.is_empty());
    Ok(())
}

#[test]
fn special_mappings_join_only_simple_folding_classes() -> Check {
    assert_eq!(folded_in("σ Σ ς", "σ")?, [0..2, 3..5, 6..8]);
    assert_eq!(folded_in("σοφος", "ΣΟΦΟΣ")?, one(0, 10));
    assert_eq!(folded_in("ϑ ϴ Θ", "θ")?, [0..2, 3..5, 6..8]);
    assert_eq!(folded_in("ß ẞ \u{1DF95}", "ß")?, [0..2, 3..6, 7..11]);
    assert_eq!(folded_in("\u{1FD3}", "\u{390}")?, one(0, 3));
    assert_eq!(folded_in("\u{3B0}", "\u{1FE3}")?, one(0, 2));
    assert_eq!(folded_in("\u{FB06}", "\u{FB05}")?, one(0, 3));
    assert_eq!(folded_in("\u{345}\u{1FBE}Ι", "ι")?, [0..2, 2..5, 5..7]);
    assert_eq!(folded_in("Iiİı", "i")?, [0..1, 1..2]);
    assert_eq!(folded_in("Iiİı", "İ")?, one(2, 4));
    assert_eq!(folded_in("Iiİı", "ı")?, one(4, 6));
    Ok(())
}

#[test]
fn no_partial_expansion_or_normalization() -> Check {
    for (text, needle) in [
        ("ß", "s"),
        ("ß", "ss"),
        ("ss", "ß"),
        ("\u{1DF95}", "ss"),
        ("ﬁ", "fi"),
        ("fi", "ﬁ"),
        ("İ", "i"),
        ("i\u{307}", "İ"),
        ("\u{3AC}", "\u{1F71}"),
        ("e\u{301}", "é"),
        ("é", "e"),
    ] {
        assert!(
            folded_in(text, needle)?.is_empty(),
            "{needle:?} in {text:?}"
        );
    }
    // A base letter still matches before a combining mark, as in Exact mode.
    assert_eq!(folded_in("E\u{301}", "e")?, one(0, 1));
    Ok(())
}

#[test]
fn insensitive_terminators_match_only_their_own_bytes() -> Check {
    let doc = Document::new("one\r\nTWO\nthree\rFOUR");
    let text = doc.content();
    assert_eq!(folded(text, "\n")?, [4..5, 8..9]);
    assert_eq!(folded(text, "\r")?, [3..4, 14..15]);
    assert_eq!(folded(text, "\r\n")?, one(3, 5));
    assert_eq!(folded(text, "ONE\r\ntwo")?, one(0, 8));
    assert_eq!(folded(text, "two\nTHREE")?, one(5, 14));
    assert!(folded(text, "two\r\nthree")?.is_empty());
    assert_eq!(folded(text, "E\rf")?, one(13, 16));
    Ok(())
}

#[test]
fn insensitive_stream_is_leftmost_and_nonoverlapping() -> Check {
    assert_eq!(folded_in("sSſ", "ss")?, one(0, 2));
    assert_eq!(folded_in("sSſs", "SS")?, [0..2, 2..5]);
    // a·KELVIN·a matches first, so the overlapping a·k·a at 4 is not a match.
    assert_eq!(folded_in("a\u{212A}akaaKA", "aka")?, [0..5, 7..10]);
    Ok(())
}

#[test]
fn insensitive_matches_straddle_seams_with_source_offsets() -> Check {
    // Each unit is A, KELVIN SIGN, ẞ and final sigma: 1 + 3 + 3 + 2 bytes.
    let unit = "A\u{212A}ẞς";
    let mut straddled = 0;
    for shift in 0..unit.len() {
        let text = format!("{}{}", "x".repeat(shift), unit.repeat(2000));
        let doc = Document::new(&text);
        let expected: Vec<_> = (0..2000)
            .map(|i| shift + i * unit.len()..shift + (i + 1) * unit.len())
            .collect();
        let stream = folded(doc.content(), "akßσ")?;
        assert_eq!(stream, expected);
        for seam in seams(doc.content())? {
            if let Some(hit) = stream.iter().find(|r| r.start < seam && seam < r.end) {
                straddled += 1;
                let n = find::next(
                    doc.content(),
                    "akßσ",
                    Case::Insensitive,
                    hit.start,
                    false,
                    || false,
                )?;
                assert_eq!(n.map(|f| f.range), Some(hit.clone()));
                let p = find::previous(
                    doc.content(),
                    "akßσ",
                    Case::Insensitive,
                    hit.end,
                    false,
                    || false,
                )?;
                assert_eq!(p.map(|f| f.range), Some(hit.clone()));
            }
        }
    }
    assert!(straddled > 0, "no match straddled a seam");
    Ok(())
}

#[test]
fn insensitive_needle_spans_three_chunks() -> Check {
    let pair = "\u{212A}ẞ";
    let text = format!(
        "{}{}{}",
        "z".repeat(100),
        pair.repeat(4000),
        "z".repeat(100)
    );
    let doc = Document::new(&text);
    assert!(chunk_count(doc.content())? >= 3);
    let needle = "kß".repeat(4000);
    assert!(needle.len() < pair.len() * 4000);
    assert_eq!(folded(doc.content(), &needle)?, one(100, 100 + 24_000));
    Ok(())
}

#[test]
fn next_and_previous_agree_with_all_in_both_modes() -> Check {
    let text = "Straße STRAẞE ſtraße \u{212A}elvin kelvin ΣΟΦΟΣ σοφος\r\nE\r\nſ\n".repeat(300);
    let doc = Document::new(&text);
    let t = doc.content();
    assert!(chunk_count(t)? > 2);
    let mut froms: Vec<usize> = (0..=64).collect();
    for seam in seams(t)? {
        froms.extend(seam - 6..=seam + 6);
    }
    froms.push(text.len());
    froms.retain(|&from| text.is_char_boundary(from));
    for case in [Case::Exact, Case::Insensitive] {
        for needle in ["ſtraße", "KELVIN", "σοφος", "\r\n", "e\r\nſ"] {
            let stream = find::all(t, needle, case, usize::MAX, || false)?.ranges;
            if case == Case::Exact {
                assert_eq!(stream, oracle(&text, needle), "{needle:?}");
            } else {
                assert!(!stream.is_empty(), "{needle:?}");
            }
            for &from in &froms {
                for wrap in [false, true] {
                    let n = find::next(t, needle, case, from, wrap, || false)?;
                    let expect = stream
                        .iter()
                        .find(|r| r.start >= from)
                        .map(|r| (r.clone(), false))
                        .or_else(|| stream.first().filter(|_| wrap).map(|r| (r.clone(), true)));
                    assert_eq!(
                        n.map(|f| (f.range, f.wrapped)),
                        expect,
                        "{needle:?} next {from}"
                    );
                    let p = find::previous(t, needle, case, from, wrap, || false)?;
                    let expect = stream
                        .iter()
                        .rev()
                        .find(|r| r.end <= from)
                        .map(|r| (r.clone(), false))
                        .or_else(|| stream.last().filter(|_| wrap).map(|r| (r.clone(), true)));
                    assert_eq!(
                        p.map(|f| (f.range, f.wrapped)),
                        expect,
                        "{needle:?} prev {from}"
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn insensitive_limits_report_more() -> Check {
    let doc = Document::new(&"aB".repeat(10_000));
    let t = doc.content();
    let m = find::all(t, "Ab", Case::Insensitive, 3, || false)?;
    assert_eq!((m.ranges, m.more), (vec![0..2, 2..4, 4..6], true));
    let m = find::all(t, "Ab", Case::Insensitive, 0, || false)?;
    assert_eq!((m.ranges.len(), m.more), (0, true));
    let m = find::all(t, "Ab", Case::Insensitive, 10_000, || false)?;
    assert_eq!((m.ranges.len(), m.more), (10_000, false));
    let m = find::all(t, "Ab", Case::Exact, 3, || false)?;
    assert_eq!((m.ranges.len(), m.more), (0, false));
    Ok(())
}

#[test]
fn cancellation_reaches_needle_folding() -> Check {
    // Each KELVIN SIGN is one folded unit. Without counting the fold, the
    // table and the scan need about 2 * LONG units.
    let needle = "\u{212A}".repeat(LONG);
    let doc = Document::new(&"x".repeat(LONG));
    let without_folding = 1 + (2 * LONG) / POLL_BYTES;
    assert_cancels_beyond(doc.content(), &needle, Case::Insensitive, without_folding)
}

#[test]
fn cancellation_reaches_fallbacks_of_a_folded_scan() -> Check {
    // Folding A^LONG B costs LONG + 1, its table LONG plus a LONG fallback
    // chain, and the scan LONG + 1 before falling back LONG steps at c.
    let needle = format!("{}B", "A".repeat(LONG));
    let doc = Document::new(&format!("{}c", "a".repeat(LONG)));
    let without_fallbacks = 1 + (4 * LONG + 2) / POLL_BYTES;
    assert_cancels_beyond(doc.content(), &needle, Case::Insensitive, without_fallbacks)
}

#[test]
fn folding_stops_once_the_needle_outgrows_the_text() -> Check {
    let doc = Document::new(&"a".repeat(10));
    assert_eq!(
        full_polls(doc.content(), &"A".repeat(LONG), Case::Insensitive)?,
        1
    );
    assert_eq!(
        find::all(doc.content(), "A", Case::Insensitive, 1, || true),
        Err(Error::Cancelled)
    );
    Ok(())
}
