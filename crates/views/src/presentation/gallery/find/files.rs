//! One query over the files that a space shows. The search stays in memory and
//! stops at the shared limits, so it can run again after each accepted edit.

use super::super::documents::{DocumentId, Row};
use super::{Excerpt, MATCH_LIMIT, SEARCH_BYTES, Summary, excerpt, search};
use std::ops::Range;

pub use en::total;

/// The most files that one search reads. Collect one more to tell whether any
/// were left out.
pub const FILE_LIMIT: usize = 256;

/// A file and the text that its tab shows, or would show once opened.
pub type Source = (Row, &'static str);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub id: DocumentId,
    pub range: Range<usize>,
}

/// The matches of one file. A file without any is left out.
pub struct FileMatches {
    pub row: Row,
    /// The position of its first match among all of them.
    pub first: usize,
    text: &'static str,
    ranges: Vec<Range<usize>>,
}

impl FileMatches {
    /// Each match with its position among all of them.
    pub fn matches(&self) -> impl Iterator<Item = (usize, Excerpt)> + '_ {
        self.ranges
            .iter()
            .enumerate()
            .map(|(index, range)| (self.first + index, excerpt(self.text, range)))
    }
}

#[derive(Default)]
pub struct Found {
    query: String,
    sources: Vec<Source>,
    /// Whether files past the limit were left out.
    more: bool,
    files: Vec<FileMatches>,
    partial: bool,
}

impl Found {
    /// Search again only when the query, the files or their text changed. Reads
    /// at most [`FILE_LIMIT`] sources and one more, and none for an empty query.
    pub fn update(&mut self, query: &str, sources: impl IntoIterator<Item = Source>) -> bool {
        let query = query.trim();
        let most = if query.is_empty() { 0 } else { FILE_LIMIT + 1 };
        let mut sources: Vec<Source> = sources.into_iter().take(most).collect();
        let more = sources.len() > FILE_LIMIT;
        sources.truncate(FILE_LIMIT);
        let same = |(old, new): (&Source, &Source)| old.0 == new.0 && std::ptr::eq(old.1, new.1);
        if self.query == query
            && self.more == more
            && self.sources.len() == sources.len()
            && self.sources.iter().zip(&sources).all(same)
        {
            return false;
        }
        self.sources = sources;
        self.more = more;
        self.search_sources(query);
        true
    }

    /// Keep the bounded source list when only the query changed.
    pub fn requery(&mut self, query: &str) -> bool {
        let query = query.trim();
        if self.query == query {
            return false;
        }
        self.search_sources(query);
        true
    }

    fn search_sources(&mut self, query: &str) {
        query.clone_into(&mut self.query);
        self.files.clear();
        self.partial = !query.is_empty() && self.more;
        if query.is_empty() {
            return;
        }
        let mut bytes = SEARCH_BYTES;
        let mut total = 0;
        for &(row, text) in &self.sources {
            if bytes == 0 || total == MATCH_LIMIT {
                self.partial = true;
                break;
            }
            let end = text.floor_char_boundary(bytes);
            let (mut ranges, capped) = search(&text[..end], query);
            let room = MATCH_LIMIT - total;
            self.partial |= capped || end < text.len() || ranges.len() > room;
            ranges.truncate(room);
            bytes = if end < text.len() { 0 } else { bytes - end };
            if ranges.is_empty() {
                continue;
            }
            let first = total;
            total += ranges.len();
            self.files.push(FileMatches {
                row,
                first,
                text,
                ranges,
            });
        }
    }

    /// The two searches scan the same text in order. Only the prefix collected
    /// here can supply a position for Next and Previous across files.
    pub fn scope_hits(&self, finder: &mut super::Finder, id: DocumentId, changed: bool) {
        if finder.surface != super::Surface::Results || (!changed && finder.result_limit.is_some())
        {
            return;
        }
        let limit = self
            .files
            .iter()
            .find(|file| file.row.id == id)
            .filter(|file| {
                std::ptr::eq(file.text, finder.document.text) && self.query == finder.query.trim()
            })
            .map_or(0, |file| file.ranges.len().min(finder.matches.len()));
        if finder.result_limit != Some(limit) {
            finder.result_limit = Some(limit);
            finder.current = finder.current.filter(|&index| index < limit);
            finder.refresh();
        }
    }

    pub fn files(&self) -> &[FileMatches] {
        &self.files
    }

    pub fn partial(&self) -> bool {
        self.partial
    }

    pub fn total(&self) -> usize {
        self.files
            .last()
            .map_or(0, |file| file.first + file.ranges.len())
    }

    pub fn get(&self, index: usize) -> Option<Match> {
        let file = self.files.iter().rfind(|file| file.first <= index)?;
        Some(Match {
            id: file.row.id,
            range: file.ranges.get(index - file.first)?.clone(),
        })
    }

    pub fn position(&self, id: DocumentId, range: &Range<usize>) -> Option<usize> {
        let file = self.files.iter().find(|file| file.row.id == id)?;
        let index = file.ranges.iter().position(|other| other == range)?;
        Some(file.first + index)
    }

    /// The match after or before the current one, and whether it wrapped. Without
    /// a current match, start from the file on screen.
    pub fn step(
        &self,
        current: Option<usize>,
        active: Option<DocumentId>,
        forward: bool,
    ) -> Option<(usize, bool)> {
        let last = self.total().checked_sub(1)?;
        let Some(current) = current else {
            let start = self
                .files
                .iter()
                .find(|file| Some(file.row.id) == active)
                .map_or(0, |file| file.first);
            let before = start.checked_sub(1).unwrap_or(last);
            return Some((if forward { start } else { before }, false));
        };
        Some(match (forward, current) {
            (true, current) if current >= last => (0, true),
            (true, current) => (current + 1, false),
            (false, 0) => (last, true),
            (false, current) => (current - 1, false),
        })
    }

    pub fn summary(&self, current: Option<usize>) -> Summary {
        match self.total() {
            _ if self.query.is_empty() => Summary::Empty,
            0 => Summary::NoMatches,
            count => Summary::Matches {
                count,
                current: current.map(|index| index + 1),
            },
        }
    }
}

mod en {
    use super::Found;

    /// How much was found, above the results.
    pub fn total(found: &Found) -> String {
        let matches = found.total();
        let more = if found.partial() { "+" } else { "" };
        let match_word = if matches == 1 { "match" } else { "matches" };
        let files = found.files().len();
        let file_word = if files == 1 { "file" } else { "files" };
        format!("{matches}{more} {match_word} in {files} {file_word}")
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::documents::{Collection, Sample};
    use super::*;

    fn sources() -> Vec<Source> {
        let documents = Collection::new(Sample::Many);
        let view = documents.view();
        view.rows().iter().map(|row| (*row, row.body())).collect()
    }

    #[test]
    fn matches_keep_the_order_of_their_files_and_steps_cross_between_them() {
        use DocumentId::{HarborNotes, IslandNotes, Survey, TideLog};

        let documents = Collection::new(Sample::Many);
        let view = documents.view();
        let row = |id| {
            let row = view.rows().iter().find(|row| row.id == id);
            *row.expect("sample row")
        };
        let sources = vec![
            (
                row(IslandNotes),
                "The Tide turned. A tide chart, then TIDE.",
            ),
            (row(HarborNotes), "Nothing about water levels"),
            (row(Survey), "low tide"),
            (row(TideLog), "tide\nTide"),
        ];
        let mut found = Found::default();
        assert!(found.update(" tide ", sources));
        let files: Vec<_> = found
            .files()
            .iter()
            .map(|file| (file.row.id, file.first, file.matches().count()))
            .collect();
        assert_eq!(
            files,
            [(IslandNotes, 0, 3), (Survey, 3, 1), (TideLog, 4, 2)]
        );
        let total = found.total();
        assert_eq!((total, found.partial()), (6, false));
        assert_eq!(super::total(&found), "6 matches in 3 files");
        for file in found.files() {
            for (index, excerpt) in file.matches() {
                let hit = found.get(index).expect("listed match");
                assert_eq!(hit.id, file.row.id);
                assert_eq!(found.position(hit.id, &hit.range), Some(index));
                assert!(excerpt.text[excerpt.matched].eq_ignore_ascii_case("tide"));
            }
        }
        assert_eq!(found.get(total), None);

        let second = &found.files()[1];
        let active = Some(second.row.id);
        assert_eq!(found.step(None, active, true), Some((second.first, false)));
        assert_eq!(
            found.step(None, active, false),
            Some((second.first - 1, false))
        );
        assert_eq!(
            found.step(Some(second.first - 1), active, true),
            Some((second.first, false))
        );
        assert_eq!(found.step(Some(total - 1), active, true), Some((0, true)));
        assert_eq!(found.step(Some(0), active, false), Some((total - 1, true)));
        assert_eq!(
            found.summary(Some(1)).count(found.partial()),
            format!("2 / {total}")
        );
    }

    #[test]
    fn an_unchanged_search_does_not_run_again_and_an_empty_one_finds_nothing() {
        let mut found = Found::default();
        assert!(found.update("tide", sources()));
        assert!(!found.update("tide", sources()));
        let total = found.total();
        assert!(found.requery("  "));
        assert_eq!(found.total(), 0);
        assert!(found.requery("tide"));
        assert!(!found.requery(" tide "));
        assert_eq!(found.total(), total);
        let mut edited = sources();
        edited[0].1 = "Nothing here";
        assert!(found.update("tide", edited));
        assert!(found.update("  ", sources()));
        assert_eq!(found.total(), 0);
        assert_eq!(found.summary(None), Summary::Empty);
        assert_eq!(found.step(None, None, true), None);
        assert!(found.update("nowhere at all", sources()));
        assert_eq!(found.summary(None), Summary::NoMatches);
        assert!(!found.partial());
    }

    #[test]
    fn the_search_stops_at_the_match_and_byte_limits() {
        let row = sources()[0].0;
        let many: &'static str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let mut found = Found::default();
        assert!(found.update("a", vec![(row, many); 3]));
        assert_eq!(found.total(), MATCH_LIMIT);
        assert!(found.partial());

        // One file can reach the limit by itself, even as the last one.
        const OVER: &str = match std::str::from_utf8(&[b'a'; MATCH_LIMIT + 1]) {
            Ok(text) => text,
            Err(_) => panic!("ASCII fixture"),
        };
        assert!(found.update("a", vec![(row, OVER)]));
        assert_eq!(found.total(), MATCH_LIMIT);
        assert!(found.partial());
        assert!(found.update("a", vec![(row, &OVER[..MATCH_LIMIT])]));
        assert_eq!((found.total(), found.partial()), (MATCH_LIMIT, false));

        const LONG: &str = match std::str::from_utf8(&[b'b'; SEARCH_BYTES + 8]) {
            Ok(text) => text,
            Err(_) => panic!("ASCII fixture"),
        };
        assert!(found.update("a", vec![(row, LONG), (row, many)]));
        assert_eq!(found.total(), 0);
        assert!(found.partial());
        assert_eq!(found.summary(None).count(found.partial()), "0+");
    }

    #[test]
    fn a_search_reads_a_bounded_number_of_files_and_none_without_a_query() {
        use std::cell::Cell;

        let row = sources()[0].0;
        let read = Cell::new(0);
        let endless = || {
            std::iter::repeat_with(|| {
                read.set(read.get() + 1);
                (row, "nothing")
            })
        };
        let mut found = Found::default();
        found.update(" ", endless());
        assert_eq!(read.get(), 0);
        assert!(found.update("tide", endless()));
        assert_eq!(read.get(), FILE_LIMIT + 1);
        assert!(found.partial());
        assert!(!found.update("tide", endless()));
        assert!(found.update("tide", endless().take(FILE_LIMIT)));
        assert!(!found.partial());
    }
}
