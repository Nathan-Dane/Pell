//! Portable source panes and presentations of controlled samples. No general Markdown parsing.
pub mod commands;
mod en;
pub mod file_type;
pub use pell_actions::{CloseStep, Workspace};
pub mod gallery_review {
    //! Synthetic permission review for the native gallery.
    pub use crate::presentation::gallery::review::{
        ACTIVE_GRANTS, AFTER, Action, BEFORE, DISK_ACCESS, Decision, DocumentView, EditTarget,
        Example, Operation, Preview, Report, ResultKind, Scope, TITLE, Target,
    };
}
pub mod icon;
pub mod operations;
pub mod patterns {
    //! Synthetic gallery decisions. Keep one example per launcher to retain dismissed drafts.
    pub use crate::presentation::gallery::patterns::{
        Action, Choice, Decision, DraftId, Example, RecoveryDraft as Draft, RestoredCopy,
        SAVE_LABELS, Sample, State, View,
    };
}
pub mod preferences;
pub mod presentation;
pub mod source;
pub mod surface;
pub mod table_style;
pub mod tool;
pub mod window;
use pell_actions::{Edit, EditOutcome, HistoryCommand, Rejection, Session, Snapshot};

pub const SAMPLE: &str = include_str!("weekend.md");
const SAMPLE_LIMIT: usize = SAMPLE.len() * 2;

fn sample_text(session: &Session) -> Result<String, Rejection> {
    bounded_text(session, SAMPLE_LIMIT)
}

fn bounded_text(session: &Session, limit: usize) -> Result<String, Rejection> {
    let content = session.document().content();
    let len = content.len_bytes();
    if len > limit {
        return Err(Rejection::InvalidRange);
    }
    let chunks = content.chunks(0..len)?;
    let mut text = String::with_capacity(len);
    text.extend(chunks);
    Ok(text)
}

#[derive(Clone, Copy)]
enum EditIntent {
    History(HistoryCommand),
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
        EditIntent::History(command) => return command.execute(session, snapshot),
        EditIntent::Toggle(label) => {
            if session.snapshot() != snapshot {
                return Err(Rejection::Stale);
            }
            let (marker, checked) =
                task_marker(&sample_text(session)?, label).ok_or(Rejection::InvalidRange)?;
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
        assert_eq!(sample_text(&session).expect("sample"), text);
        let toggled =
            dispatch(&mut session, shifted.snapshot(), EditIntent::Toggle(FIRST)).expect("toggle");
        assert_eq!(
            sample_text(&session).expect("sample"),
            text.replacen("- [ ]", "- [x]", 1)
        );
        let undo = EditIntent::History(HistoryCommand::Undo);
        let restored = dispatch(&mut session, toggled.snapshot(), undo).expect("undo toggle");
        assert_eq!(sample_text(&session).expect("sample"), text);
        dispatch(&mut session, restored.snapshot(), undo).expect("undo prefix");
        assert_eq!(sample_text(&session).expect("sample"), SAMPLE);
    }

    #[test]
    fn oversized_sample_cannot_resolve_a_marker() {
        let mut session = Session::new(format!("{SAMPLE}{}", " ".repeat(SAMPLE.len() + 1)));
        let snapshot = session.snapshot();
        assert_eq!(
            dispatch(&mut session, snapshot, EditIntent::Toggle(FIRST)),
            Err(Rejection::InvalidRange)
        );
        assert_eq!(session.snapshot(), snapshot);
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
            assert_eq!(sample_text(&session).expect("sample"), text);
            assert!(!session.document().can_undo());
        }
    }
}
