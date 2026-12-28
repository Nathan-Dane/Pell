//! Ease only appearance. Geometry, text and hit testing use the live table.
use pell_views::table_style::{CellPaint, Decoration, Paint, Resolved, Rule, Style};
use std::time::Instant;

#[derive(Default)]
pub(in crate::content::table) struct Transition {
    target: Option<Style>,
    start: Option<Instant>,
    // Each fraction blends this style into the next. Keep one interrupted
    // blend so rapid picks never build an unbounded chain of render passes.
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
            if self.layers.len() == 2 {
                // Keep the dominant contributor if picks outpace the display.
                let discard = usize::from(self.layers[0].1 < 0.5);
                let fraction = self.layers[1].1;
                self.layers.remove(discard);
                self.layers[0].1 = fraction;
            }
            self.layers.push((old, 0.));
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
            *progress = crate::controls::panel::ease(t);
        }
        true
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
    b.decoration = match (a.decoration, b.decoration) {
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
    };
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::table_style::{Layout, Mark, Preset, Row, Theme};
    use std::time::Duration;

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
        for preset in Preset::ALL {
            transition.sample(&preset.style(), false, at(220));
            assert!(transition.layers().len() <= 2);
        }
        assert!(!transition.sample(&bold, true, at(221)));
        assert!(transition.layers().is_empty());
        assert!(!transition.sample(&bold, false, at(222)));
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
