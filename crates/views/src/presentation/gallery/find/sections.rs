//! The headings of the document on screen and the matches below each one.
use super::{Hit, OutlineEntry, View};

pub use en::{MARKERS, RULER, RULER_KEYS, marked};

pub struct Section {
    pub heading: OutlineEntry,
    /// The matches up to the next heading. Those before the first heading
    /// belong to it too.
    pub marks: Vec<Hit>,
}

impl<'a> View<'a> {
    pub fn sections(&self) -> &'a [Section] {
        self.0.sections.get_or_init(|| self.group_hits())
    }

    fn group_hits(&self) -> Vec<Section> {
        let mut sections: Vec<_> = self
            .outline()
            .map(|heading| Section {
                heading,
                marks: Vec::new(),
            })
            .collect();
        if !sections.is_empty() {
            for hit in self.hits() {
                let row = section_at(&sections, hit.range.start);
                sections[row].marks.push(hit);
            }
        }
        sections
    }
}

/// The section that holds this offset.
pub fn section_at(sections: &[Section], offset: usize) -> usize {
    sections
        .partition_point(|section| section.heading.landmark.offset <= offset)
        .saturating_sub(1)
}

mod en {
    pub const RULER: &str = "Document outline";
    pub const RULER_KEYS: &str = "ArrowUp ArrowDown Home End Enter Shift+Enter";
    pub const MARKERS: &str = "Matches in this section";

    /// A heading with what stands below it.
    pub fn marked(heading: &str, matches: usize) -> String {
        match matches {
            0 => heading.to_owned(),
            1 => format!("{heading}, 1 match"),
            _ => format!("{heading}, {matches} matches"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Document, Finder, Landmark};
    use super::*;

    const DOCUMENT: Document = Document {
        text: "tide\nFirst\ntide tide\nEmpty\nLast\ntide",
        outline: &[
            Landmark {
                offset: 5,
                label: "First",
                depth: 1,
            },
            Landmark {
                offset: 21,
                label: "Empty",
                depth: 2,
            },
            Landmark {
                offset: 27,
                label: "Last",
                depth: 2,
            },
        ],
    };

    #[test]
    fn sections_live_for_one_generation_of_actions() {
        let mut finder = Finder::new(DOCUMENT);
        finder
            .activate(finder.view().open_from_reading())
            .expect("valid intent");
        let target = finder.view().target();
        assert!(finder.set_query(&target, "tide"));
        let sections = finder.view().sections();
        assert!(std::ptr::eq(sections, finder.view().sections()));
        let stale = sections[0].heading.jump.clone();
        let select = sections[2].marks[0].select.clone();
        let report = finder.begin_viewport_report();
        assert!(finder.record_anchor(&report, 5));
        assert!(finder.sections.get().is_some());
        finder.activate(select).expect("valid intent");
        assert!(finder.sections.get().is_none());
        assert!(finder.activate(stale).is_none());
        let sections = finder.view().sections();
        assert!(sections[2].marks[0].current);
        let stale = sections[2].marks[0].select.clone();
        assert!(finder.set_query(&target, "Empty"));
        assert!(finder.activate(stale).is_none());
        let sections = finder.view().sections();
        assert_eq!(sections[1].marks.len(), 1);
        assert!(sections[2].marks.is_empty());
        finder.bind(Document {
            outline: &[],
            ..DOCUMENT
        });
        assert!(finder.view().sections().is_empty());
    }

    #[test]
    fn matches_belong_to_the_heading_above_them() {
        let mut finder = Finder::new(DOCUMENT);
        let marks = |finder: &Finder| -> Vec<_> {
            let sections = finder.view().sections();
            sections
                .iter()
                .map(|section| section.marks.len())
                .collect::<Vec<_>>()
        };
        assert_eq!(marks(&finder), [0, 0, 0]);
        let open = finder.view().open_from_reading();
        finder.activate(open).expect("open Find");
        let target = finder.view().target();
        assert!(finder.set_query(&target, "tide"));
        // The match above the first heading counts below it.
        assert_eq!(marks(&finder), [3, 0, 1]);

        let sections = finder.view().sections();
        for (offset, row) in [(0, 0), (5, 0), (20, 0), (21, 1), (26, 1), (27, 2), (99, 2)] {
            assert_eq!(section_at(sections, offset), row, "{offset}");
        }
        assert_eq!(marked("Last", 0), "Last");
        assert_eq!(marked("Last", 1), "Last, 1 match");
        assert_eq!(marked("Last", 2), "Last, 2 matches");
    }
}
