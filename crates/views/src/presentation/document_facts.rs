//! Facts for Document details. Build them only while the details are open.
//! Counts follow committed text, so a composition never changes them.
use super::{FileFact, Presenter, TextMetrics, en::facts, en::status as labels};

/// The rate behind the estimate. The label states it beside the result.
const WORDS_PER_MINUTE: usize = 210;

/// Related facts under one heading, in display order.
pub struct FactGroup {
    pub id: &'static str,
    pub label: &'static str,
    pub facts: Vec<FileFact>,
}

fn counts([words, characters]: [&'static str; 2], metrics: TextMetrics) -> Vec<FileFact> {
    [
        (words, labels::WORDS, metrics.words),
        (characters, labels::CHARACTERS, metrics.characters),
    ]
    .map(|(id, label, count)| FileFact {
        id,
        label,
        value: facts::grouped(count as u64),
    })
    .into()
}

/// Whole minutes, rounded up. Text without words has no estimate.
fn reading_minutes(words: usize) -> Option<usize> {
    (words > 0).then(|| words.div_ceil(WORDS_PER_MINUTE))
}

impl Presenter {
    /// What the document status can explain. File details owns the path, the
    /// save state and how writing works.
    pub fn document_facts(&self) -> Option<Vec<FactGroup>> {
        let metrics = self.status_metrics()?;
        let [format, encoding, size, limit, _] = self.source_facts(false)?;
        let mut document = counts(["document-words", "document-characters"], metrics.document);
        document.extend(
            reading_minutes(metrics.document.words).map(|minutes| FileFact {
                id: "document-reading",
                label: labels::READING,
                value: labels::reading(minutes, WORDS_PER_MINUTE),
            }),
        );
        let selection = metrics.selection.map(|selection| FactGroup {
            id: "selection-facts",
            label: labels::SELECTION,
            facts: counts(["selection-words", "selection-characters"], selection),
        });
        let mut groups = vec![FactGroup {
            id: "document-facts",
            label: labels::DOCUMENT,
            facts: document,
        }];
        groups.extend(selection);
        groups.push(FactGroup {
            id: "file-facts",
            label: labels::FILE,
            facts: vec![format, encoding, size, limit],
        });
        Some(groups)
    }
}
