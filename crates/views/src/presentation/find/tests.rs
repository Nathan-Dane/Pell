use super::*;
use crate::presentation::gallery_table::{COMMA, synthetic};
use crate::presentation::{Content, SourceCommand};
use pell_actions::Snapshot;
use table::{Direction::Ascending, Order};

// Multibyte text before and between matches keeps byte offsets honest.
const TEXT: &str = "Ø beta\r\n星 beta\nbeta";
const FIRST: Range<usize> = 3..7;
const SECOND: Range<usize> = 13..17;
const LAST: Range<usize> = 18..22;

fn source(p: &Presenter) -> SourceCapture {
    p.source_capture().expect("active source")
}

fn note() -> Presenter {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), TEXT).expect("insert");
    p
}

fn editor(p: &Presenter) -> &crate::presentation::Editor {
    let Model::Editor(editor) = &p.0 else {
        panic!("expected editor");
    };
    editor
}

/// Bytes, revision, dirty state and both history directions.
fn document(p: &Presenter) -> (String, Snapshot, bool, bool, bool) {
    let editor = editor(p);
    let redo = match p.present().content {
        Content::Source { redo, .. } => redo.activation.is_some(),
        _ => panic!("expected source"),
    };
    (
        editor.session.text(),
        editor.session.actions.snapshot(),
        editor.modified(),
        p.present().undo.activation.is_some(),
        redo,
    )
}

fn scan(request: FindRequest) -> FindReply {
    request.run(|| false).expect("scan").expect("complete")
}

fn query(p: &Presenter, find: &mut Find) -> FindReply {
    scan(p.find_request(find, Mode::Query).expect("request"))
}

fn live(p: &Presenter) -> Capture {
    source(p).find_capture().expect("unmarked")
}

fn caret(p: &mut Presenter, byte: usize) {
    p.select_source(
        &source(p),
        Selection::caret(Anchor {
            byte,
            affinity: Affinity::After,
        }),
    )
    .expect("select");
}

#[test]
fn one_scan_supports_every_step_and_keeps_history() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("BETA")?;
    assert_eq!((find.case(), find.wraps()), (Case::Insensitive, true));
    let before = document(&p);
    let result = query(&p, &mut find);
    assert_eq!(result.hits(), &Hits::Text(vec![FIRST, SECOND, LAST]));
    for (direction, expected, index, wrapped) in [
        (Direction::Next, FIRST, 0, true),
        (Direction::Next, SECOND, 1, false),
        (Direction::Previous, FIRST, 0, false),
        (Direction::Previous, LAST, 2, true),
    ] {
        let capture = live(&p);
        assert!(result.matches(&find, &capture));
        let step = result
            .step(&capture.position, direction, true)?
            .expect("match");
        assert_eq!((step.index, step.wrapped), (index, wrapped));
        result.jump_source(&find, &mut p, &step.hit)?;
        assert_eq!(source(&p).selected(), expected);
        assert_eq!(result.current(&live(&p).position)?, Some(index));
    }
    assert_eq!(document(&p), before);
    p.source_command(&source(&p), SourceCommand::Undo)
        .expect("undo");
    assert!(editor(&p).session.text().is_empty());
    assert!(p.present().undo.activation.is_none());
    Ok(())
}

#[test]
fn extension_uses_origin_and_manual_step_resets_it() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), "ab ab")?;
    caret(&mut p, 0);
    let mut find = Find::open("a")?;
    for (q, expected) in [("a", 0..1), ("ab", 0..2)] {
        find.set_query(q)?;
        let result = query(&p, &mut find);
        let step = result.automatic(&mut find, &live(&p))?.expect("first");
        result.jump_source(&find, &mut p, &step.hit)?;
        assert_eq!(source(&p).selected(), expected);
        assert_eq!(result.automatic(&mut find, &live(&p))?, None);
    }
    let result = query(&p, &mut find);
    let next = result
        .manual(&mut find, &live(&p), Direction::Next)?
        .expect("second");
    result.jump_source(&find, &mut p, &next.hit)?;
    assert_eq!(source(&p).selected(), 3..5);
    assert_eq!(result.automatic(&mut find, &live(&p))?, None);
    find.set_query("a")?;
    let result = query(&p, &mut find);
    assert_eq!(
        result.automatic(&mut find, &live(&p))?.expect("match").hit,
        Hit::Text(3..4)
    );
    Ok(())
}

#[test]
fn moved_caret_keeps_hits_but_spends_automatic_selection() -> Result<(), Rejection> {
    let mut p = note();
    let mut find = Find::open("beta")?;
    for restore in [false, true] {
        let saved = source(&p).selection();
        let pending = p.find_request(&mut find, Mode::Query)?;
        caret(&mut p, LAST.start);
        if restore {
            p.select_source(&source(&p), saved)?;
        }
        let reply = scan(pending);
        let capture = live(&p);
        assert!(reply.matches(&find, &capture));
        assert_eq!(reply.automatic(&mut find, &capture)?, None);
        let step = reply
            .step(&capture.position, Direction::Next, true)?
            .expect("match");
        assert_eq!(step.hit, Hit::Text(if restore { FIRST } else { LAST }));
        reply.jump_source(&find, &mut p, &step.hit)?;
    }
    let passive = scan(p.find_request(&mut find, Mode::Passive)?);
    assert_eq!(passive.automatic(&mut find, &live(&p))?, None);
    Ok(())
}

#[test]
fn latest_request_alone_can_spend_guard() -> Result<(), Rejection> {
    let p = note();
    let mut find = Find::open("beta")?;
    let old = p.find_request(&mut find, Mode::Query)?;
    let new = query(&p, &mut find);
    let old = scan(old);
    assert_eq!(old.automatic(&mut find, &live(&p)), Err(Rejection::Stale));
    assert!(new.automatic(&mut find, &live(&p))?.is_some());
    for change in 0..4 {
        let pending = p.find_request(&mut find, Mode::Query)?;
        match change {
            0 => {
                find.set_case(Case::Exact);
                find.set_case(Case::Insensitive);
            }
            1 => {
                find.set_wrap(false);
                find.set_wrap(true);
            }
            2 => {
                find.dismiss();
                find.set_query("beta")?;
                assert!(!find.is_open());
                assert!(p.find_request(&mut find, Mode::Query).is_err());
                find.reopen();
            }
            _ => {
                find.set_query("other")?;
                find.set_query("beta")?;
            }
        }
        let late = scan(pending);
        assert!(!late.matches(&find, &live(&p)));
        assert!(!late.matches(&Find::open("beta")?, &live(&p)));
    }
    Ok(())
}

#[test]
fn clean_source_and_binding_survive_only_the_jump() -> Result<(), Rejection> {
    let mut p = Presenter::source_fixture();
    let before = document(&p);
    assert!(!before.2 && !before.3);
    let mut find = Find::open(&before.0[..1])?;
    let result = query(&p, &mut find);
    let step = result.automatic(&mut find, &live(&p))?.expect("match");
    result.jump_source(&find, &mut p, &step.hit)?;
    assert_eq!(document(&p), before);
    for _ in 0..2 {
        let view = p.present().view_destination().expect("other view");
        p.activate(view.activation.expect("switch"));
    }
    assert_eq!(
        result.jump_source(&find, &mut p, &step.hit),
        Err(Rejection::Stale)
    );
    Ok(())
}

#[test]
fn wrapping_to_only_match_retires_queued_input() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), "Kappa")?;
    let mut find = Find::open("kappa")?;
    let result = query(&p, &mut find);
    for _ in 0..2 {
        let early = source(&p);
        let step = result
            .step(&live(&p).position, Direction::Next, true)?
            .expect("only match");
        assert!(step.wrapped);
        assert_eq!(step.hit, Hit::Text(0..7));
        result.jump_source(&find, &mut p, &step.hit)?;
        assert_eq!(p.replace_source(&early, "!"), Err(Rejection::Stale));
    }
    assert_eq!(
        result.step(&live(&p).position, Direction::Previous, false)?,
        None
    );
    Ok(())
}

#[test]
fn invalid_ranges_and_kinds_cannot_change_selection() -> Result<(), Rejection> {
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), "aø🌱b")?;
    let before = document(&p);
    for needle in ["", "absent", "a"] {
        let mut find = Find::open(needle)?;
        let result = query(&p, &mut find);
        for at in [2, 4, 5, 6, 9, usize::MAX] {
            for direction in [Direction::Next, Direction::Previous] {
                assert_eq!(
                    result.step(&Position::Text(at..at), direction, true),
                    Err(Rejection::InvalidRange)
                );
                let at_end = result.step(&Position::Text(8..8), direction, true)?;
                assert_eq!(at_end.is_some(), needle == "a");
            }
        }
        for hit in [
            Hit::Text(2..3),
            Hit::Text(0..9),
            Hit::Text(3..3),
            Hit::Cell(0, 0),
        ] {
            assert_eq!(
                result.jump_source(&find, &mut p, &hit),
                Err(Rejection::InvalidRange)
            );
        }
    }
    assert_eq!(source(&p).selected(), 8..8);
    assert_eq!(document(&p), before);
    Ok(())
}

#[test]
fn field_rules_and_cancellation() -> Result<(), Rejection> {
    let mut find = Find::open(&"ø".repeat(512))?;
    assert_eq!(find.set_query(&"ø".repeat(513)), Err(Rejection::TooLarge));
    assert_eq!(find.query().len(), 1024);
    for value in ["a\nb", "a\tb", "\u{2028}"] {
        assert!(matches!(Find::open(value), Err(Rejection::RawControl)));
    }
    let mut p = Presenter::untitled();
    p.replace_source(&source(&p), &"a".repeat(pell_actions::EDITABLE_LIMIT))?;
    find.set_query("a")?;
    let mut polls = 0;
    assert!(
        p.find_request(&mut find, Mode::Query)?
            .run(|| {
                polls += 1;
                polls == 4
            })?
            .is_none()
    );
    assert_eq!(polls, 4);
    let reply = query(&p, &mut find);
    assert!(matches!(reply.hits(), Hits::Text(h) if h.len() == pell_actions::EDITABLE_LIMIT));
    Ok(())
}

#[test]
fn binary_steps_agree_with_the_nonoverlapping_stream() -> Result<(), Rejection> {
    let long = "Straße STRAẞE ſtraße Kelvin kelvin ΣΟΦΟΣ σοφος\r\nE\r\nſ\n".repeat(300);
    for text in ["aaa", "aaaa", "ab ab ab", "xabx", long.as_str()] {
        let mut p = Presenter::untitled();
        p.replace_source(&source(&p), text)?;
        for case in [Case::Exact, Case::Insensitive] {
            for needle in ["aa", "ab", "ſtraße", "KELVIN", "σοφος", "K", "Σ", "x"] {
                let mut find = Find::open(needle)?;
                find.set_case(case);
                let result = query(&p, &mut find);
                let Hits::Text(stream) = result.hits() else {
                    panic!("text")
                };
                for at in (0..=text.len()).filter(|&i| {
                    text.is_char_boundary(i) && (i < 80 || i % 4096 < 12 || i == text.len())
                }) {
                    for wrap in [false, true] {
                        for direction in [Direction::Next, Direction::Previous] {
                            let (candidate, fallback) = match direction {
                                Direction::Next => {
                                    (stream.iter().find(|r| r.start >= at), stream.first())
                                }
                                Direction::Previous => {
                                    (stream.iter().rev().find(|r| r.end <= at), stream.last())
                                }
                            };
                            let expected = candidate
                                .map(|r| (Hit::Text(r.clone()), false))
                                .or_else(|| {
                                    fallback
                                        .filter(|_| wrap)
                                        .map(|r| (Hit::Text(r.clone()), true))
                                });
                            let actual = result.step(&Position::Text(at..at), direction, wrap)?;
                            assert_eq!(
                                actual.map(|s| (s.hit, s.wrapped)),
                                expected,
                                "{case:?} {needle} {at}"
                            );
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn decoded_cells_include_full_values_and_only_complete_records() -> Result<(), Rejection> {
    let input = format!(
        "a,b,\"say \"\"hi\"\"\"\n\"First\nSecond\",\"York\"!\n{}beta beta\n\"beta",
        "x".repeat(300)
    );
    let mut grid = synthetic(input.as_bytes(), COMMA).expect("fixture");
    assert!(matches!(
        grid.index().state(),
        table::TableState::Stopped(_)
    ));
    for (needle, cells) in [
        ("say \"hi\"", vec![(0, 2)]),
        ("a,b", vec![]),
        ("second", vec![(1, 0)]),
        ("York", vec![(1, 1)]),
        ("beta", vec![(2, 0)]),
        ("", vec![]),
        ("1", vec![]),
    ] {
        let mut find = Find::open(needle)?;
        let result = scan(grid.find_request(&mut find, Mode::Query)?);
        assert_eq!(result.hits(), &Hits::Cells(cells), "{needle}");
        assert_eq!(result.hidden_rows(), 0);
        for invalid in [Hit::Cell(2, 1), Hit::Cell(3, 0), Hit::Text(0..1)] {
            assert_eq!(
                result.jump_table(&find, &mut grid, &invalid),
                Err(Rejection::InvalidRange)
            );
        }
        assert_eq!(grid.selected, None);
    }
    Ok(())
}

#[test]
fn display_order_drives_steps_and_only_accepted_order_retires_hits() -> Result<(), Rejection> {
    let mut grid = synthetic(b"B,x,x\nC,x\nA,x", COMMA).expect("fixture");
    let mut find = Find::open("x")?;
    let original = scan(grid.find_request(&mut find, Mode::Query)?);
    let order = || Order {
        sort: Some((0, Ascending)),
        filter: None,
    };
    let pending = grid.start_order(order()).expect("start");
    assert!(original.matches(&find, &grid.find_capture()));
    let during = scan(grid.find_request(&mut find, Mode::Passive)?);
    grid.cancel_order();
    assert!(pending.run(|| false).is_err());
    assert_eq!(
        during.hits(),
        &Hits::Cells(vec![(0, 1), (0, 2), (1, 1), (2, 1)])
    );
    assert!(during.matches(&find, &grid.find_capture()));
    let sorted = grid
        .start_order(order())
        .expect("start")
        .run(|| false)
        .expect("sort");
    grid.accept_order(sorted).expect("accept");
    assert_eq!(
        during.jump_table(&find, &mut grid, &Hit::Cell(0, 1)),
        Err(Rejection::Stale)
    );
    grid.set_selected(None);
    let result = scan(grid.find_request(&mut find, Mode::Passive)?);
    assert_eq!(result.automatic(&mut find, &grid.find_capture())?, None);
    assert_eq!(
        result.hits(),
        &Hits::Cells(vec![(2, 1), (0, 1), (0, 2), (1, 1)])
    );
    for (direction, cell, wrapped) in [
        (Direction::Previous, (1, 1), false),
        (Direction::Next, (2, 1), true),
        (Direction::Next, (0, 1), false),
        (Direction::Next, (0, 2), false),
        (Direction::Previous, (0, 1), false),
        (Direction::Previous, (2, 1), false),
        (Direction::Previous, (1, 1), true),
    ] {
        let step = result
            .step(&grid.find_capture().position, direction, true)?
            .expect("step");
        assert_eq!(step.wrapped, wrapped);
        result.jump_table(&find, &mut grid, &step.hit)?;
        assert_eq!(grid.selected, Some(cell));
        assert!(grid.take_reveal());
        assert_eq!(
            result.current(&grid.find_capture().position)?,
            Some(step.index)
        );
    }
    grid.set_selected(Some((2, 1)));
    assert!(grid.select_all_data());
    assert!(grid.selection_count() > 1);
    let next = result
        .manual(&mut find, &grid.find_capture(), Direction::Next)?
        .expect("next from active cell");
    assert_eq!(next.hit, Hit::Cell(0, 1));
    result.jump_table(&find, &mut grid, &next.hit)?;
    assert_eq!(grid.selection_count(), 1);
    grid.set_header(true);
    assert!(!result.matches(&find, &grid.find_capture()));
    Ok(())
}

#[test]
fn filter_counts_exclude_a_retained_heading_even_without_hits() -> Result<(), Rejection> {
    let mut grid = synthetic(b"x,group\nx,keep\nx,omit", COMMA).expect("fixture");
    let mut find = Find::open("x")?;
    for (header, filter, records, hidden) in [
        (false, "keep", vec![1], 2),
        (true, "keep", vec![0, 1], 1),
        (true, "none", vec![0], 2),
        (false, "none", vec![], 3),
        (true, "", vec![0, 1, 2], 0),
    ] {
        grid.set_header(header);
        let before = scan(grid.find_request(&mut find, Mode::Passive)?);
        let order = Order {
            sort: Some((0, Ascending)),
            filter: Some((1, filter.into())),
        };
        let reply = grid
            .start_order(order)
            .expect("start")
            .run(|| false)
            .expect("filter");
        grid.accept_order(reply).expect("accept");
        assert!(!before.matches(&find, &grid.find_capture()));
        for needle in ["x", "absent"] {
            find.set_query(needle)?;
            let result = scan(grid.find_request(&mut find, Mode::Passive)?);
            let expected = if needle == "x" {
                records.iter().map(|&r| (r, 0)).collect()
            } else {
                vec![]
            };
            assert_eq!(result.hits(), &Hits::Cells(expected));
            assert_eq!(result.hidden_rows(), hidden);
            if hidden > 0 {
                assert_eq!(
                    result.jump_table(&find, &mut grid, &Hit::Cell(2, 0)),
                    Err(Rejection::InvalidRange)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn grid_generation_and_explicit_interrupt_guard_automatic_selection() -> Result<(), Rejection> {
    let mut grid = synthetic(b"x,x\nx,x", COMMA).expect("fixture");
    grid.set_selected(Some((0, 1)));
    let mut find = Find::open("x")?;
    for action in 0..3 {
        let pending = grid.find_request(&mut find, Mode::Query)?;
        match action {
            0 => {
                grid.set_selected(Some((1, 1)));
                grid.set_selected(Some((0, 1)));
            }
            1 => find.interrupt(),
            _ => {}
        }
        let result = scan(pending);
        let live = grid.find_capture();
        assert!(result.matches(&find, &live));
        let automatic = result.automatic(&mut find, &live)?;
        assert_eq!(
            automatic.map(|s| s.hit),
            (action == 2).then_some(Hit::Cell(0, 1))
        );
        assert_eq!(result.automatic(&mut find, &live)?, None);
    }
    Ok(())
}

#[test]
fn empty_fields_cannot_starve_cancellation() -> Result<(), Rejection> {
    let input = ",\n".repeat(8000);
    let grid = synthetic(input.as_bytes(), COMMA).expect("fixture");
    let mut find = Find::open("absent")?;
    let request = grid.find_request(&mut find, Mode::Query)?;
    let mut polls = 0;
    assert!(
        request
            .run(|| {
                polls += 1;
                polls == 4000
            })?
            .is_none()
    );
    assert_eq!(polls, 4000);
    Ok(())
}
