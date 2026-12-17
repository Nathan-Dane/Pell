//! Portable presentations of controlled samples. No general Markdown parsing.
mod en;
mod gallery_en;
pub mod presentation;
use pell_actions::{Edit, EditOutcome, Rejection, Session, Snapshot};

pub const SAMPLE: &str = include_str!("weekend.md");

#[derive(Clone, Copy)]
enum EditIntent {
    Undo,
    Redo,
    Toggle(&'static str),
}

// Only exact, unique task lines in the controlled sample have a target.
fn task_marker(text: &str, label: &str) -> Option<(usize, bool)> {
    let mut found = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let checked = match line.trim_end_matches(['\r', '\n']).strip_suffix(label) {
            Some("- [ ] ") => false,
            Some("- [x] ") => true,
            _ => continue,
        };
        if found.is_some() {
            return None;
        }
        found = Some((start + "- [".len(), checked));
    }
    found
}

fn dispatch(
    session: &mut Session,
    snapshot: Snapshot,
    intent: EditIntent,
) -> Result<EditOutcome, Rejection> {
    let edit = match intent {
        EditIntent::Undo => Edit::Undo,
        EditIntent::Redo => Edit::Redo,
        EditIntent::Toggle(label) => {
            if session.snapshot() != snapshot {
                return Err(Rejection::Stale);
            }
            let (marker, checked) =
                task_marker(session.document().text(), label).ok_or(Rejection::InvalidRange)?;
            Edit::Replace {
                range: marker..marker + 1,
                value: if checked { " " } else { "x" },
            }
        }
    };
    session.apply(snapshot, edit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: &str = "Check the return ferry";

    #[test]
    fn toggle_uses_the_displayed_snapshot() {
        let mut session = Session::new(SAMPLE.into());
        let original = session.snapshot();
        let (before, _) = task_marker(SAMPLE, FIRST).expect("first task");
        let shifted = session
            .apply(
                original,
                Edit::Replace {
                    range: 0..0,
                    value: "🌱",
                },
            )
            .expect("prefix");
        let text = format!("🌱{SAMPLE}");
        assert_eq!(task_marker(&text, FIRST), Some((before + 4, false)));
        assert_eq!(
            dispatch(&mut session, original, EditIntent::Toggle(FIRST)),
            Err(Rejection::Stale)
        );
        assert_eq!(session.document().text(), text);
        let toggled =
            dispatch(&mut session, shifted.snapshot, EditIntent::Toggle(FIRST)).expect("toggle");
        assert_eq!(
            session.document().text(),
            text.replacen("- [ ]", "- [x]", 1)
        );
        let restored =
            dispatch(&mut session, toggled.snapshot, EditIntent::Undo).expect("undo toggle");
        assert_eq!(session.document().text(), text);
        dispatch(&mut session, restored.snapshot, EditIntent::Undo).expect("undo prefix");
        assert_eq!(session.document().text(), SAMPLE);
    }

    #[test]
    fn missing_or_ambiguous_tasks_cannot_be_toggled() {
        for text in [String::new(), format!("{SAMPLE}\n- [x] {FIRST}")] {
            let mut session = Session::new(text.clone());
            let snapshot = session.snapshot();
            assert_eq!(
                dispatch(&mut session, snapshot, EditIntent::Toggle(FIRST)),
                Err(Rejection::InvalidRange)
            );
            assert_eq!(session.snapshot(), snapshot);
            assert_eq!(session.document().text(), text);
            assert!(!session.document().can_undo());
        }
    }
}
