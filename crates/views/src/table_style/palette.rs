use super::*;

/// Straight alpha, sRGB channels packed as 0xRRGGBB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paint {
    pub rgb: u32,
    pub alpha: f32,
}

impl Paint {
    pub fn over(self, background: u32) -> u32 {
        let channel = |shift: u32| {
            let a = ((self.rgb >> shift) & 255) as f32;
            let b = ((background >> shift) & 255) as f32;
            ((a * self.alpha + b * (1. - self.alpha)).round() as u32) << shift
        };
        channel(16) | channel(8) | channel(0)
    }

    // Even full bars have margins. Check both portions after transient
    // washes and keep the strongest bar for which either polarity works.
    pub(super) fn over_bar(self, background: u32, bar: &mut Paint) -> Self {
        self.readable_bar(background, bar, &[])
    }

    pub fn readable_bar(self, background: u32, bar: &mut Paint, overlays: &[Paint]) -> Self {
        let wash = |bg| overlays.iter().fold(bg, |color, layer| layer.over(color));
        let base = wash(background);
        let alpha = bar.alpha;
        for step in (0..=16).rev() {
            bar.alpha = alpha * step as f32 / 16.;
            let covered = wash(bar.over(background));
            let (a, b) = (luminance(base), luminance(covered));
            for dark in [a > CROSSOVER, a <= CROSSOVER] {
                let passes = |ink: Self| {
                    [(base, a), (covered, b)].into_iter().all(|(bg, level)| {
                        let text = luminance(ink.over(bg));
                        if dark {
                            level + 0.05 >= 4.5 * (text + 0.05)
                        } else {
                            text + 0.05 >= 4.5 * (level + 0.05)
                        }
                    })
                };
                if passes(paint(if dark { 0 } else { 0xffffff }, 1.)) {
                    return self.adjust(passes, dark);
                }
            }
        }
        self.readable(base)
    }

    /// Check again after compositing transient hover or selection overlays.
    pub fn readable(self, background: u32) -> Self {
        let l = luminance(background);
        let passes = |p: Self| {
            let t = luminance(p.over(background));
            (t.max(l) + 0.05) >= 4.5 * (t.min(l) + 0.05)
        };
        self.adjust(passes, l > CROSSOVER)
    }

    fn adjust(self, passes: impl Fn(Self) -> bool, dark_ink: bool) -> Self {
        if passes(self) {
            return self;
        }
        let target = if dark_ink { 0 } else { 0xffffff };
        let mut result = paint(target, 1.);
        for step in 1..=16 {
            let candidate = paint(paint(target, step as f32 / 16.).over(self.rgb), 1.);
            if passes(candidate) {
                result = candidate;
                break;
            }
        }
        result
    }
}

// Relative luminance where black and white have equal contrast.
const CROSSOVER: f32 = 0.179_128_78;

fn luminance(rgb: u32) -> f32 {
    let channel = |shift: u32| {
        let v = ((rgb >> shift) & 255) as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

pub(super) fn paint(rgb: u32, alpha: f32) -> Paint {
    Paint { rgb, alpha }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub contrast: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Ground {
    Plain,
    Tint,
    Deep,
    Solid,
    Heat,
}

impl Theme {
    fn choose<T>(self, light: T, dark: T) -> T {
        if self.dark { dark } else { light }
    }
    fn strength(self, normal: f32, contrast: f32) -> f32 {
        if self.contrast { contrast } else { normal }
    }
    pub fn text(self) -> u32 {
        self.choose(0x202737, 0xf2f5fc)
    }
    pub fn slate(self, alpha: f32) -> Paint {
        paint(self.choose(0x35578e, 0xbcd2f5), alpha)
    }
    pub fn ink(self, ink: Ink, ground: Ground) -> Paint {
        let solid = ground == Ground::Solid;
        let mix = |rgb, a| paint(paint(rgb, a).over(self.text()), 1.);
        match ink {
            Ink::Normal => paint(if solid { 0xffffff } else { self.text() }, 1.),
            Ink::Quiet if solid => paint(0xffffff, 217. / 255.),
            Ink::Quiet => {
                let secondary = if self.contrast {
                    self.choose(0x34435a, 0xdbe5f5)
                } else {
                    self.choose(0x4c5d76, 0xc1cde0)
                };
                mix(
                    secondary,
                    match ground {
                        Ground::Plain => 1.,
                        Ground::Deep => 0.45,
                        Ground::Heat => 0.25,
                        _ => 0.75,
                    },
                )
            }
            _ => {
                let colors = if solid {
                    self.choose(
                        [0xcfe0ff, 0xecd4f8, 0xffd3d8, 0xffdac2, 0xf7e4a9, 0xbfeedb],
                        [0xe2ecff, 0xf5e6fc, 0xffe4e7, 0xffe8da, 0xfbefc6, 0xd5f7ea],
                    )
                } else if self.contrast {
                    self.choose(
                        [0x143a80, 0x51246d, 0x75162a, 0x672c0b, 0x503703, 0x07422e],
                        [0xc9dcff, 0xecd6f8, 0xffd0d6, 0xffd9c2, 0xf7e2a4, 0xbdf0dc],
                    )
                } else {
                    self.choose(
                        [0x234f9e, 0x6a3a86, 0x96283c, 0x87421a, 0x6b4c08, 0x14573f],
                        [0xa9c9ff, 0xdfbcf2, 0xffb3bd, 0xfac09c, 0xefd383, 0x95e0c4],
                    )
                };
                mix(
                    colors[ink as usize - 2],
                    match ground {
                        Ground::Deep => self.strength(0.62, 0.35),
                        Ground::Heat => self.strength(self.choose(0.4, 0.28), 0.3),
                        _ => 1.,
                    },
                )
            }
        }
    }

    pub fn face(self, surface: Surface) -> Option<Paint> {
        match surface {
            Surface::None => None,
            Surface::Pale => Some(paint(0xffffff, self.choose(77., 8.) / 255.)),
            Surface::Raised => Some(paint(self.choose(0xfcfdff, 0x3a4351), 1.)),
        }
    }
    pub fn shadows(self) -> [(f32, f32, Paint); 2] {
        let shadow = |a: f32, b: f32| paint(self.choose(0x172437, 0), self.choose(a, b) / 255.);
        [(0.5, 1., shadow(31., 85.)), (4., 9., shadow(33., 68.))]
    }
}

/// Semantic table colors are supplied at paint time and never stored in a style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TablePalette {
    pub theme: Theme,
    pub tint: u32,
    pub solid: u32,
    pub on_solid: u32,
}

impl From<Theme> for TablePalette {
    fn from(theme: Theme) -> Self {
        Self {
            theme,
            tint: theme.slate(1.).rgb,
            solid: theme.choose(0x42536f, 0x586889),
            on_solid: 0xffffff,
        }
    }
}

impl TablePalette {
    pub(super) fn face(self, surface: Surface) -> Option<Paint> {
        // Theme-only callers have no live accent and keep the original faces.
        if self == Self::from(self.theme) {
            return self.theme.face(surface);
        }
        match surface {
            Surface::None => None,
            // A white wash disappears on white paper. Tint it before compositing.
            Surface::Pale if !self.theme.dark => {
                Some(paint(self.slate(0.20).over(0xffffff), 77. / 255.))
            }
            // The old 8/255 white lift leaves too little range for dark tints.
            Surface::Pale => Some(self.slate(0.10)),
            Surface::Raised => {
                let base = self.theme.choose(0xffffff, 0x383838);
                Some(paint(
                    self.slate(self.theme.choose(0.10, 0.16)).over(base),
                    1.,
                ))
            }
        }
    }

    pub fn ink(self, ink: Ink, ground: Ground) -> Paint {
        let mut color = self.theme.ink(ink, ground);
        if ground == Ground::Solid && matches!(ink, Ink::Normal | Ink::Quiet) {
            color.rgb = self.on_solid;
        }
        color
    }

    pub(super) fn slate(self, alpha: f32) -> Paint {
        paint(self.tint, alpha)
    }

    pub(super) fn header(self, h: Header) -> Option<Paint> {
        Some(match h {
            Header::None => return None,
            Header::Tint => self.slate(self.theme.strength(self.theme.choose(0.13, 0.14), 0.22)),
            Header::Deep => self.slate(self.theme.strength(self.theme.choose(0.25, 0.23), 0.34)),
            Header::Solid => paint(self.solid, 1.),
        })
    }
    pub(super) fn accent(self, a: Accent, h: Header) -> Option<Paint> {
        match a {
            Accent::None => None,
            Accent::Soft => {
                Some(self.slate(self.theme.strength(self.theme.choose(0.065, 0.07), 0.12)))
            }
            Accent::Match => self.header(if h == Header::None { Header::Tint } else { h }),
        }
    }
    pub(super) fn stripe(self, s: Shade) -> Paint {
        self.slate(match s {
            Shade::Quiet => self.theme.choose(0.06, 0.05),
            Shade::Clear => self.theme.choose(0.11, 0.10),
        })
    }
    pub(super) fn bar(self) -> Paint {
        self.slate(self.theme.strength(0.21, 0.34))
    }
    pub(super) fn line(self) -> Paint {
        self.slate(self.theme.strength(0.34, 0.85))
    }
    pub(super) fn end(self) -> Paint {
        paint(self.slate(0.4).over(self.theme.text()), 0.72)
    }
    pub(super) fn inner(self, shade: Shade, pattern: Pattern, grid: bool, solid: bool) -> Paint {
        if solid {
            return paint(self.on_solid, self.theme.strength(56., 140.) / 255.);
        }
        match (shade, pattern) {
            (Shade::Clear, Pattern::Dotted) => self.slate(0.60),
            (Shade::Clear, _) | (_, Pattern::Dotted) => self.line(),
            _ if grid => self.slate(self.theme.strength(0.22, 0.62)),
            _ => self.slate(self.theme.strength(0.15, 0.50)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dark_bar_on_middle_gray_keeps_full_strength_with_black_ink() {
        let theme = Theme {
            dark: true,
            contrast: false,
        };
        let mut bar = TablePalette::from(theme).bar();
        let base = 0x757575;
        let ink = theme
            .ink(Ink::Normal, Ground::Deep)
            .over_bar(base, &mut bar);
        assert_eq!(bar, TablePalette::from(theme).bar());
        for bg in [base, bar.over(base)] {
            assert!(luminance(bg) + 0.05 >= 4.5 * (luminance(ink.over(bg)) + 0.05));
        }
    }

    #[test]
    fn pinned_bars_keep_all_inks_readable_inside_and_outside() {
        let layout = Layout {
            columns: 2,
            rows: 1,
            header: true,
            pins: 1,
            total: false,
        };
        let mut style = Preset::Bars.style();
        style.header = Header::Deep;
        style.pinned_fill = Accent::Match;
        for dark in [false, true] {
            let canvas = if dark { 0x333a46 } else { 0xffffff };
            for contrast in [false, true] {
                let theme = Theme { dark, contrast };
                for &ink in Ink::ALL {
                    style.pinned.ink = Some(ink);
                    let grid = style.resolve(layout, theme);
                    for to in [0., 0.5, 1.] {
                        let mark = Mark {
                            from: 0.,
                            to,
                            heat: 0.,
                        };
                        let cell = grid
                            .cell(Row::Body(0), 0, true, Some(mark), canvas)
                            .expect("pin");
                        let base = cell.accent.expect("deep fill").over(canvas);
                        let check = |bg| {
                            let a = luminance(cell.ink.over(bg));
                            let b = luminance(bg);
                            assert!(
                                (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
                                "{theme:?} {ink:?} {to} {bg:x}"
                            );
                        };
                        check(base);
                        if to == 0. {
                            assert!(cell.decoration.is_none());
                        } else {
                            let Some(Decoration::Bar { paint, .. }) = cell.decoration else {
                                panic!("missing bar")
                            };
                            assert!(
                                paint.alpha > 0.
                                    && paint.alpha <= TablePalette::from(theme).bar().alpha
                            );
                            check(paint.over(base));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_ink_remains_readable_over_composite_fills() {
        for dark in [false, true] {
            for contrast in [false, true] {
                let theme = Theme { dark, contrast };
                for &ink in Ink::ALL {
                    for ground in [
                        Ground::Plain,
                        Ground::Tint,
                        Ground::Deep,
                        Ground::Solid,
                        Ground::Heat,
                    ] {
                        for bg in [
                            0x42536f, 0x586889, 0xffffff, 0x333a46, 0x777777, 0x9cabc0, 0x697b94,
                        ] {
                            let color = theme.ink(ink, ground).readable(bg);
                            let a = luminance(color.over(bg));
                            let b = luminance(bg);
                            assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5);
                        }
                    }
                }
            }
        }
    }
}
