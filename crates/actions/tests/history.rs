use pell_actions::HistoryCommand::{Redo, Undo};
use pell_actions::{Delta, Edit, Rejection, Session};

#[test]
fn empty_history_is_unavailable_in_both_directions() {
    let mut session = Session::new(String::new());
    let initial = session.snapshot();
    for command in [Undo, Redo] {
        assert_eq!(command.is_available(&session, initial), Ok(false));
        assert_eq!(
            command.execute(&mut session, initial),
            Err(Rejection::EmptyHistory)
        );
        assert_eq!(session.snapshot(), initial);
    }
}

#[test]
fn stale_and_foreign_targets_cannot_query_or_change_history() {
    let mut session = Session::new(String::new());
    let mut other = Session::new(String::new());
    let original = session.snapshot();
    for editor in [&mut session, &mut other] {
        editor
            .apply(
                editor.snapshot(),
                Edit::Replace {
                    range: 0..0,
                    value: "a",
                },
            )
            .expect("insert");
    }
    let current = session.snapshot();
    for target in [other.snapshot(), original] {
        for command in [Undo, Redo] {
            assert_eq!(
                command.is_available(&session, target),
                Err(Rejection::Stale)
            );
            assert_eq!(command.execute(&mut session, target), Err(Rejection::Stale));
            assert_eq!(session.snapshot(), current);
        }
    }
    assert_eq!(Undo.is_available(&session, current), Ok(true));
}

#[test]
fn unicode_history_survives_an_identical_replacement_after_undo() {
    let mut session = Session::new("ø".into());
    let written = session
        .apply(
            session.snapshot(),
            Edit::Replace {
                range: 2..2,
                value: "a🌱",
            },
        )
        .expect("insert");
    let edited = written.snapshot();
    assert_eq!(Undo.is_available(&session, edited), Ok(true));
    assert_eq!(Redo.is_available(&session, edited), Ok(false));

    let undone = Undo.execute(&mut session, edited).expect("undo");
    assert_eq!(undone.before(), edited);
    assert_eq!(
        undone.delta(),
        Some(&Delta {
            old: 2..7,
            new: 2..2
        })
    );
    let restored = undone.snapshot();
    assert_eq!(Undo.is_available(&session, restored), Ok(false));
    assert_eq!(Redo.is_available(&session, restored), Ok(true));

    let unchanged = session
        .apply(
            restored,
            Edit::Replace {
                range: 0..2,
                value: "ø",
            },
        )
        .expect("identical replacement");
    assert_eq!(unchanged.delta(), None);
    assert_eq!(unchanged.snapshot(), restored);
    assert_eq!(Redo.is_available(&session, restored), Ok(true));
    let redone = Redo.execute(&mut session, restored).expect("redo");
    assert_eq!(redone.before(), restored);
    assert_eq!(redone.snapshot(), session.snapshot());
    assert_eq!(redone.delta(), written.delta());
    assert_eq!(Redo.is_available(&session, redone.snapshot()), Ok(false));
}
