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
    for (client, docked, edge, top) in [
        (SMALLEST, false, 4., 46.),
        ((630., 510.), false, 4., 46.),
        ((630.5, 510.), false, 8., 50.),
        ((734., 510.), false, 8., 50.),
        ((735., 510.), true, 8., 50.),
        (DEFAULT, true, 8., 50.),
        (WIDE, true, 8., 50.),
    ] {
        let place = open(client);
        let height = client.1 - top - edge;
        assert_eq!(place.panel, area(edge, top, 252., height));
        assert_eq!(
            place.splitter,
            Some(area(edge + 248., top + 12., 8., height - 24.))
        );
        assert_eq!(place.docked, docked);
        let start = if docked { 260. } else { 0. };
        assert_eq!((place.pane.start, place.pane.end), (start, client.0));
    }
}

#[test]
fn a_full_panel_covers_the_document_without_moving_it() {
    for client in [
        SMALLEST,
        (630., 510.),
        (630.5, 510.),
        (734., 510.),
        (735., 510.),
        DEFAULT,
        WIDE,
    ] {
        let edge = header(client.0).edge;
        for caption in [0_f32, 48., 80.] {
            let top = caption.max(42. + edge);
            for saved in [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH] {
                let usual = place(client, caption, saved);
                let full = usual.full();
                let expected = area(edge, top, client.0 - 2. * edge, client.1 - edge - top);
                assert_eq!(full.panel, expected);
                assert_eq!(full.splitter, None);
                assert_eq!((full.pane, full.docked), (usual.pane, usual.docked));

                // The list keeps its place, and the tools move to the far end.
                for location in [LocationRow::Hidden, LocationRow::CurrentWithBack] {
                    let (before, after) = (
                        usual.contents(location, true),
                        full.contents(location, true),
                    );
                    assert_eq!(after.list.top, before.list.top);
                    assert_eq!(after.list.height, before.list.height);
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
        (430., false, DEFAULT_WIDTH, 266.),
        (430., false, MAX_WIDTH, 365.),
        (484., false, MAX_WIDTH, 419.),
        (485., false, MAX_WIDTH, 420.),
        (734., false, MAX_WIDTH, 420.),
        (734.75, false, DEFAULT_WIDTH, 266.),
        (735., true, DEFAULT_WIDTH, 266.),
        (735., true, MAX_WIDTH, 330.),
        (824., true, MAX_WIDTH, 419.),
        (825., true, MAX_WIDTH, 420.),
        (5120., true, MAX_WIDTH, 420.),
        (1080., true, 0., 210.),
        (1080., true, f32::NAN, 266.),
    ] {
        let place = place((client, 510.), 0., saved);
        assert_eq!(place.docked, docked, "{client}");
        assert_eq!(
            place.panel.right(),
            header(client).edge + reserved - 14.,
            "{client}"
        );
        assert_eq!(place.panel.width, reserved - 14.);
        let start = if docked { place.panel.right() } else { 0. };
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
    assert_eq!(resize(DEFAULT_WIDTH, 266.4), None);
}

#[test]
fn a_window_that_narrows_on_its_own_keeps_the_saved_width() {
    let shown = [1080., 735., 734., 430., 1080.].map(|client| limits(client, MAX_WIDTH).width);
    assert_eq!(shown, [420., 330., 420., 365., 420.]);
}

#[test]
fn crossing_the_header_breakpoint_keeps_the_saved_width() {
    let saved = 300.;
    for client in [630., 631.] {
        let fitted = limits(client, saved).width;
        assert_eq!(resize(saved, fitted), None);
        let visible = |width| place((client, 510.), 0., width).panel.width;
        assert_eq!(visible(saved), 286.);
        assert_eq!(visible(resize(saved, fitted + 20.).expect("drag")), 306.);
        assert_eq!(
            visible(resize(saved, fitted - RESIZE_STEP).expect("key")),
            274.
        );
        assert_eq!(visible(resize(saved, DEFAULT_WIDTH).expect("reset")), 252.);
    }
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
    for (depth, top) in [(0., 50.), (48., 50.), (50., 50.), (80.5, 80.5)] {
        let panel = place(DEFAULT, depth, DEFAULT_WIDTH).panel;
        assert_eq!((panel.top, panel.bottom()), (top, 502.));
    }
}

#[test]
fn the_toolbar_keeps_its_place_while_filtering() {
    let place = open(DEFAULT);
    let empty = place.contents(LocationRow::Hidden, false);
    assert_eq!(empty.location, None);
    assert_eq!(empty.search.field, area(16., 58., 206., 30.));
    assert_eq!(empty.search.icon, area(24., 65., 16., 16.));
    assert_eq!(empty.search.input, area(46., 58., 168., 30.));
    assert_eq!(empty.search.clear, None);
    assert_eq!(
        empty.sort,
        button(area(224., 58., 28., 30.), area(230., 65., 16., 16.))
    );
    // The row is full: only the usual gap separates search from Sort, and Sort
    // ends level with the tree.
    assert_eq!(empty.sort.target.left - empty.search.field.right(), 2.);
    assert_eq!(empty.sort.target.right(), empty.tree.right());

    let filtered = place.contents(LocationRow::Hidden, true);
    assert_eq!(filtered.search.input, area(46., 58., 134., 30.));
    assert_eq!(
        filtered.search.clear,
        Some(button(area(186., 61., 28., 24.), area(192., 65., 16., 16.)))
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
        Some(button(area(16., 57., 26., 30.), area(24., 64., 16., 16.)))
    );
    assert_eq!(
        location.browse,
        button(area(44., 57., 208., 30.), area(50., 64., 16., 16.))
    );
    assert_eq!(location.label, area(74., 57., 172., 30.));
    assert_eq!(away.search.field.top, root.search.field.top + 36.);
    assert_eq!(away.sort.target.top, 94.);
    assert_eq!(away.tree.top, 132.);

    // Without history the location uses the whole row.
    let current = place.contents(LocationRow::Current, false);
    let location = current.location.expect("location row");
    assert_eq!(location.back, None);
    assert_eq!(location.browse.target, area(16., 57., 236., 30.));
    assert_eq!(current.tree, away.tree);
}

#[test]
fn the_list_fills_the_panel_from_the_search_at_every_height() {
    for width in [430., 734., 735., 1080.] {
        for height in 390..=760 {
            let place = open((width, height as f32));
            for location in [
                LocationRow::Hidden,
                LocationRow::Current,
                LocationRow::CurrentWithBack,
            ] {
                let contents = place.contents(location, false);
                let (list, tree) = (contents.list, contents.tree);
                assert_eq!(list.top, contents.search.field.bottom());
                assert_eq!(list.bottom(), place.panel.bottom(), "{width} {height}");
                assert_eq!((list.left, list.width), (tree.left, tree.width));

                let rows = rows(list.height, 40);
                assert_eq!(list.top + rows.row_top(0, 0.), list.top + SECTION_GAP);
                assert_eq!(tree.top, list.top + SECTION_GAP);
                assert_eq!(tree.bottom(), place.panel.bottom() - PANEL_PADDING);
            }
        }
    }
    // A deep caption can leave no height at all.
    let short = place((430., 158.), 80., DEFAULT_WIDTH).contents(LocationRow::Current, false);
    assert_eq!((short.list.height, short.tree.height), (0., 0.));
}

/// Scales that round a row's height differently.
const SCALES: [f32; 5] = [1., 1.1, 1.25, 1.5, 2.];

fn rows(viewport: f32, rows: usize) -> List {
    List {
        viewport,
        start: 0.,
        pitch: ROW_PITCH,
        face: ROW_HEIGHT,
        bottom: PANEL_PADDING,
        rows,
    }
}

/// Rounds as GPUI does, with half a device pixel toward zero.
fn snapped(length: f32, scale: f32) -> f32 {
    (length * scale - 0.5).ceil() / scale
}

fn scaled(viewport: f32, rows: usize) -> impl Iterator<Item = List> {
    SCALES
        .into_iter()
        .map(move |scale| at_scale(viewport, rows, scale))
}

fn at_scale(viewport: f32, rows: usize, scale: f32) -> List {
    List {
        pitch: snapped(ROW_PITCH, scale),
        face: snapped(ROW_HEIGHT, scale),
        bottom: snapped(PANEL_PADDING, scale),
        ..self::rows(viewport, rows)
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.01
}

#[test]
fn a_list_rests_clear_of_the_search_and_the_panel_edge() {
    for list in scaled(300., 40) {
        assert_eq!(list.row_top(0, 0.), SECTION_GAP);
        let last = list.row_top(39, list.end()) + list.face;
        let gap = list.pitch - list.face;
        assert!(near(list.viewport - last, list.bottom + gap), "{list:?}");
    }
    // Nothing to scroll.
    assert_eq!(rows(300., 3).end(), 0.);
    assert_eq!(rows(300., 0).end(), 0.);
}

#[test]
fn a_list_ends_where_the_window_stops_scrolling_it() {
    // The kit adds an empty row and lets the part of it beyond the padding hang
    // below the viewport. GPUI then scrolls by its content less its height.
    for scale in SCALES {
        for viewport in [120., 300.] {
            let list = at_scale(viewport, 40, scale);
            let (pitch, padding) = (snapped(ROW_PITCH, scale), snapped(PANEL_PADDING, scale));
            let height = viewport + pitch - padding - SECTION_GAP;
            assert!(near(list.end(), 41. * pitch - height), "{list:?}");
        }
    }
}

#[test]
fn a_row_fades_with_the_part_of_it_in_view() {
    for list in scaled(300., 40) {
        let face = list.face;
        // Leave this much of row 5 below the search.
        let under = |share: f32| {
            let scrolled = list.row_top(5, 0.) + face * (1. - share);
            list.opacity(list.row_top(5, scrolled), ListEnd::Panel)
        };
        for (share, opacity) in [(1., 1.), (0.75, 1.), (0.375, 0.5), (0., 0.), (-1., 0.)] {
            assert!(near(under(share), opacity), "{list:?} {share}");
        }
        // Leave this much of row 20 above the end of the viewport.
        let over = |share: f32, end| {
            let scrolled = list.row_top(20, 0.) + face * share - list.viewport;
            list.opacity(list.row_top(20, scrolled), end)
        };
        for (share, panel, messages) in [
            (1., 1., 1.),
            (0.75, 0.8875, 1.),
            (0.375, 0.71875, 0.5),
            (0., 0.55, 0.),
        ] {
            assert!(near(over(share, ListEnd::Panel), panel), "{list:?} {share}");
            assert!(near(over(share, ListEnd::Messages), messages));
        }
    }
}

#[test]
fn the_first_and_last_rows_are_whole_at_the_top_and_end() {
    for end in [ListEnd::Panel, ListEnd::Messages] {
        for list in scaled(300., 40) {
            assert_eq!(list.opacity(list.row_top(0, 0.), end), 1.);
            assert_eq!(list.opacity(list.row_top(39, list.end()), end), 1.);
        }
        // Every row of a list shorter than its viewport.
        for list in scaled(300., 6) {
            assert!((0..6).all(|row| list.opacity(list.row_top(row, 0.), end) == 1.));
        }
    }
}

#[test]
fn a_row_brought_into_view_stays_clear_of_both_edges() {
    for list in scaled(300., 40) {
        let face = list.face;
        let above = list.reveal(10, list.end());
        assert!(near(list.row_top(10, above), CLEAR_ABOVE * face));
        let below = list.reveal(20, 0.);
        let left = list.viewport - list.row_top(20, below) - face;
        assert!(near(left, CLEAR_BELOW * face), "{list:?}");
        // A row that is already clear moves nothing, also between two stops.
        assert_eq!(list.reveal(20, below + 7.), below + 7.);
        // The top and end come first.
        assert_eq!(list.reveal(0, 500.), 0.);
        assert_eq!(list.reveal(39, 0.), list.end());
        // A row that a filter removed since stands for the last one.
        assert_eq!(list.reveal(900, 0.), list.end());
    }
    assert_eq!(rows(300., 4).reveal(3, 0.), 0.);
    assert_eq!(rows(300., 0).reveal(0, 0.), 0.);
}

#[test]
fn a_list_moves_only_when_it_has_to() {
    let list = rows(300., 40);
    for scrolled in [0., 5., 171.3, list.end()] {
        assert_eq!(list.settle(scrolled, Motion::default()), scrolled);
    }
    // A shorter viewport keeps the end, and the focused row in it.
    let shorter = rows(200., 40);
    let at_end = Motion {
        at_end: true,
        keep: Some(39),
        ..Motion::default()
    };
    assert_eq!(shorter.settle(list.end(), at_end), shorter.end());
    // A focused row that the end no longer shows comes first.
    let higher = Motion {
        keep: Some(20),
        ..at_end
    };
    assert!(shorter.shows(20, shorter.settle(list.end(), higher)));

    // Anywhere else, only a focused row that was cut moves the list.
    let keep = |row| Motion {
        keep: Some(row),
        ..Motion::default()
    };
    assert_eq!(shorter.settle(0., keep(2)), 0.);
    let moved = shorter.settle(0., keep(7));
    assert!(moved > 0. && shorter.shows(7, moved));
    let reveal = Motion {
        reveal: Some(12),
        ..Motion::default()
    };
    assert_eq!(list.settle(0., reveal), list.reveal(12, 0.));
}

#[test]
fn a_change_of_scale_keeps_a_deep_row_where_it_was() {
    let at = |scale| at_scale(300., 2000, scale);
    let (one, larger) = (at(1.), at(1.25));
    assert!(
        near(larger.pitch, 28.8) && near(larger.face, 28.),
        "{larger:?}"
    );
    for (before, after) in [(one, larger), (larger, one)] {
        // The first row in view, and a focused one below it.
        let scrolled = before.row_top(1000, 0.) - 100.;
        let first = (990..1000)
            .find(|&row| before.touches(before.row_top(row, scrolled)))
            .expect("a row above");
        assert!(!after.shows(1000, scrolled), "the offset alone loses it");
        let change = Motion {
            pitch: Some(before.pitch),
            ..Motion::default()
        };
        let moved = after.settle(scrolled, change);
        let (was, is) = (before.row_top(first, scrolled), after.row_top(first, moved));
        assert!((was - is).abs() < 0.05, "{was} {is}");
        assert!(after.shows(1000, moved));
        // One at the very edge can still be cut by it, and comes back whole.
        for row in first..first + 10 {
            let keep = Motion {
                keep: Some(row),
                ..change
            };
            assert!(after.shows(row, after.settle(scrolled, keep)), "{row}");
        }
        // The top stays the top.
        assert_eq!(after.settle(0., change), 0.);
    }
}

#[test]
fn a_whole_row_is_clear_of_the_line_and_of_the_lower_edge() {
    for list in scaled(300., 40) {
        let line = List { start: 4., ..list };
        let rest = |top: f32| line.row_top(12, 0.) - top;
        // Just inside the line, on it, and cut by it.
        assert!(line.shows(12, rest(4.5)));
        assert!(!line.shows(12, rest(1.)));
        assert!(list.shows(12, rest(1.)), "nothing is cut without a line");
        // It comes back clear of the line, not of the search.
        let keep = Motion {
            keep: Some(12),
            ..Motion::default()
        };
        let moved = line.settle(rest(1.), keep);
        assert!(near(line.row_top(12, moved), 4. + CLEAR_ABOVE * line.face));
        // The face alone counts at the lower edge, not the gap after it.
        let touching = line.viewport - line.face;
        assert!(line.shows(12, rest(touching - 0.05)), "{line:?}");
        assert!(!line.shows(12, rest(touching + 0.05)), "{line:?}");
    }
}

#[test]
fn only_rows_that_show_something_are_in_view() {
    for list in scaled(300., 40) {
        let line = List { start: 4., ..list };
        assert!(line.touches(4.1 - line.face) && line.touches(299.9));
        assert!(!line.touches(3.99 - line.face) && !line.touches(300.));
        assert!(line.has_room());
        assert!(
            !List {
                viewport: 4.,
                ..line
            }
            .has_room()
        );
        // A row can lie across a list that has no height left to show it.
        for viewport in [0., line.start] {
            let none = List { viewport, ..line };
            let across = viewport - line.face / 2.;
            assert!(line.touches(across + line.face) && !none.has_room());
            assert!(!none.touches(across), "{none:?}");
        }
        assert!(!rows(0., 40).touches(-15.));
        // Rows that come or go leave the measures alone.
        assert!(line.measures_like(List { rows: 3, ..line }));
        assert!(!line.measures_like(list));
    }
}

#[test]
fn a_corner_rises_from_nothing_to_its_radius() {
    assert_eq!(corner_rise(PANEL_RADIUS), 0.);
    assert_eq!(corner_rise(PANEL_RADIUS + 5.), 0.);
    assert_eq!(corner_rise(0.), PANEL_RADIUS);
    assert!(corner_rise(PANEL_PADDING) < corner_rise(PANEL_PADDING / 2.));
}

#[test]
fn files_align_with_folders_at_each_depth() {
    let folder = row(240., 0, RowKind::Folder);
    assert_eq!(folder.face, area(0., 0., 240., 28.));
    assert_eq!(folder.target, area(0., 0., 212., 28.));
    assert_eq!(folder.disclosure, Some(area(4., 6., 12., 16.)));
    assert_eq!(folder.icon, area(22., 6., 16., 16.));
    assert_eq!(folder.label, area(44., 6., 168., 16.));
    assert_eq!(folder.context, area(214., 0., 26., 28.));
    assert_eq!(folder.unsaved, area(221., 6., 12., 16.));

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
    assert_eq!(child.face, area(16., 0., 224., 28.));
    assert_eq!(child.target, area(16., 0., 196., 28.));
    assert_eq!((child.icon.left, child.label.left), (38., 60.));
    assert_eq!(child.label.width, 152.);
    assert_eq!(child.context, folder.context);
    // The dot keeps its place at every depth and never reaches the name.
    assert_eq!(child.unsaved, folder.unsaved);
    assert!(child.label.right() < child.unsaved.left);
}

#[test]
fn the_line_below_the_tree_holds_two_lines_of_text_and_its_action() {
    const { assert!(LINE_HEIGHT >= 2. * LINE_TEXT) };
    const { assert!(LINE_HEIGHT >= LINE_ACTION_HEIGHT) };
}

#[test]
fn deep_rows_keep_room_for_a_name_at_the_narrowest_width() {
    for saved in [MIN_WIDTH, DEFAULT_WIDTH, MAX_WIDTH] {
        let contents = place(WIDE, 0., saved).contents(LocationRow::Hidden, true);
        assert!(contents.search.input.width >= 40.);
        let width = contents.tree.width;
        for (depth, indent) in [(3, 48_f32), (4, 64.), (400, 64.)] {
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
    assert_eq!((placed.left, placed.top), (224., 94.));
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
