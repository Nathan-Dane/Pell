use super::*;
use pell_views::{file_type::FileType, tool::Tool};
use std::{collections::HashSet, f32::consts::TAU, fmt::Write as _};

const WEIGHTS: [f32; 5] = [500., 550., 600., 650., 700.];
/// The weights in the shared file. Those between are in proportion.
const MASTERS: [f32; 3] = [500., 600., 700.];

fn drawings() -> impl Iterator<Item = (Icon, IconSize)> {
    let sizes = |&icon| IconSize::ALL.map(|size| (icon, size));
    Icon::ALL.iter().flat_map(sizes)
}

fn drawn(icon: Icon, size: IconSize, weight: f32) -> Drawing {
    drawing(icon, size, IconWeight::new(weight))
}

/// A step's kind and the numbers in it.
fn numbers(step: &Step) -> (char, Vec<f32>) {
    match *step {
        Step::Move(to) => ('M', vec![to.x, to.y]),
        Step::Line(to) => ('L', vec![to.x, to.y]),
        Step::Arc {
            radii,
            large,
            clockwise,
            to,
        } => {
            let flag = |on| if on { 1. } else { 0. };
            let flags = [0., flag(large), flag(clockwise)];
            (
                'A',
                [&[radii.x, radii.y], &flags[..], &[to.x, to.y]].concat(),
            )
        }
        Step::Curve { control, to } => ('Q', vec![control.x, control.y, to.x, to.y]),
        Step::Close => ('Z', vec![]),
    }
}

/// Every kind of step and number in a drawing, in order.
fn outline(drawing: &Drawing) -> (String, Vec<f32>) {
    let mut kinds = String::new();
    let mut all = Vec::new();
    let strokes = drawing
        .strokes
        .iter()
        .map(|stroke| (stroke.width, &stroke.steps));
    for (width, steps) in strokes.chain([(0., &drawing.filled)]) {
        kinds.push('|');
        all.push(width);
        for step in steps {
            let (kind, values) = numbers(step);
            kinds.push(kind);
            all.extend(values);
        }
    }
    (kinds, all)
}

/// The points along each line of an outline.
fn flatten(steps: &[Step]) -> Vec<Vec<Point>> {
    const PIECES: usize = 32;
    let mut lines: Vec<Vec<Point>> = Vec::new();
    for step in steps {
        if let Step::Move(to) = *step {
            lines.push(vec![to]);
            continue;
        }
        let line = lines.last_mut().expect("a line starts with a move");
        let from = *line.last().expect("a started line");
        match *step {
            Step::Move(_) => {}
            Step::Line(to) => line.push(to),
            Step::Close => line.push(line[0]),
            Step::Curve { control, to } => line.extend((1..=PIECES).map(|piece| {
                let t = piece as f32 / PIECES as f32;
                let mix = |a, b, c| (1. - t) * (1. - t) * a + 2. * t * (1. - t) * b + t * t * c;
                Point {
                    x: mix(from.x, control.x, to.x),
                    y: mix(from.y, control.y, to.y),
                }
            })),
            Step::Arc {
                radii,
                large,
                clockwise,
                to,
            } => {
                // Stretch an oval into a circle and back.
                let (radius, stretch) = (radii.x, radii.x / radii.y);
                let (dx, dy) = (to.x - from.x, (to.y - from.y) * stretch);
                let chord = dx.hypot(dy);
                let height = (radius * radius - chord * chord / 4.).max(0.).sqrt();
                let side = if large == clockwise { -height } else { height };
                let x = f32::midpoint(from.x, to.x) - dy / chord * side;
                let y = f32::midpoint(from.y, to.y) * stretch + dx / chord * side;
                let start = (from.y * stretch - y).atan2(from.x - x);
                let end = (to.y * stretch - y).atan2(to.x - x);
                let turn = if clockwise {
                    (end - start).rem_euclid(TAU)
                } else {
                    -(start - end).rem_euclid(TAU)
                };
                line.extend((1..=PIECES).map(|piece| {
                    let angle = start + turn * piece as f32 / PIECES as f32;
                    Point {
                        x: x + radius * angle.cos(),
                        y: (y + radius * angle.sin()) / stretch,
                    }
                }));
            }
        }
    }
    lines
}

/// Which samples of an icon's square are inked.
struct Coverage {
    inked: Vec<bool>,
    side: usize,
}

impl Coverage {
    /// Samples along one logical pixel.
    const FINE: f32 = 10.;

    /// Paint an icon with its lines this much wider.
    fn of(icon: Icon, size: IconSize, weight: f32, wider: f32) -> Self {
        let samples = (side(icon, size) * Self::FINE) as usize;
        let mut painted = Self {
            inked: vec![false; samples * samples],
            side: samples,
        };
        let drawing = drawn(icon, size, weight);
        for stroke in &drawing.strokes {
            for line in flatten(&stroke.steps) {
                for pair in line.windows(2) {
                    painted.line(pair[0], pair[1], (stroke.width + wider) / 2.);
                }
            }
        }
        let shapes = flatten(&drawing.filled);
        painted.fill(&shapes);
        // A filled shape grows at its edge.
        for pair in shapes.iter().flat_map(|shape| shape.windows(2)) {
            painted.line(pair[0], pair[1], wider / 2.);
        }
        painted
    }

    fn at(index: usize) -> f32 {
        (index as f32 + 0.5) / Self::FINE
    }

    fn line(&mut self, from: Point, to: Point, reach: f32) {
        let last = self.side as f32;
        let span = |a: f32, b: f32| {
            let low = ((a.min(b) - reach) * Self::FINE).floor().clamp(0., last);
            let high = ((a.max(b) + reach) * Self::FINE).ceil().clamp(0., last);
            low as usize..high as usize
        };
        let (dx, dy) = (to.x - from.x, to.y - from.y);
        let length = (dx * dx + dy * dy).max(f32::EPSILON);
        for row in span(from.y, to.y) {
            for column in span(from.x, to.x) {
                let (x, y) = (Self::at(column) - from.x, Self::at(row) - from.y);
                let along = ((x * dx + y * dy) / length).clamp(0., 1.);
                if (x - dx * along).hypot(y - dy * along) < reach {
                    self.inked[row * self.side + column] = true;
                }
            }
        }
    }

    fn fill(&mut self, shapes: &[Vec<Point>]) {
        for row in 0..self.side {
            let y = Self::at(row);
            for column in 0..self.side {
                let x = Self::at(column);
                let crossings = shapes
                    .iter()
                    .flat_map(|shape| shape.windows(2))
                    .filter(|pair| (pair[0].y > y) != (pair[1].y > y))
                    .filter(|pair| {
                        let [from, to] = [pair[0], pair[1]];
                        x < from.x + (y - from.y) / (to.y - from.y) * (to.x - from.x)
                    });
                if crossings.count() % 2 == 1 {
                    self.inked[row * self.side + column] = true;
                }
            }
        }
    }

    fn ink(&self) -> usize {
        self.inked.iter().filter(|inked| **inked).count()
    }

    /// How many separate marks there are, and how many gaps they enclose.
    fn parts_and_holes(&self) -> (usize, usize) {
        // An empty border joins everything outside the icon.
        let side = self.side + 2;
        let inked = |cell: usize| {
            let (row, column) = (cell / side, cell % side);
            (1..=self.side).contains(&row)
                && (1..=self.side).contains(&column)
                && self.inked[(row - 1) * self.side + column - 1]
        };
        let mut seen = vec![false; side * side];
        let mut regions = [0, 0];
        for start in 0..side * side {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let ink = inked(start);
            let mut open = vec![start];
            let mut cells = 0;
            while let Some(cell) = open.pop() {
                cells += 1;
                let (row, column) = (cell / side, cell % side);
                let near = [
                    (row > 0).then(|| cell - side),
                    (row + 1 < side).then_some(cell + side),
                    (column > 0).then(|| cell - 1),
                    (column + 1 < side).then_some(cell + 1),
                ];
                for next in near.into_iter().flatten() {
                    if !seen[next] && inked(next) == ink {
                        seen[next] = true;
                        open.push(next);
                    }
                }
            }
            // A few stray samples in a sharp corner are not a gap.
            regions[usize::from(ink)] += usize::from(cells > 4);
        }
        let [empty, parts] = regions;
        (parts, empty - 1)
    }
}

#[test]
fn no_icon_is_clipped() {
    for (icon, size) in drawings() {
        for weight in WEIGHTS {
            let drawing = drawn(icon, size, weight);
            let strokes = drawing.strokes.iter().map(|s| (s.width / 2., &s.steps));
            let mut marks = 0;
            for (reach, steps) in strokes.chain([(0., &drawing.filled)]) {
                for point in flatten(steps).concat() {
                    marks += 1;
                    for place in [point.x, point.y] {
                        let clear = (place - reach).min(side(icon, size) - place - reach);
                        assert!(clear > 0.6, "{icon:?} {size:?} at {weight} leaves {clear}");
                    }
                }
            }
            assert!(marks > 0, "{icon:?} {size:?} is empty");
        }
    }
}

#[test]
fn icons_differ_and_change_evenly_with_weight() {
    let mut seen = HashSet::new();
    for (icon, size) in drawings() {
        let [light, mid, regular, firm, bold] =
            WEIGHTS.map(|weight| outline(&drawn(icon, size, weight)));
        assert!(seen.insert(format!("{size:?}{regular:?}")), "{icon:?}");
        for (between, from, to) in [(&mid, &light, &regular), (&firm, &regular, &bold)] {
            assert_eq!(between.0, from.0, "{icon:?} {size:?}");
            assert_eq!(between.0, to.0, "{icon:?} {size:?}");
            for ((value, from), to) in between.1.iter().zip(&from.1).zip(&to.1) {
                let apart = (value - f32::midpoint(*from, *to)).abs();
                assert!(apart < 0.02, "{icon:?} {size:?} is {apart} off");
            }
        }
    }
    for wrong in [f32::NAN, f32::INFINITY, 0., 900.] {
        let weight = IconWeight::new(wrong).0;
        assert!((500. ..=700.).contains(&weight));
    }
}

#[test]
fn table_tools_keep_their_open_cells_and_separate_marks() {
    for (icon, expected) in [
        (Icon::HeaderRow, (1, 2)),
        (Icon::PinColumns, (1, 2)),
        (Icon::TotalRow, (1, 2)),
        (Icon::CompactSpacing, (4, 0)),
        (Icon::SortRows, (2, 0)),
        (Icon::SortAscending, (4, 0)),
        (Icon::SortDescending, (4, 0)),
        (Icon::Filter, (1, 1)),
    ] {
        for size in IconSize::ALL {
            let painted = Coverage::of(icon, size, 600., 0.);
            assert_eq!(painted.parts_and_holes(), expected, "{icon:?} {size:?}");
        }
    }
}

/// Lines get heavier while every gap stays open, with some to spare.
#[test]
fn gaps_stay_open_at_every_weight() {
    for (icon, size) in drawings() {
        let regular = Coverage::of(icon, size, 600., 0.).parts_and_holes();
        let mut lighter = 0;
        for weight in WEIGHTS {
            let painted = Coverage::of(icon, size, weight, 0.);
            assert_eq!(
                painted.parts_and_holes(),
                regular,
                "{icon:?} {size:?} {weight}"
            );
            assert!(painted.ink() >= lighter, "{icon:?} {size:?} {weight}");
            lighter = painted.ink();
        }
        for (weight, wider) in [(600., 0.7), (700., 0.5)] {
            let squeezed = Coverage::of(icon, size, weight, wider);
            assert_eq!(
                squeezed.parts_and_holes(),
                regular,
                "{icon:?} {size:?} closes at {weight}"
            );
        }
    }
}

/// The upper curve of the S stops above the line, round end included. The lower
/// one starts on the line without showing above it.
#[test]
fn the_strikethrough_line_joins_only_the_lower_curve() {
    for size in IconSize::ALL {
        // The same at every weight.
        let gap = match size {
            IconSize::Small => 1.,
            IconSize::Medium => 1.125,
            IconSize::Large => 1.5,
        };
        for weight in (500..=700).step_by(10) {
            let weight = weight as f32;
            let drawing = drawn(Icon::Strike, size, weight);
            assert!(drawing.filled.is_empty());
            let [stroke] = &drawing.strokes[..] else {
                panic!("one set of lines");
            };
            let lines = flatten(&stroke.steps);
            let [upper, lower, bar] = &lines[..] else {
                panic!("two curves and a line");
            };
            // One unbroken line, wider than the letter.
            let [from, to] = bar[..] else {
                panic!("a straight line");
            };
            assert_eq!(from.y, to.y);
            for point in upper.iter().chain(lower) {
                assert!((from.x..=to.x).contains(&point.x));
            }
            // Half of each line's width lies between their centers.
            let clear = upper
                .iter()
                .map(|point| from.y - point.y - stroke.width)
                .fold(f32::MAX, f32::min);
            assert!(
                (clear - gap).abs() < 0.01,
                "{size:?} at {weight} leaves {clear}"
            );
            // The lower curve is as wide as the line, so none of it shows above
            // the line while its center is no higher.
            assert_eq!(lower[0].y, from.y, "{size:?} at {weight} misses the line");
            assert!(
                lower.iter().all(|point| point.y > from.y - 0.001),
                "{size:?} at {weight} shows above the line"
            );
            // Turned halfway around, the lower curve covers the upper one, so
            // the gap is all that was taken from the letter.
            let side = side(Icon::Strike, size);
            for point in upper {
                let (x, y) = (side - point.x, side - point.y);
                let away = lower.windows(2).map(|pair| {
                    let (dx, dy) = (pair[1].x - pair[0].x, pair[1].y - pair[0].y);
                    let (x, y) = (x - pair[0].x, y - pair[0].y);
                    let along = ((x * dx + y * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                    (x - dx * along).hypot(y - dy * along)
                });
                let away = away.fold(f32::MAX, f32::min);
                assert!(away < 0.02, "{size:?} at {weight} is {away} off");
            }
            let painted = Coverage::of(Icon::Strike, size, weight, 0.);
            assert_eq!(painted.parts_and_holes(), (2, 0), "{size:?} at {weight}");
        }
    }
}

#[test]
fn small_controls_are_heavier_for_their_size() {
    for size in IconSize::ALL {
        for weight in WEIGHTS.map(IconWeight::new) {
            let share = |family: Family| family.stroke(size, weight) / family.side(size);
            assert!(share(Family::Control) > share(Family::Symbol));
        }
    }
    assert_eq!(side(Icon::Search, IconSize::Small), 16.);
    assert_eq!(side(Icon::Close, IconSize::Small), 10.);
    assert_eq!(side(Icon::ChevronDown, IconSize::Small), 10.);
    assert_eq!(side(Icon::Plus, IconSize::Medium), 12.);
    assert_eq!(IconWeight::new(ICON_WEIGHT).0, 500.);
}

/// `FolderOpen` as `folder-open`.
fn id(name: impl std::fmt::Debug) -> String {
    let mut id = String::new();
    for letter in format!("{name:?}").chars() {
        if letter.is_uppercase() && !id.is_empty() {
            id.push('-');
        }
        id.push(letter.to_ascii_lowercase());
    }
    id
}

fn path(steps: &[Step]) -> String {
    let mut path = String::new();
    for step in steps {
        let (kind, values) = numbers(step);
        path.push(kind);
        for (index, value) in values.iter().enumerate() {
            let gap = if index == 0 { "" } else { " " };
            // Adding zero turns a negative zero into zero.
            let value = (value * 1000.).round() / 1000. + 0.;
            write!(path, "{gap}{value}").expect("a string");
        }
    }
    path
}

/// The icons, tools and kinds of file as JSON, for anything not written in Rust.
fn shared() -> String {
    let list = |rows: Vec<String>| rows.join(",\n");
    let icons = Icon::ALL.iter().map(|&icon| {
        let family = if is_control(icon) {
            "control"
        } else {
            "symbol"
        };
        let sizes = IconSize::ALL.map(|size| {
            let weights = MASTERS.map(|weight| {
                let drawing = drawn(icon, size, weight);
                let strokes = drawing
                    .strokes
                    .iter()
                    .map(|line| format!(r#"[{}, "{}"]"#, line.width, path(&line.steps)));
                let strokes = strokes.collect::<Vec<_>>().join(", ");
                let fill = path(&drawing.filled);
                format!(r#"        "{weight}": {{ "strokes": [{strokes}], "fill": "{fill}" }}"#)
            });
            let side = side(icon, size);
            format!("      \"{side}\": {{\n{}\n      }}", list(weights.into()))
        });
        let used = !Icon::UNUSED.contains(&icon);
        let sizes = list(sizes.into());
        format!(
            "    \"{}\": {{\n      \"family\": \"{family}\", \"used\": {used},\n{sizes}\n    }}",
            id(icon)
        )
    });
    let tools = Tool::ALL.iter().map(|&tool| {
        let (name, label, icon) = (id(tool), tool.label(), id(tool.icon()));
        format!(r#"    "{name}": {{ "label": {label:?}, "icon": "{icon}" }}"#)
    });
    let types = FileType::ALL.iter().map(|&kind| {
        let (name, icon, extensions) = (id(kind), id(kind.icon()), kind.extensions());
        format!(r#"    "{name}": {{ "icon": "{icon}", "extensions": {extensions:?} }}"#)
    });
    format!(
        "{{\n  \"icons\": {{\n{}\n  }},\n  \"tools\": {{\n{}\n  }},\n  \"fileTypes\": {{\n{}\n  }}\n}}\n",
        list(icons.collect()),
        list(tools.collect()),
        list(types.collect()),
    )
}

/// Split text into its numbers and everything between them.
fn split(text: &str) -> (Vec<f32>, String) {
    let mut numbers = Vec::new();
    let mut rest = String::new();
    let mut number = String::new();
    for letter in text.chars().chain(['\n']) {
        if letter.is_ascii_digit() || matches!(letter, '-' | '.') {
            number.push(letter);
            continue;
        }
        match number.parse() {
            Ok(value) => {
                numbers.push(value);
                rest.push('#');
            }
            Err(_) => rest.push_str(&number),
        }
        number.clear();
        rest.push(letter);
    }
    (numbers, rest)
}

/// The shared file holds the approved shapes, so this also catches a change to
/// any of them. Set `PELL_WRITE_ICONS` to write it again after an approved one.
#[test]
fn the_shared_icons_match_these() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/icons/icons.json");
    let current = shared();
    if std::env::var_os("PELL_WRITE_ICONS").is_some() {
        std::fs::write(file, &current).expect("write the shared icons");
    }
    let tracked = std::fs::read_to_string(file).expect("the shared icons");
    let ((now, words), (then, tracked_words)) = (split(&current), split(&tracked));
    assert!(
        words == tracked_words,
        "icons, tools or kinds of file changed"
    );
    assert_eq!(now.len(), then.len());
    // Another platform's rounding can move the last digit.
    let moved = now
        .iter()
        .zip(&then)
        .position(|(a, b)| (a - b).abs() > 0.0021);
    assert_eq!(moved, None, "an icon's shape changed");
}
