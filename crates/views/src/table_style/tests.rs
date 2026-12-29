use super::*;

const TABLE: Layout = Layout {
    columns: 3,
    rows: 6,
    header: true,
    pins: 0,
    total: false,
};
const LIGHT: Theme = Theme {
    dark: false,
    contrast: false,
};

#[test]
fn semantic_colors_leave_authored_ink_empty_fills_and_style_bytes_intact() {
    let palette = TablePalette {
        theme: LIGHT,
        tint: 0x347d27,
        solid: 0xf0f0f0,
        on_solid: 0x161616,
    };
    let mut style = Style::default();
    style.row.ink = Ink::Purple;
    let bytes = style.encode().expect("authored style");
    let grid = style.resolve_with_palette(TABLE, palette);
    let cell = grid
        .cell(Row::Body(0), 1, false, None, 0xffffff)
        .expect("row");
    assert_eq!(cell.ink, LIGHT.ink(Ink::Purple, Ground::Plain));
    assert_eq!((cell.face, cell.band, cell.accent), (None, None, None));
    assert_eq!(cell.below.expect("line").paint.rgb, palette.tint);
    assert_eq!(style.encode().expect("unchanged"), bytes);

    let preview = Preset::Bold.style().preview_with_palette(palette);
    let (header, glyph) = preview.cell(0, 1, 0xffffff).expect("solid header");
    assert_eq!(header.accent.expect("fill").rgb, palette.solid);
    assert_eq!(header.ink.rgb, palette.on_solid);
    assert_eq!(glyph.expect("glyph").paint.rgb, palette.on_solid);

    for preset in [Preset::Heat, Preset::Bars] {
        let preview = preset.style().preview_with_palette(palette);
        let (cell, _) = preview.cell(1, 1, 0xffffff).expect("number");
        let paint = match cell.decoration.expect("mark") {
            Decoration::Heat(paint) | Decoration::Bar { paint, .. } => paint,
        };
        assert_eq!(paint.rgb, palette.tint);
    }
}

#[test]
fn preset_catalog_and_layer_records() {
    // V1 layer bytes in gallery order, from decimals through corners.
    let expected = [
        ("Plain", "000001001010000000"),
        ("Quiet", "000001002000000000"),
        ("Card", "000001001100000203"),
        ("Academic", "000001002010021000"),
        ("Index", "000001001002100000"),
        ("Striped", "001001100100000002"),
        ("Columns", "000001300040000002"),
        ("Strips", "000101000000000122"),
        ("Grid", "001201001200030101"),
        ("Squares", "000001001200030000"),
        ("Editorial", "000001001010011000"),
        ("Ledger", "001002100200030001"),
        ("Bold", "003201001000000102"),
        ("Bars", "010001000010000001"),
        ("Heat map", "020001000000000031"),
    ];
    for (preset, (name, layers)) in Preset::ALL.into_iter().zip(expected) {
        assert_eq!(preset.name(), name);
        let s = preset.style();
        let bytes = s.encode().expect("preset");
        assert_eq!(
            &bytes[41..],
            layers.bytes().map(|b| b - b'0').collect::<Vec<_>>(),
            "{name}"
        );
        assert_eq!(Style::decode(&bytes), Ok(s.clone()));
        let mut text = Style::default();
        use Preset::*;
        match preset {
            Quiet | Card | Strips | Bars | Heat => {
                text.head.weight = Weight::Regular;
                text.head.ink = Ink::Quiet;
                text.total.weight = Some(Weight::Bold);
                text.total.ink = Some(Ink::Normal);
                text.pinned.ink = Some(Ink::Normal);
                if preset == Strips {
                    text.pinned.weight = Some(Weight::Bold)
                }
            }
            Index | Editorial => {
                text.head.case = Case::Upper;
                text.head.size = 11;
                text.head.ink = Ink::Quiet;
                text.pinned = Overrides {
                    case: Some(Case::Typed),
                    size: Some(13),
                    ink: Some(Ink::Normal),
                    ..Default::default()
                };
                text.total = text.pinned.clone();
            }
            Squares => {
                text.head.weight = Weight::Regular;
                text.total.weight = Some(Weight::Bold)
            }
            _ => {}
        }
        if matches!(preset, Index | Editorial | Ledger | Bars | Heat) {
            text.number.align = Some(Align::Right)
        }
        if preset == Editorial {
            text.apply(Change::Font(Font::Serif))
        }
        if preset == Ledger {
            text.apply(Change::Font(Font::Mono))
        }
        assert_eq!(
            (s.head, s.row, s.number, s.pinned, s.total),
            (text.head, text.row, text.number, text.pinned, text.total),
            "{name}"
        );
    }
}

#[test]
fn links_survive_equal_values_and_reconnect_on_toggle() {
    let mut s = Style::default();
    s.number.size = Some(13);
    s.number.font = Some(Font::Family("例 Sans".into()));
    s.number.toggle(&s.row, Toggle::Italic);
    let mut s = Style::decode(&s.encode().expect("encode")).expect("decode");
    s.row.size = 16;
    s.row.ink = Ink::Blue;
    let n = s.number.resolve(&s.row);
    assert_eq!((n.size, n.italic, n.ink), (13, true, Ink::Blue));
    s.number.toggle(&s.row, Toggle::Italic);
    assert_eq!(s.number.italic, None);
    assert_eq!(s.common_font(), None);
    s.apply(Change::Font(Font::Rounded));
    assert_eq!(s.common_font(), Some(&Font::Rounded));
    assert_eq!(s.number.font, None);
    assert_eq!(s.number.size, Some(13));
}

#[test]
fn storage_is_strict_and_bounded() {
    let mut s = Style::default();
    let mut bytes = s.encode().expect("encode");
    for i in 0..bytes.len() {
        assert!(Style::decode(&bytes[..i]).is_err())
    }
    bytes.push(0);
    assert!(Style::decode(&bytes).is_err());
    bytes.pop();
    for (i, b) in [
        (0, 2),
        (1, 255),
        (3, 2),
        (6, 9),
        (16, 3),
        (18, 9),
        (22, 19),
        (58, 4),
    ] {
        let mut bad = bytes.clone();
        bad[i] = b;
        assert!(Style::decode(&bad).is_err(), "{i}");
    }
    assert!(Style::decode(&[1; MAX_BYTES + 1]).is_err());
    for name in ["", " spaced", "new\nline", &"a".repeat(129)] {
        s.head.font = Font::Family(name.into());
        assert!(s.encode().is_err());
    }
    s.head.font = Font::Family("Z".repeat(128));
    s.row.font = s.head.font.clone();
    s.number.font = Some(s.head.font.clone());
    s.pinned.font = s.number.font.clone();
    s.total.font = s.number.font.clone();
    let mut bytes = s.encode().expect("largest");
    assert_eq!(Style::decode(&bytes), Ok(s.clone()));
    bytes[3] = 0xff;
    assert!(Style::decode(&bytes).is_err());
    s.number.size = Some(255);
    assert!(s.encode().is_err());
}

#[test]
fn hidden_layers_and_dependent_choices() {
    let mut s = Preset::Heat.style();
    assert_eq!(s.visible().total_line, TotalLine::None);
    assert_eq!(s.visible().line_shade, None);
    s.apply(Change::Pattern(Pattern::Dashed));
    assert_eq!(
        (s.rows, s.pieces, s.visible().total_line),
        (RowLines::All, Pieces::Whole, TotalLine::Thin)
    );
    s.apply(Change::Corners(Corners::Round));
    assert_eq!(s.surface, Surface::None);
    s.numbers = Numbers::Plain;
    s.apply(Change::Corners(Corners::Large));
    assert_eq!(s.surface, Surface::Pale);
    s.apply(Change::FillShade(Shade::Clear));
    assert_eq!(s.fill, Fill::Alternate);
    s.apply(Change::Pieces(Pieces::Cells));
    s.apply(Change::Stroke(Stroke::Double));
    assert_eq!(s.visible().edge, Edge::Frame);
    s.apply(Change::Columns(ColumnLines::Pinned));
    assert_eq!(s.pieces, Pieces::Whole);
}

fn scan(values: &[&str]) -> Option<Scale> {
    let mut scan = ColumnScan::default();
    for value in values {
        scan.push(value)
    }
    scan.finish()
}

#[test]
fn codes_and_years_keep_numeric_alignment_and_marks_without_decimals() {
    let grid = Preset::Bars.style().resolve(TABLE, LIGHT);
    for values in [["0042", "0084"], ["1999", "2026"]] {
        let scale = scan(&values).expect("numeric column");
        assert_eq!(scale.display(values[0], Places::Two), values[0]);
        let mark = scale.mark(values[0]).expect("numeric mark");
        assert_eq!(mark.heat, 0.);
        assert_eq!(scale.mark(values[1]).expect("upper bound").heat, 1.);
        let cell = grid
            .cell(Row::Body(0), 0, true, Some(mark), 0xffffff)
            .expect("cell");
        assert_eq!((cell.role, cell.align), (Role::Number, Align::Right));
        assert!(matches!(cell.decoration, Some(Decoration::Bar { .. })));
    }
    let mixed = scan(&["1999", "100"]).expect("ordinary integers");
    assert_eq!(mixed.display("1999", Places::Two), "1999.00");
}

#[test]
fn numeric_threshold_and_decimal_display() {
    for column in [
        &["12:00", "2026-01-02"][..],
        &["42", ""],
        &["1", "2", "3", "no"],
    ] {
        assert!(scan(column).is_none());
    }
    let scale = scan(&["1.005", "−0.01", "USD 10.99", "$3.12", "?", " "]).expect("80 percent");
    assert_eq!(scale.places(), 3);
    for (input, expected) in [
        ("1.005", "1.01"),
        ("−1.005", "−1.01"),
        ("-0.004", "0.00"),
        ("USD 9,999.995", "USD 10,000.00"),
        ("1,25 €", "1,25 €"),
        ("1:00", "1:00"),
        ("12/10", "12/10"),
        ("1.2.3", "1.2.3"),
    ] {
        assert_eq!(scale.display(input, Places::Two), expected);
        assert_eq!(scale.display(input, Places::Auto), input);
    }
    let scale = scan(&["1,2", "3"]).expect("decimal comma");
    assert_eq!(scale.display("3", Places::Four), "3,0000");
    assert_eq!(scale.display("−1,5", Places::Zero), "−2");
}

#[test]
fn bars_share_zero_and_heat_uses_extrema() {
    let scale = scan(&["-2", "6"]).expect("scale");
    assert_eq!(
        scale.mark("-2"),
        Some(Mark {
            from: 0.,
            to: 0.25,
            heat: 0.
        })
    );
    assert_eq!(
        scale.mark("6"),
        Some(Mark {
            from: 0.25,
            to: 1.,
            heat: 1.
        })
    );
    assert_eq!(
        scan(&["0", "0"]).expect("zero").mark("0"),
        Some(Mark {
            from: 0.,
            to: 0.,
            heat: 0.5
        })
    );
    assert!(scale.mark("2025-01-01").is_none());
}

#[test]
fn pin_and_total_are_explicit_and_never_implicit() {
    let mut s = Preset::Bold.style();
    s.numbers = Numbers::Bars;
    s.total_fill = Accent::Soft;
    s.total.size = Some(18);
    let mark = Some(Mark {
        from: 0.,
        to: 1.,
        heat: 1.,
    });
    let plain = s.resolve(TABLE, LIGHT);
    let first = plain
        .cell(Row::Body(5), 0, true, mark, 0xffffff)
        .expect("body");
    assert_eq!(first.role, Role::Number);
    assert!(first.decoration.is_some() && first.accent.is_none() && plain.total_rule().is_none());
    let grid = s.resolve(
        Layout {
            pins: 9,
            total: true,
            ..TABLE
        },
        LIGHT,
    );
    assert_eq!(grid.layout().pins, 2);
    let pin = grid
        .cell(Row::Body(0), 0, true, mark, 0xffffff)
        .expect("pin");
    assert_eq!(pin.accent, Some(paint(0x42536f, 1.)));
    assert_eq!(pin.ink.rgb, 0xffffff);
    assert!(pin.decoration.is_none() && pin.below.is_none());
    let total = grid
        .cell(Row::Body(5), 0, true, mark, 0xffffff)
        .expect("total");
    assert_eq!(
        (total.role, total.text.size, total.accent),
        (Role::Total, 18, Some(LIGHT.slate(0.065)))
    );
    assert!(total.decoration.is_none() && total.right.is_none());
    assert_eq!(grid.total_rule().expect("line").0, 0);
    let single = s.resolve(
        Layout {
            columns: 1,
            pins: 1,
            rows: 0,
            total: true,
            ..TABLE
        },
        LIGHT,
    );
    assert_eq!(single.layout().pins, 0);
    assert!(single.total_rule().is_none());
    assert!(
        single
            .cell(Row::Body(0), 0, false, None, 0xffffff)
            .is_none()
    );
}

#[test]
fn stripe_offsets_fifth_rules_and_miniature_inputs() {
    let mut s = Preset::Columns.style();
    s.pinned_fill = Accent::Soft;
    let grid = s.resolve(Layout { pins: 1, ..TABLE }, LIGHT);
    assert!(
        grid.cell(Row::Header, 1, false, None, 0xffffff)
            .expect("head")
            .band
            .is_none()
    );
    assert_eq!(
        grid.cell(Row::Header, 2, false, None, 0xffffff)
            .expect("head")
            .band,
        Some(LIGHT.slate(0.06))
    );
    let quiet = Preset::Quiet.style().resolve(TABLE, LIGHT);
    for i in 0..6 {
        assert_eq!(
            quiet
                .cell(Row::Body(i), 0, false, None, 0xffffff)
                .expect("row")
                .below
                .is_some(),
            i == 4
        )
    }
    let preview = Preset::Heat.style().preview(LIGHT);
    let (cell, glyph) = preview.cell(1, 1, 0xffffff).expect("preview");
    assert_eq!(cell.decoration, Some(Decoration::Heat(LIGHT.slate(0.34))));
    assert_eq!(glyph.expect("capsule").x, 28.5);
    assert!(
        preview
            .cell(4, 1, 0xffffff)
            .expect("empty glyph")
            .1
            .is_none()
    );
    assert_eq!(
        preview
            .metrics
            .insets(Pieces::Cells, false, true, true, false),
        [0., 0.8, 0.8, 0.8]
    );
    assert_eq!(preview.grid.metrics(false, 27., 1.).radius, 3.);
    assert_eq!(preview.grid.metrics(false, 28., 1.).radius, 5.);
}

#[test]
fn capitals_are_display_only_and_never_change_inherited_size() {
    let s = Preset::Index.style();
    let value = "Straße";
    assert_eq!(s.head.case.display(value), "STRASSE");
    assert_eq!(s.head.tracking_em(), 0.055);
    let pin = s.pinned.resolve(&s.head);
    assert_eq!(pin.case.display(value), "Straße");
    assert_eq!((s.head.size, pin.size), (11, 13));
}

#[test]
fn surface_tints_preserve_row_stripes_authored_ink_and_style_bytes() {
    for dark in [false, true] {
        let theme = Theme { dark, ..LIGHT };
        let palette = TablePalette {
            tint: 0x97d889,
            ..TablePalette::from(theme)
        };
        let paper = if dark { 0x171717 } else { 0xffffff };
        let mut style = Preset::Strips.style();
        style.row.ink = Ink::Purple;
        for surface in [Surface::None, Surface::Pale, Surface::Raised] {
            style.surface = surface;
            let bytes = style.encode().expect("style");
            let grid = style.resolve_with_palette(TABLE, palette);
            let row = grid.cell(Row::Body(1), 1, false, None, paper).expect("row");
            assert_eq!(row.text.ink, Ink::Purple);
            match surface {
                Surface::None => assert_eq!(row.face, None),
                Surface::Pale if !dark => assert_eq!(row.face, Some(palette.stripe(Shade::Quiet))),
                Surface::Pale | Surface::Raised => {
                    let face = row.face.expect("surface");
                    assert_ne!(
                        face.over(paper),
                        theme.face(surface).expect("legacy").over(paper)
                    );
                    assert_eq!(face.alpha == 1., surface == Surface::Raised);
                }
            }
            assert_eq!(style.encode().expect("unchanged"), bytes);
            let legacy = style.resolve(TABLE, theme);
            if surface != Surface::Pale || dark {
                assert_eq!(
                    legacy
                        .cell(Row::Body(1), 1, false, None, paper)
                        .expect("row")
                        .face,
                    theme.face(surface)
                );
            }
        }
    }
}

#[test]
fn pale_separate_rows_share_the_striped_band_only_in_light_windows() {
    let face = |preset: Preset, theme: Theme| {
        let style = preset.style().resolve(TABLE, theme);
        let cell = style
            .cell(Row::Body(1), 0, false, None, 0xf8f8f9)
            .expect("second body row paint");
        (cell.face, cell.band)
    };
    let stripe = face(Preset::Striped, LIGHT).1;
    assert!(stripe.is_some());
    assert_eq!(face(Preset::Strips, LIGHT), (stripe, None));
    for preset in [Preset::Grid, Preset::Bold] {
        assert_eq!(face(preset, LIGHT).0, LIGHT.face(Surface::Pale));
    }
    let dark = Theme {
        dark: true,
        ..LIGHT
    };
    assert_eq!(face(Preset::Strips, dark).0, dark.face(Surface::Pale));
}

#[test]
fn ambiguous_punctuation_and_unrelated_units_do_not_imply_quantities() {
    let integers = scan(&["2", "3"]).expect("integers");
    assert_eq!(
        integers.display("1'234,567,890", Places::Two),
        "1'234,567,890"
    );
    assert_eq!(integers.display("1,234,567", Places::Two), "1,234,567.00");
    assert_eq!(integers.display("1,234", Places::Two), "1,234");
    for body in [["2.50", "1,25"], ["1,25", "2.50"]] {
        assert_eq!(
            scan(&body).expect("mixed").display("3", Places::Two),
            "3.00"
        );
        assert_eq!(
            scan(&body).expect("mixed").display("1,234", Places::Two),
            "1,234"
        );
    }
    let decimal = scan(&["1,25", "2,50"]).expect("decimal comma");
    assert_eq!(decimal.display("1,234", Places::Two), "1,234");
    for values in [["1,234", "2,345"], ["1,25", "1,234"], ["1,234", "1,25"]] {
        let scale = scan(&values).expect("numeric alignment");
        for value in values {
            assert_eq!(scale.display(value, Places::Two), value);
            assert!(scale.mark(value).is_none());
        }
    }
    assert!(
        scan(&["10 kg", "15 km"])
            .expect("numbers")
            .mark("10 kg")
            .is_none()
    );
    assert!(
        scan(&["-10 kg", "15 kg"])
            .expect("numbers")
            .mark("-10 kg")
            .is_some()
    );
}

#[test]
fn malformed_groups_never_contribute_to_marks_or_decimal_display() {
    for bad in ["1234,567", "1,234,56", "1234,567.89", "1234’567"] {
        for pair in [["2.50", bad], [bad, "2.50"]] {
            assert!(scan(&pair).is_none());
        }
        for body in [["2", "3"], ["3", "2"], ["2.50", "3"], ["3", "2.50"]] {
            let scale = scan(&body).expect("body");
            assert_eq!(scale.display(bad, Places::Two), bad);
            assert_eq!(scale.mark(bad), None);
        }
        let scale = scan(&["1", "2", "3", "4", bad]).expect("80 percent numeric");
        assert_eq!(scale.mark("4").expect("maximum").heat, 1.);
        assert_eq!(scale.mark(bad), None);
    }
    let scale = scan(&["2", "3"]).expect("integers");
    assert_eq!(scale.mark("1,234"), None);
    assert_eq!(scale.display("1,234", Places::Two), "1,234");
    for (raw, expected) in [
        ("1,234,567", "1,234,567.00"),
        ("1234,56", "1234,56"),
        ("1234", "1234.00"),
        ("1,234.56", "1,234.56"),
    ] {
        assert_eq!(scale.display(raw, Places::Two), expected);
        assert!(scale.mark(raw).is_some());
    }
}
