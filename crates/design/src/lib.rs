//! Portable appearance and placement shared by the kit.
pub mod appearance;
pub mod placement;
pub mod table;

pub const CONTROL_HEIGHT: f32 = 32.;
pub const CONTROL_RADIUS: f32 = 8.;
pub const ISLAND_INSET: f32 = 4.;
pub const ISLAND_RADIUS: f32 = 12.;
pub const LABEL_SIZE: f32 = 13.;
pub const NOTE_SIZE: f32 = 17.;
pub const NOTE_LINE_HEIGHT: f32 = 27.;
pub const BODY_SIZE: f32 = 15.;
pub const SOURCE_LINE_HEIGHT: f32 = 24.;

#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: u32,
    pub card: u32,
    pub ink: u32,
    pub quiet: u32,
    pub disabled: u32,
    pub line: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub focus: u32,
    pub hover: u32,
    pub pressed: u32,
    pub selected: u32,
    pub danger: u32,
    pub selection: u32,
}

pub const LIGHT: Palette = Palette {
    paper: 0xf1f5fb,
    card: 0xfafdff,
    ink: 0x202737,
    quiet: 0x4c5d76,
    disabled: 0x65738a,
    line: 0xd1dbea,
    accent: 0x294fa8,
    on_accent: 0xffffff,
    focus: 0x315fc5,
    hover: 0xe7eef8,
    pressed: 0xd7e3f6,
    selected: 0xffffff,
    danger: 0xa1273c,
    selection: 0xbdd5ff,
};

pub const DARK: Palette = Palette {
    paper: 0x161c27,
    card: 0x212a39,
    ink: 0xeff4ff,
    quiet: 0xb8c6dc,
    disabled: 0x929fb5,
    line: 0x3c4b62,
    accent: 0xabcaff,
    on_accent: 0x142444,
    focus: 0xa5c7ff,
    hover: 0x2d394e,
    pressed: 0x354563,
    selected: 0x303f58,
    danger: 0xffb3bc,
    selection: 0x3e6095,
};

#[cfg(test)]
mod tests {
    use super::*;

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
