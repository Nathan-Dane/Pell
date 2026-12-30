//! Portable appearance and placement shared by the kit.
pub mod appearance;
pub mod caret;
pub mod placement;
pub mod table;

pub const CONTROL_HEIGHT: f32 = 28.;
pub const CONTROL_RADIUS: f32 = 7.;
pub const ISLAND_INSET: f32 = 3.;
pub const ISLAND_RADIUS: f32 = 10.;
pub const LABEL_SIZE: f32 = 13.;
pub const NOTE_SIZE: f32 = 17.;
pub const NOTE_LINE_HEIGHT: f32 = 27.;
pub const BODY_SIZE: f32 = 15.;
pub const SOURCE_LINE_HEIGHT: f32 = 24.;

#[derive(Clone, Copy)]
pub struct Palette {
    pub scheme: appearance::ColorScheme,
    pub paper: u32,
    pub card: u32,
    pub ink: u32,
    pub quiet: u32,
    pub shortcut: u32,
    pub disabled: u32,
    pub line: u32,
    pub accent: u32,
    /// Opaque selection tint for consumers without an underlying surface.
    pub accent_soft: u32,
    pub accent_solid: u32,
    pub accent_solid_over: u32,
    pub on_accent_solid: u32,
    /// Foreground for legacy fills that use accent ink directly.
    pub on_accent: u32,
    pub focus: u32,
    pub hover: u32,
    pub pressed: u32,
    pub selected: u32,
    pub danger: u32,
    pub selection: u32,
}

impl Palette {
    /// Opaque background for the current row in a list.
    pub fn current_row(&self) -> u32 {
        match self.scheme {
            appearance::ColorScheme::Light => self.selection,
            appearance::ColorScheme::Dark => self.accent_soft,
        }
    }
}

pub use appearance::{DARK, LIGHT};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_row_follows_scheme_and_accent() {
        use appearance::{Accent, ColorScheme, Theme};

        for accent in [
            Accent::Lagoon,
            Accent::Ember,
            Accent::Rose,
            Accent::Fern,
            Accent::Nether,
        ] {
            for scheme in [ColorScheme::Light, ColorScheme::Dark] {
                let p = Theme {
                    scheme,
                    accent,
                    ..Theme::default()
                }
                .palette();
                let expected = match scheme {
                    ColorScheme::Light => p.selection,
                    ColorScheme::Dark => p.accent_soft,
                };
                assert_eq!(p.current_row(), expected);
                contrast(p.ink, p.current_row(), 4.5);
            }
        }
    }

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let c = f64::from((color >> shift) & 255) / 255.;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    pub(super) fn contrast(a: u32, b: u32, minimum: f64) {
        let (x, y) = (luminance(a), luminance(b));
        let ratio = (x.max(y) + 0.05) / (x.min(y) + 0.05);
        assert!(ratio >= minimum, "{a:06x} on {b:06x} has contrast {ratio}");
    }

    #[test]
    fn labels_focus_and_editor_marks_survive_both_palettes() {
        for p in [LIGHT, DARK] {
            for background in [p.paper, p.card, p.hover, p.pressed, p.selected] {
                for foreground in [p.ink, p.accent, p.danger] {
                    contrast(foreground, background, 4.5);
                }
                contrast(p.focus, background, 3.);
            }
            contrast(p.quiet, p.paper, 4.5);
            contrast(p.disabled, p.card, 4.5);
            contrast(p.on_accent, p.accent, 4.5);
            contrast(p.ink, p.selection, 4.5);
            contrast(p.accent, p.selection, 3.);
        }
    }
}
