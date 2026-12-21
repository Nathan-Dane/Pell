use pell_views::presentation::{
    Direction, Rejection,
    field::{Command, Field, byte_range},
};

#[test]
fn utf16_coordinates_include_preedit_without_committing_it() {
    let mut field = Field::new("A🙂Z", 20).expect("valid field operation");
    let input = field.target();
    assert_eq!(byte_range(field.value(), 1..3), Some(1..5));
    assert_eq!(byte_range(field.value(), 1..2), None);
    assert_eq!(
        byte_range(field.value(), std::ops::Range { start: 4, end: 2 }),
        None
    );

    field
        .mark(&input, Some(1..3), "🐦é", Some(2..3))
        .expect("valid field operation");
    let projection = field.projection();
    assert_eq!(projection.text, "A🐦éZ");
    assert_eq!(
        projection.utf16_range(projection.marked.clone().expect("valid field operation")),
        Some(1..4)
    );
    assert_eq!(projection.utf16_range(projection.selected()), Some(3..4));
    assert_eq!(field.value(), "A🙂Z");
    assert_eq!(field.submittable(), None);
    assert_eq!(field.paste_budget(), None);

    assert_eq!(field.unmark(&input), Err(Rejection::Stale));
    assert_eq!(field.unmark(&field.target()), Ok(true));
    assert_eq!(field.submittable(), Some("A🐦éZ"));
    assert_eq!(field.unmark(&field.target()), Ok(false));
}

#[test]
fn bounds_refuse_the_whole_edit_and_preserve_directed_selection() {
    let mut field = Field::new("A🙂Z", 6).expect("valid field operation");
    field
        .select(&field.target(), 5, 1)
        .expect("valid field operation");
    let target = field.target();
    assert_eq!(field.paste_budget(), Some(4));
    assert_eq!(
        field.replace(&target, None, "鳥🙂"),
        Err(Rejection::TooLarge)
    );
    assert_eq!(
        field.replace(&target, None, "a\nb"),
        Err(Rejection::RawControl)
    );
    assert_eq!(
        field.replace(&target, None, "\u{2028}"),
        Err(Rejection::RawControl)
    );
    assert_eq!(
        field.mark(&target, None, "🙂Z", None),
        Err(Rejection::TooLarge)
    );
    let input = field.projection();
    assert_eq!(input.selection.anchor.byte, 5);
    assert_eq!(input.selection.head.byte, 1);
    assert_eq!(field.replace(&target, None, "鳥"), Ok(true));
    assert_eq!(field.value(), "A鳥Z");
}

#[test]
fn selection_movement_cancellation_and_replacement_retire_queued_input() {
    let mut field = Field::new("test", 16).expect("valid field operation");
    let old = field.target();
    field
        .command(&old, Command::Move(Direction::Previous, false))
        .expect("valid field operation");
    field
        .command(&field.target(), Command::Move(Direction::Next, false))
        .expect("valid field operation");
    assert_eq!(field.replace(&old, None, "?"), Err(Rejection::Stale));

    field
        .mark(&field.target(), None, "字", None)
        .expect("valid field operation");
    let previous_mark = field.target();
    field.cancel();
    field
        .mark(&field.target(), None, "語", None)
        .expect("valid field operation");
    assert_eq!(
        field.replace(&previous_mark, None, "字"),
        Err(Rejection::Stale)
    );
    assert_eq!(field.projection().text, "test語");
    assert_eq!(field.value(), "test");

    let mut replacement = Field::new("test", 16).expect("valid field operation");
    assert_eq!(
        replacement.replace(&field.target(), None, "?"),
        Err(Rejection::Stale)
    );
}

#[test]
fn rejected_ime_commit_drops_preedit_without_authorizing_an_edit() {
    let mut field = Field::new("ab", 4).expect("valid field operation");
    field
        .mark(&field.target(), None, "é", None)
        .expect("valid field operation");
    assert_eq!(
        field.replace(&field.target(), None, "🙂"),
        Err(Rejection::TooLarge)
    );
    assert_eq!(field.submittable(), Some("ab"));
    assert_eq!(field.unmark(&field.target()), Ok(false));
}

#[test]
fn delete_steps_over_a_whole_grapheme_and_move_collapses_selection() {
    let mut field = Field::new("xe\u{301}", 12).expect("valid field operation");
    field
        .select(&field.target(), 2, 2)
        .expect("caret inside grapheme");
    assert_eq!(
        field.command(&field.target(), Command::Delete(Direction::Previous)),
        Ok(true)
    );
    assert_eq!(field.value(), "x");
    field
        .command(&field.target(), Command::SelectAll)
        .expect("valid field operation");
    field
        .command(&field.target(), Command::Move(Direction::Previous, false))
        .expect("valid field operation");
    assert_eq!(field.projection().selected(), 0..0);
}
