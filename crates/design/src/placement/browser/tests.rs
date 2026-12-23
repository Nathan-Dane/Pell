use super::*;

const SMALLEST: (f32, f32) = (430., 390.);
const DEFAULT: (f32, f32) = (740., 510.);
const WIDE: (f32, f32) = (1080., 720.);

fn area(left: f32, top: f32, width: f32, height: f32) -> Area {
    Area {
        left,
        top,
        width,
        height,
    }
}

fn button(target: Area, icon: Area) -> Button {
    Button { target, icon }
}

fn open(client: (f32, f32)) -> Placement {
    place(client, 0., DEFAULT_WIDTH)
}

#[test]
fn the_panel_keeps_one_inset_at_every_size() {
    for (client, docked, height) in [
        (SMALLEST, false, 311.),
        (DEFAULT, true, 431.),
        (WIDE, true, 641.),
    ] {
        let place = open(client);
        assert_eq!(place.panel, area(14., 65., 260., height));
        assert_eq!(place.splitter, Some(area(270., 77., 8., height - 24.)));
        assert_eq!(place.docked, docked);
        let start = if docked { DEFAULT_WIDTH } else { 0. };
        assert_eq!((place.pane.start, place.pane.end), (start, client.0));
    }
}

#[test]
fn a_full_panel_covers_the_document_without_moving_it() {
    for client in [SMALLEST, (734., 510.), (735., 510.), DEFAULT, WIDE] {
        for (caption, top) in [(0., 65.), (48., 65.), (80., 80.)] {
            for saved in [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH] {
                let usual = place(client, caption, saved);
                let full = usual.full();
                let expected = area(14., top, client.0 - 28., client.1 - 14. - top);
                assert_eq!(full.panel, expected);
                assert_eq!(full.splitter, None);
                assert_eq!((full.pane, full.docked), (usual.pane, usual.docked));

                // The same rows stay in view, and the tools move to the far end.
                for location in [LocationRow::Hidden, LocationRow::CurrentWithBack] {
                    let (before, after) = (
                        usual.contents(location, true),
                        full.contents(location, true),
                    );
                    assert_eq!(after.visible_rows, before.visible_rows);
                    assert_eq!(after.tree.top, before.tree.top);
                    assert_eq!(after.tree.right(), expected.right() - PANEL_PADDING);
                    assert_eq!(after.sort.target.right(), after.tree.right());
                    assert_eq!(after.search.field.left, before.search.field.left);
                }
            }
        }
    }
    // Sort is now in the far half of the window, so its menu ends with it.
    let sort = open(WIDE).full().contents(LocationRow::Hidden, false).sort;
    let menu = popup(WIDE, sort.target, 120.);
    assert_eq!(menu.left + menu.width, sort.target.right());
}

#[test]
fn a_saved_width_is_capped_by_the_room_beside_a_dock_or_sheet() {
    for (client, docked, saved, reserved) in [
        (430., false, DEFAULT_WIDTH, 274.),
        (430., false, MAX_WIDTH, 365.),
        (484., false, MAX_WIDTH, 419.),
        (485., false, MAX_WIDTH, 420.),
        (734., false, MAX_WIDTH, 420.),
        (734.75, false, DEFAULT_WIDTH, 274.),
        (735., true, DEFAULT_WIDTH, 274.),
        (735., true, MAX_WIDTH, 330.),
        (824., true, MAX_WIDTH, 419.),
        (825., true, MAX_WIDTH, 420.),
        (5120., true, MAX_WIDTH, 420.),
        (1080., true, 0., 210.),
        (1080., true, f32::NAN, 274.),
    ] {
        let place = place((client, 510.), 0., saved);
        assert_eq!(place.docked, docked, "{client}");
        assert_eq!(place.panel.right(), reserved, "{client}");
        assert_eq!(place.panel.width, reserved - 14.);
        let start = if docked { reserved } else { 0. };
        assert_eq!((place.pane.start, place.pane.end), (start, client));
    }
}

#[test]
fn panel_widths_are_whole_pixels() {
    for (client, saved, reserved) in [
        (1080., 300.4, 300.),
        (1080., 300.5, 301.),
        (735.25, MAX_WIDTH, 330.),
        (735.5, MAX_WIDTH, 331.),
        (430.5, MAX_WIDTH, 366.),
    ] {
        assert_eq!(limits(client, saved).width, reserved, "{client}");
    }
    assert_eq!(resize(DEFAULT_WIDTH, 300.5), Some(301.));
    assert_eq!(resize(DEFAULT_WIDTH, 274.4), None);
}

#[test]
fn a_window_that_narrows_on_its_own_keeps_the_saved_width() {
    let shown = [1080., 735., 734., 430., 1080.].map(|client| limits(client, MAX_WIDTH).width);
    assert_eq!(shown, [420., 330., 420., 365., 420.]);
}

#[test]
fn resize_limits_follow_the_window() {
    for (client, max) in [(430., 365.), (734., 420.), (735., 330.), (1080., 420.)] {
        let limits = limits(client, DEFAULT_WIDTH);
        assert_eq!((limits.width, limits.max), (DEFAULT_WIDTH, max));
    }
}

#[test]
fn a_key_steps_from_the_visible_edge_even_when_it_cannot_move() {
    // A dock, then a sheet. Both show less than the saved width.
    for (client, visible, right, left) in [(735., 330., 342., 318.), (430., 365., 377., 353.)] {
        let shown = limits(client, MAX_WIDTH).width;
        assert_eq!(shown, visible);
        assert_eq!(resize(MAX_WIDTH, shown + RESIZE_STEP), Some(right));
        assert_eq!(limits(client, right).width, visible);
        assert_eq!(limits(1080., right).width, right);
        // Repeating the key has nothing more to save.
        assert_eq!(resize(right, shown + RESIZE_STEP), None);

        assert_eq!(resize(MAX_WIDTH, shown - RESIZE_STEP), Some(left));
        assert_eq!(limits(client, left).width, left);
    }
    assert_eq!(resize(MAX_WIDTH, MAX_WIDTH + RESIZE_STEP), None);
    assert_eq!(resize(MIN_WIDTH, MIN_WIDTH - RESIZE_STEP), None);
}

#[test]
fn a_drag_is_measured_from_where_the_visible_edge_began() {
    for (client, start) in [(735., 330.), (430., 365.)] {
        let shown = limits(client, MAX_WIDTH).width;
        assert_eq!(shown, start);
        let mut saved = MAX_WIDTH;
        for (moved, width) in [
            // Movement along the edge saves what is visible.
            (0., start),
            (20.4, start + 20.),
            (500., MAX_WIDTH),
            (-20.4, start - 20.),
            (-500., MIN_WIDTH),
        ] {
            assert_eq!(resize(saved, shown + moved), Some(width));
            assert_eq!(resize(width, shown + moved), None);
            saved = width;
        }
    }
}

#[test]
fn reset_saves_the_default_once() {
    for client in [430., 735., 1080.] {
        assert_eq!(resize(MAX_WIDTH, DEFAULT_WIDTH), Some(DEFAULT_WIDTH));
        assert_eq!(limits(client, DEFAULT_WIDTH).width, DEFAULT_WIDTH);
    }
    assert_eq!(resize(DEFAULT_WIDTH, DEFAULT_WIDTH), None);
}

#[test]
fn a_deeper_native_caption_lowers_the_panel_but_not_its_bottom() {
    for (depth, top) in [(0., 65.), (48., 65.), (65., 65.), (80.5, 80.5)] {
        let panel = place(DEFAULT, depth, DEFAULT_WIDTH).panel;
        assert_eq!((panel.top, panel.bottom()), (top, 496.));
    }
}

#[test]
fn the_toolbar_keeps_its_place_while_filtering() {
    let place = open(DEFAULT);
    let empty = place.contents(LocationRow::Hidden, false);
    assert_eq!(empty.location, None);
    assert_eq!(empty.search.field, area(24., 75., 210., 30.));
    assert_eq!(empty.search.icon, area(32., 82., 16., 16.));
    assert_eq!(empty.search.input, area(54., 75., 172., 30.));
    assert_eq!(empty.search.clear, None);
    assert_eq!(
        empty.sort,
        button(area(236., 75., 28., 30.), area(242., 82., 16., 16.))
    );
    // The row is full: only the usual gap separates search from Sort, and Sort
    // ends level with the tree.
    assert_eq!(empty.sort.target.left - empty.search.field.right(), 2.);
    assert_eq!(empty.sort.target.right(), empty.tree.right());

    let filtered = place.contents(LocationRow::Hidden, true);
    assert_eq!(filtered.search.input, area(54., 75., 138., 30.));
    assert_eq!(
        filtered.search.clear,
        Some(button(area(198., 78., 28., 24.), area(204., 82., 16., 16.)))
    );
    assert_eq!(filtered.search.field, empty.search.field);
    assert_eq!(filtered.sort, empty.sort);
    assert_eq!(filtered.tree, empty.tree);
}

#[test]
fn a_location_row_moves_the_toolbar_and_tree_together() {
    let place = open(DEFAULT);
    let root = place.contents(LocationRow::Hidden, false);
    let away = place.contents(LocationRow::CurrentWithBack, false);
    let location = away.location.expect("location row");
    assert_eq!(
        location.back,
        Some(button(area(24., 74., 26., 30.), area(32., 81., 16., 16.)))
    );
    assert_eq!(
        location.browse,
        button(area(52., 74., 212., 30.), area(58., 81., 16., 16.))
    );
    assert_eq!(location.label, area(82., 74., 176., 30.));
    assert_eq!(away.search.field.top, root.search.field.top + 36.);
    assert_eq!(away.sort.target.top, 111.);
    assert_eq!(away.tree.top, 149.);

    // Without history the location uses the whole row.
    let current = place.contents(LocationRow::Current, false);
    let location = current.location.expect("location row");
    assert_eq!(location.back, None);
    assert_eq!(location.browse.target, area(24., 74., 240., 30.));
    assert_eq!(current.tree, away.tree);
}

#[test]
fn the_tree_shows_only_whole_rows() {
    for (client, root, away) in [(SMALLEST, 7, 6), (DEFAULT, 10, 9), (WIDE, 17, 16)] {
        let place = open(client);
        for (location, top, rows) in [
            (LocationRow::Hidden, 113., root),
            (LocationRow::CurrentWithBack, 149., away),
        ] {
            let contents = place.contents(location, false);
            assert_eq!(contents.visible_rows, rows, "{client:?}");
            assert_eq!(contents.tree, area(24., top, 240., rows as f32 * 34.));
            let spare = place.panel.bottom() - 10. - contents.tree.bottom();
            assert!((0. ..ROW_PITCH).contains(&spare));
        }
    }
    // No partial row appears when a deep caption leaves too little height.
    let short = place((430., 160.), 80., DEFAULT_WIDTH).contents(LocationRow::Current, false);
    assert_eq!((short.visible_rows, short.tree.height), (0, 0.));
}

#[test]
fn scrolling_rests_on_a_row_through_the_end_of_a_large_folder() {
    for (scroll, rows, expected) in [
        (-20., 14, 0.),
        (16., 14, 0.),
        (18., 14, 34.),
        (900., 14, 136.),
        (50., 3, 0.),
        (f32::MAX, 100_000, 3_399_660.),
    ] {
        assert_eq!(snap(scroll, 10, rows), expected);
    }
}

#[test]
fn files_align_with_folders_at_each_depth() {
    let folder = row(240., 0, RowKind::Folder);
    assert_eq!(folder.face, area(0., 0., 240., 32.));
    assert_eq!(folder.target, area(0., 0., 212., 32.));
    assert_eq!(folder.disclosure, Some(area(4., 8., 12., 16.)));
    assert_eq!(folder.icon, area(22., 8., 16., 16.));
    assert_eq!(folder.label, area(44., 8., 168., 16.));
    assert_eq!(folder.context, area(214., 1., 26., 30.));

    let file = row(240., 0, RowKind::File);
    assert_eq!(file.disclosure, None);
    assert_eq!(
        Row {
            disclosure: folder.disclosure,
            ..file
        },
        folder
    );

    let child = row(240., 1, RowKind::File);
    assert_eq!(child.face, area(17., 0., 223., 32.));
    assert_eq!(child.target, area(17., 0., 195., 32.));
    assert_eq!((child.icon.left, child.label.left), (39., 61.));
    assert_eq!(child.label.width, 151.);
    assert_eq!(child.context, folder.context);
}

#[test]
fn deep_rows_keep_room_for_a_name_at_the_narrowest_width() {
    for saved in [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH] {
        let contents = place(WIDE, 0., saved).contents(LocationRow::Hidden, true);
        assert!(contents.search.input.width >= 40.);
        let width = contents.tree.width;
        for (depth, indent) in [(3, 51_f32), (4, 68.), (400, 68.)] {
            let row = row(width, depth, RowKind::Folder);
            assert_eq!(row.face.left, indent.min(width * 0.23));
            assert!((row.face.right() - width).abs() < 0.01);
            assert_eq!(row.context.right(), width);
            assert!(row.label.width >= 60.);
            assert!(row.target.right() < row.context.left);
        }
    }
}

#[test]
fn a_popup_starts_with_its_trigger_and_stays_in_the_window() {
    // Sort and browse in the default panel.
    let sort = open(DEFAULT)
        .contents(LocationRow::Hidden, false)
        .sort
        .target;
    let placed = popup(DEFAULT, sort, 120.);
    assert_eq!((placed.left, placed.top), (236., 111.));
    assert_eq!((placed.width, placed.max_height), (294., 430.));

    // In the smallest window the same control is past the middle. Its menu would
    // end with it, but the left margin comes first.
    let narrow = popup(SMALLEST, sort, 120.);
    assert_eq!(narrow.left, 8.);
    // A control before the middle meets the right margin instead.
    let near = popup(SMALLEST, area(204., 75., 28., 30.), 120.);
    assert_eq!(near.left + near.width, SMALLEST.0 - 8.);
    // Past the middle, it ends with the trigger.
    let far = popup(DEFAULT, area(600., 75., 28., 30.), 120.);
    assert_eq!(far.left + far.width, 628.);

    // The last row leaves no room below.
    let low = popup(DEFAULT, area(238., 420., 26., 30.), 120.);
    assert_eq!(low.top + 120., DEFAULT.1 - 8.);
    // A long one scrolls instead of leaving the window.
    let long = popup(SMALLEST, sort, 900.);
    assert_eq!((long.top, long.max_height), (72., 310.));
}
