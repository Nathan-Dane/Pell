//! Ease only appearance. Geometry, text and hit testing use the live table.
use pell_views::table_style::{
    CellPaint, ColumnLines, Decoration, Edge, HeaderLine, Numbers, Paint, Resolved, RowLines, Rule,
    Style, TotalLine,
};
use std::time::Instant;

const MAX_SOURCES: usize = 8;

#[derive(Default)]
pub(in crate::content::table) struct Transition {
    target: Option<Style>,
    start: Option<Instant>,
    // Each fraction blends this style into the next, in display order.
    layers: Vec<(Style, f32)>,
}

impl Transition {
    pub(in crate::content::table) fn layers(&self) -> &[(Style, f32)] {
        &self.layers
    }

    pub(in crate::content::table) fn sample(
        &mut self,
        style: &Style,
        reduced: bool,
        now: Instant,
    ) -> bool {
        if self.target.as_ref() != Some(style)
            && let Some(old) = self.target.replace(style.clone())
        {
            let split = old.pieces != style.pieces;
            // Preserve the last displayed composite. A replacement before
            // the first frame contributes nothing and costs no extra layer.
            if self.layers.last().is_none_or(|(_, t)| *t > 0.) {
                self.layers.push((old, 0.));
                let mut remaining = 1.;
                for i in (0..self.layers.len()).rev() {
                    remaining *= 1. - self.layers[i].1;
                    if remaining < 1. / 255. {
                        self.layers.drain(..=i);
                        break;
                    }
                }
                // Bound work even for sustained keyboard auto-repeat.
                if self.layers.len() > MAX_SOURCES {
                    retire(&mut self.layers);
                }
            }
            if split {
                // A perimeter belongs to its original pieces. Retire it
                // permanently, even if a later pick restores that geometry.
                for (source, _) in &mut self.layers {
                    source.edge = Edge::None;
                    source.rows = RowLines::None;
                    source.columns = ColumnLines::None;
                    source.header_line = HeaderLine::None;
                    source.total_line = TotalLine::None;
                }
            }
            self.start = Some(now);
        }
        let Some(start) = self.start else {
            return false;
        };
        let t = now.duration_since(start).as_secs_f32() / 0.16;
        if reduced || t >= 1. {
            self.layers.clear();
            self.start = None;
            return false;
        }
        if let Some((_, progress)) = self.layers.last_mut() {
            *progress = if t == 0. {
                0.
            } else {
                crate::controls::panel::ease(t)
            };
        }
        true
    }
}

// A mark can survive many blends below halfway, even when its source
// contributes almost nothing to linear paint. Fold unit-opacity marks with
// the cell painter's policy, independent of the palette and numeric value.
fn folded_mark(layers: &[(Style, f32)], incoming: &[f32]) -> (Numbers, f32) {
    let paint = Paint { rgb: 0, alpha: 1. };
    let mut mark = None;
    for ((style, _), &t) in layers.iter().zip(incoming) {
        if t == 0. {
            continue;
        }
        let next = match style.numbers {
            Numbers::Plain => None,
            Numbers::Heat => Some(Decoration::Heat(paint)),
            Numbers::Bars => Some(Decoration::Bar {
                from: 0.,
                to: 1.,
                paint,
            }),
        };
        mark = decoration(mark, next, t);
    }
    match mark {
        None => (Numbers::Plain, 0.),
        Some(Decoration::Heat(p)) => (Numbers::Heat, p.alpha),
        Some(Decoration::Bar { paint, .. }) => (Numbers::Bars, paint.alpha),
    }
}

fn retire(layers: &mut Vec<(Style, f32)>) {
    debug_assert_eq!(layers.len(), MAX_SOURCES + 1);
    let mut incoming = [1.; MAX_SOURCES + 1];
    let mut weights = [0.; MAX_SOURCES + 1];
    let mut remaining = 1.;
    for i in (0..layers.len()).rev() {
        if i > 0 {
            incoming[i] = layers[i - 1].1;
        }
        weights[i] = remaining * incoming[i];
        remaining *= 1. - incoming[i];
    }

    let (kind, opacity) = folded_mark(layers, &incoming);
    if kind == Numbers::Plain {
        // With no marks, merge the lightest source into its neighbour.
        let i = (0..MAX_SOURCES)
            .rev()
            .min_by(|&a, &b| weights[a].total_cmp(&weights[b]))
            .expect("older source");
        let (_, next) = layers.remove(i);
        if i > 0 {
            let prior = &mut layers[i - 1].1;
            *prior += (1. - *prior) * next;
        }
        return;
    }

    // Only move weight forward so that old sources continue to decay.
    // Moving to an identical style preserves linear paint, but changing
    // the order can still affect decoration. Score both possibilities.
    let mut best = (true, f32::INFINITY);
    let mut removed = 0;
    for i in 0..MAX_SOURCES {
        for j in i + 1..layers.len() {
            let identical = layers[i].0 == layers[j].0;
            if !identical && j != i + 1 {
                continue;
            }
            let mut candidate = weights;
            candidate[j] += candidate[i];
            candidate[i] = 0.;
            // Each incoming fraction is relative to the inclusive prefix.
            let mut prefix = 0.;
            for weight in &mut candidate {
                prefix += *weight;
                if *weight > 0. {
                    *weight /= prefix;
                }
            }
            let (new_kind, new_opacity) = folded_mark(layers, &candidate);
            let loss = (opacity - new_opacity).abs() + if identical { 0. } else { weights[i] };
            let score = (kind != new_kind, loss);
            if score < best {
                best = score;
                removed = i;
                incoming = candidate;
            }
        }
    }
    layers.remove(removed);
    incoming.copy_within(removed + 1.., removed);
    // Store each fraction on its predecessor. The newest stays at zero.
    for ((_, outgoing), &t) in layers.iter_mut().zip(&incoming[1..MAX_SOURCES]) {
        *outgoing = t;
    }
}

pub(super) fn mix<'a, T>(
    layers: &'a [(Resolved, f32)],
    target: &'a Resolved,
    get: impl Fn(&'a Resolved) -> T,
    blend: impl Fn(T, T, f32) -> T,
) -> T {
    let Some(((first, t), rest)) = layers.split_first() else {
        return get(target);
    };
    let mut value = get(first);
    let mut fraction = *t;
    for (next, step) in rest {
        value = blend(value, get(next), fraction);
        fraction = *step;
    }
    blend(value, get(target), fraction)
}

fn paint(a: Paint, b: Paint, t: f32) -> Paint {
    let alpha = a.alpha * (1. - t) + b.alpha * t;
    let weight = if alpha > 0. { b.alpha * t / alpha } else { t };
    Paint {
        rgb: Paint { alpha: weight, ..b }.over(a.rgb),
        alpha,
    }
}

pub(super) fn fill(a: Option<Paint>, b: Option<Paint>, t: f32) -> Option<Paint> {
    match (a, b) {
        (Some(a), Some(b)) => Some(paint(a, b, t)),
        (Some(a), None) => Some(Paint {
            alpha: a.alpha * (1. - t),
            ..a
        }),
        (None, Some(b)) => Some(Paint {
            alpha: b.alpha * t,
            ..b
        }),
        _ => None,
    }
}

/// Pattern and thickness are discrete like the live glyphs. Switch them
/// on the first frame, even at zero progress. Only pigment interpolates.
/// A removed rule retains its geometry while fading on compatible pieces.
pub(super) fn rule(a: Option<Rule>, b: Option<Rule>, t: f32) -> Option<Rule> {
    let mut line = b.or(a)?;
    line.paint = fill(a.map(|r| r.paint), b.map(|r| r.paint), t)?;
    Some(line)
}

fn fade(mut d: Decoration, t: f32) -> Decoration {
    match &mut d {
        Decoration::Heat(p) | Decoration::Bar { paint: p, .. } => p.alpha *= t,
    }
    d
}

pub(super) fn blend<'a>(a: CellPaint<'a>, mut b: CellPaint<'a>, t: f32) -> CellPaint<'a> {
    b.face = fill(a.face, b.face, t);
    b.band = fill(a.band, b.band, t);
    b.accent = fill(a.accent, b.accent, t);
    b.ink = paint(a.ink, b.ink, t);
    b.below = rule(a.below, b.below, t);
    b.right = rule(a.right, b.right, t);
    b.decoration = decoration(a.decoration, b.decoration, t);
    b
}

fn decoration(a: Option<Decoration>, b: Option<Decoration>, t: f32) -> Option<Decoration> {
    match (a, b) {
        (Some(Decoration::Heat(a)), Some(Decoration::Heat(b))) => {
            Some(Decoration::Heat(paint(a, b, t)))
        }
        (Some(Decoration::Bar { paint: a, .. }), Some(Decoration::Bar { from, to, paint: b })) => {
            Some(Decoration::Bar {
                from,
                to,
                paint: paint(a, b, t),
            })
        }
        (Some(old), Some(new)) => Some(if t < 0.5 {
            fade(old, 1. - 2. * t)
        } else {
            fade(new, 2. * t - 1.)
        }),
        (Some(old), None) => Some(fade(old, 1. - t)),
        (None, Some(new)) => Some(fade(new, t)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::table_style::{Layout, Mark, Preset, Row, Theme};
    use std::time::Duration;

    #[test]
    fn rule_geometry_is_live_while_interrupted_pigment_tracks_presented_frames() {
        use pell_views::table_style::{Pattern, Shade};
        let theme = Theme::default();
        let layout = Layout {
            rows: 11,
            columns: 3,
            header: true,
            pins: 1,
            total: true,
        };
        let solid = Style {
            rows: RowLines::All,
            pattern: Pattern::Solid,
            line_shade: Shade::Quiet,
            ..Style::default()
        };
        let dotted = Style {
            pattern: Pattern::Dotted,
            line_shade: Shade::Clear,
            ..solid.clone()
        };
        let line = |r: &Resolved| {
            r.cell(Row::Body(0), 1, false, None, 0xffffff)
                .expect("body")
                .below
        };
        let start = Instant::now();
        let mut motion = Transition::default();
        let mut frame = |ms, style: &Style, reduced| {
            motion.sample(style, reduced, start + Duration::from_millis(ms));
            let layers: Vec<_> = motion
                .layers()
                .iter()
                .map(|(s, t)| (s.resolve(layout, theme), *t))
                .collect();
            let live = style.resolve(layout, theme);
            let preview = style
                .preview(theme)
                .cell(1, 1, 0xffffff)
                .expect("miniature")
                .0
                .below;
            assert_eq!(preview, line(&live));
            mix(&layers, &live, line, rule).expect("row line")
        };
        let a = frame(0, &solid, false);
        let b = line(&dotted.resolve(layout, theme)).expect("dots");
        assert_ne!(a.paint, b.paint);
        assert_eq!(
            frame(8, &dotted, false),
            Rule {
                paint: a.paint,
                ..b
            }
        );
        let before = frame(40, &dotted, false);
        assert_eq!(before.pattern, Pattern::Dotted);
        assert_ne!(before.paint, a.paint);
        assert_eq!(
            frame(112, &solid, false),
            Rule {
                paint: before.paint,
                ..a
            }
        );
        assert_eq!(frame(320, &solid, false), a);
        assert_eq!(frame(328, &dotted, true), b);
        assert_eq!(frame(336, &solid, true), a);
        assert!(motion.layers().is_empty());
        let double = Rule {
            kind: HeaderLine::Double,
            ..b
        };
        assert_eq!(
            rule(Some(a), Some(double), 0.),
            Some(Rule {
                paint: a.paint,
                ..double
            })
        );
        assert_eq!(
            rule(Some(a), None, 0.5).expect("fading").paint.alpha,
            a.paint.alpha * 0.5
        );
    }

    #[test]
    fn replay_uses_presentation_samples_and_settles_at_every_cadence() {
        let start = Instant::now();
        let replay = |step: u64| {
            let mut transition = Transition::default();
            let mut frames = Vec::new();
            for ms in (0..=288).step_by(step as usize) {
                let style = match ms {
                    0..=31 => Preset::Grid,
                    32..=95 => Preset::Heat,
                    _ => Preset::Plain,
                }
                .style();
                let running = transition.sample(&style, false, start + Duration::from_millis(ms));
                frames.push((running, transition.layers().to_vec()));
            }
            let at = |ms: u64| &frames[(ms / step) as usize];
            assert_eq!(at(64).1[0].1, crate::controls::panel::ease(32. / 160.));
            assert_eq!(at(96).1[0].1, at(96 - step).1[0].1);
            assert_eq!(at(96).1[1].1, 0.);
            assert!(at(224).0);
            assert_eq!(at(256), &(false, vec![]));
            assert_eq!(frames.last(), Some(&(false, vec![])));
            frames
        };
        for step in [8, 16, 32] {
            assert_eq!(replay(step), replay(step));
        }
    }

    #[test]
    fn reversal_uses_the_last_frame_even_after_a_stall() {
        let start = Instant::now();
        for times in [&[0, 8, 16, 24, 32, 40, 48][..], &[0, 16, 32, 48], &[0, 48]] {
            let mut motion = Transition::default();
            let a = Preset::Plain.style();
            let b = Preset::Bold.style();
            let at = |ms| start + Duration::from_millis(ms);
            motion.sample(&a, false, start);
            for &ms in times {
                assert!(motion.sample(&b, false, at(ms)));
            }
            let shown = crate::controls::panel::ease(48. / 160.);
            assert_eq!(motion.layers(), &[(a.clone(), shown)]);
            assert!(motion.sample(&a, false, at(121)));
            assert_eq!(motion.layers(), &[(a.clone(), shown), (b, 0.)]);
            assert!(motion.sample(&a, false, at(201)));
            assert_eq!(motion.layers()[1].1, crate::controls::panel::ease(0.5));
            assert!(!motion.sample(&a, false, at(305)));
            assert!(motion.layers().is_empty());
        }
    }

    #[test]
    fn short_ease_retargets_without_restarting_on_repaint() {
        let mut transition = Transition::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let plain = Preset::Plain.style();
        let bold = Preset::Bold.style();
        assert!(!transition.sample(&plain, false, start));
        assert!(transition.sample(&bold, false, start));
        assert!(transition.sample(&bold, false, at(40)));
        let fraction = transition.layers()[0].1;
        assert!(fraction > 0.5 && fraction < 1.);
        assert!(transition.sample(&plain, false, at(40)));
        assert_eq!(transition.layers()[0].1, fraction);
        assert!(transition.sample(&plain, false, at(199)));
        assert!(!transition.sample(&plain, false, at(200)));
        assert!(transition.layers().is_empty());
        for preset in Preset::ALL.into_iter().skip(1) {
            transition.sample(&preset.style(), false, at(220));
            assert_eq!(transition.layers().len(), 1);
        }
        assert!(!transition.sample(&bold, true, at(221)));
        assert!(transition.layers().is_empty());
        assert!(!transition.sample(&bold, false, at(222)));
    }

    #[test]
    fn consecutive_retargets_keep_the_displayed_blend() {
        let mut transition = Transition::default();
        let start = Instant::now();
        let mut show = |preset: Preset, ms| {
            transition.sample(&preset.style(), false, start + Duration::from_millis(ms));
            transition
                .layers()
                .iter()
                .fold(0., |v, (_, t)| v * (1. - t) + t)
        };
        show(Preset::Plain, 0);
        show(Preset::Bold, 0);
        let before = show(Preset::Bold, 27);
        assert!(before > 0.4 && before < 0.6);
        assert_eq!(show(Preset::Bars, 28), before);
        let visible = show(Preset::Bars, 44);
        assert_eq!(show(Preset::Heat, 60), visible);
        assert_eq!(transition.layers().len(), 3);
    }

    #[test]
    fn old_frames_do_not_return_after_crossing_a_piece_boundary() {
        let start = Instant::now();
        for elapsed in [0, 16] {
            let mut transition = Transition::default();
            transition.sample(&Preset::Grid.style(), false, start);
            transition.sample(&Preset::Heat.style(), false, start);
            let now = start + Duration::from_millis(elapsed);
            transition.sample(&Preset::Heat.style(), false, now);
            transition.sample(&Preset::Plain.style(), false, now);
            for (s, _) in transition.layers() {
                assert_eq!(s.visible().edge, Edge::None);
                assert_eq!(s.visible().columns, ColumnLines::None);
            }
        }
    }

    #[test]
    fn sustained_picks_keep_dominant_layers_and_bound_work() {
        let mut transition = Transition::default();
        let start = Instant::now();
        transition.sample(&Preset::Bold.style(), false, start);
        for i in 0..50 {
            let style = if i % 2 == 0 {
                Preset::Plain
            } else {
                Preset::Grid
            }
            .style();
            let now = start + Duration::from_millis(i * 8);
            transition.sample(&style, false, now);
            transition.sample(&style, false, now + Duration::from_millis(8));
            assert!(transition.layers().len() <= 8);
            if i == 8 {
                assert_eq!(transition.layers()[0].0, Preset::Bold.style());
            }
        }
        assert!(
            transition
                .layers()
                .iter()
                .all(|(s, _)| *s != Preset::Bold.style())
        );
    }

    #[test]
    fn interrupted_marks_keep_the_presented_kind_until_old_sources_decay() {
        for (old, next) in [(Preset::Heat, Preset::Bars), (Preset::Bars, Preset::Heat)] {
            let mut transition = Transition::default();
            let mut at = Instant::now();
            let first = old.style();
            transition.sample(&first, false, at);
            for i in 0..50 {
                let target = if i % 2 == 0 { next } else { Preset::Plain }.style();
                assert!(transition.sample(&target, false, at));
                let layers = transition.layers();
                assert!(layers.len() <= 8);
                assert_eq!(layers.last().expect("source").1, 0.);
                if i == 8 {
                    let mut incoming = vec![1.];
                    incoming.extend(layers.iter().take(layers.len() - 1).map(|s| s.1));
                    let (kind, opacity) = folded_mark(layers, &incoming);
                    assert_eq!(kind, first.numbers);
                    assert!(opacity > 0.);
                }
                at += Duration::from_millis(8);
                transition.sample(&target, false, at);
            }
            assert!(
                transition
                    .layers()
                    .iter()
                    .all(|(s, _)| s.numbers != first.numbers)
            );
            assert!(!transition.sample(&first, true, at));
            assert!(transition.layers().is_empty());
            assert!(!transition.sample(&first, false, at));
        }
    }

    #[test]
    fn visible_layers_fade_without_replacing_live_type_or_number_values() {
        let layout = Layout {
            columns: 3,
            rows: 4,
            pins: 1,
            header: true,
            total: true,
        };
        for dark in [false, true] {
            let theme = Theme {
                dark,
                contrast: false,
            };
            let paper = if dark { 0x232a35 } else { 0xf8f8f9 };
            let resolve = |preset: Preset| preset.style().resolve(layout, theme);
            let plain = resolve(Preset::Plain);
            let bold = resolve(Preset::Bold);
            let bars = resolve(Preset::Bars);
            let header = |s: &Resolved| {
                s.cell(Row::Header, 1, false, None, paper)
                    .expect("header")
                    .accent
            };
            let accent = header(&bold).expect("bold header");
            let half = fill(header(&plain), Some(accent), 0.5).expect("half fill");
            assert_eq!(half.rgb, accent.rgb);
            assert_eq!(half.alpha, accent.alpha * 0.5);
            let mark = Some(Mark {
                from: 0.,
                to: 0.75,
                heat: 0.75,
            });
            let row = Row::Body(1);
            let before = plain.cell(row, 1, true, mark, paper).expect("plain");
            let after = bars.cell(row, 1, true, mark, paper).expect("bar");
            let text = after.text;
            let Some(Decoration::Bar { paint, .. }) = after.decoration else {
                panic!("expected a bar")
            };
            let frame = blend(before, after, 0.5);
            assert_eq!(frame.text, text);
            let Some(Decoration::Bar {
                from,
                to,
                paint: middle,
            }) = frame.decoration
            else {
                panic!("missing bar")
            };
            assert_eq!((from, to), (0., 0.75));
            assert_eq!(middle.alpha, paint.alpha * 0.5);
        }
    }
}
