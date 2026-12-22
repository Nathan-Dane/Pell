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
        assert_eq!(place.splitter, area(270., 77., 8., height - 24.));
        assert_eq!(place.docked, docked);
        let start = if docked { DEFAULT_WIDTH } else { 0. };
        assert_eq!((place.pane.start, place.pane.end), (start, client.0));
    }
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
    let limits = limits(1080., DEFAULT_WIDTH);
    assert_eq!(limits.request(300.5), Some(301.));
    assert_eq!(limits.request(274.4), None);
}

#[test]
fn resizing_a_dock_or_sheet_saves_only_a_visible_change() {
    for (client, max) in [(430., 365.), (734., 420.), (735., 330.), (1080., 420.)] {
        let limits = limits(client, DEFAULT_WIDTH);
        assert_eq!((limits.width, limits.max), (DEFAULT_WIDTH, max));
        assert_eq!(limits.request(0.), Some(MIN_WIDTH));
        assert_eq!(limits.request(DEFAULT_WIDTH), None);
        // The choice survives in full even where the window shows less.
        assert_eq!(limits.request(f32::MAX), Some(MAX_WIDTH));
    }
    // Pushing against the window's limit keeps the wider saved width.
    let narrowed = limits(735., MAX_WIDTH);
    assert_eq!(narrowed.width, 330.);
    assert_eq!(narrowed.request(narrowed.width + RESIZE_STEP), None);
    assert_eq!(narrowed.request(narrowed.width - RESIZE_STEP), Some(318.));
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
    assert_eq!(empty.search.field, area(24., 75., 178., 30.));
    assert_eq!(empty.search.icon, area(32., 82., 16., 16.));
    assert_eq!(empty.search.input, area(54., 75., 140., 30.));
    assert_eq!(empty.search.clear, None);
    assert_eq!(
        empty.sort,
        button(area(204., 75., 28., 30.), area(210., 82., 16., 16.))
    );
    assert_eq!(
        empty.add,
        button(area(234., 75., 30., 30.), area(240., 81., 18., 18.))
    );

    let filtered = place.contents(LocationRow::Hidden, true);
    assert_eq!(filtered.search.input, area(54., 75., 106., 30.));
    assert_eq!(
        filtered.search.clear,
        Some(button(area(166., 78., 28., 24.), area(172., 82., 16., 16.)))
    );
    assert_eq!(filtered.search.field, empty.search.field);
    assert_eq!((filtered.sort, filtered.add), (empty.sort, empty.add));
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
