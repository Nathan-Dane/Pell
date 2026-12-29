use super::{BorderPolicy, Color, ColorScheme, Theme};
use crate::Palette;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Lagoon,
    Ember,
    Rose,
    Fern,
    Nether,
}

pub const LIGHT: Palette = palette(ColorScheme::Light, Accent::Lagoon, false);
pub const DARK: Palette = palette(ColorScheme::Dark, Accent::Lagoon, false);

struct Colors {
    ink: u32,
    strong: u32,
    solid: u32,
    over: u32,
    soft: u32,
    selection: u32,
}

const fn colors(accent: Accent, scheme: ColorScheme) -> Colors {
    use Accent::*;
    use ColorScheme::*;

    let (ink, strong, solid, over, soft, selection) = match (accent, scheme) {
        (Lagoon, Light) => (0x00655f, 0x004743, 0x007870, 0x006861, 0x0078701c, 0xbfe9e3),
        (Lagoon, Dark) => (0x66dbcd, 0xa9efe6, 0x00766e, 0x007f76, 0x2fc4b62b, 0x14554f),
        (Ember, Light) => (0xa34100, 0x762f00, 0xbd4b00, 0xa84300, 0xe8660021, 0xffdabd),
        (Ember, Dark) => (0xffa264, 0xffc9a3, 0xb34800, 0xbd4f04, 0xff8a3330, 0x6b3410),
        (Rose, Light) => (0xab1d5b, 0x7f1443, 0xc4246a, 0xab1f5c, 0xc4246a1a, 0xffcfe0),
        (Rose, Dark) => (0xff94bc, 0xffc4da, 0xb82762, 0xc22e6b, 0xff5c9830, 0x70244a),
        (Fern, Light) => (0x2a6a1f, 0x1b4a13, 0x347d27, 0x2c6b21, 0x347d271c, 0xd0eac8),
        (Fern, Dark) => (0x97d889, 0xc4ebbb, 0x397a2d, 0x408233, 0x6cc25a2b, 0x2d5525),
        (Nether, Light) => (0x4b39c4, 0x35249c, 0x5a45d6, 0x4d39c4, 0x5a45d61c, 0xdbd5ff),
        (Nether, Dark) => (0xbcb1ff, 0xd8d2ff, 0x6451da, 0x6e5ce0, 0x8f7dff33, 0x453a8c),
    };
    Colors {
        ink,
        strong,
        solid,
        over,
        soft,
        selection,
    }
}

// Flatten the soft wash on a resting island for opaque RGB consumers.
const fn soft_channel(rgba: u32, shift: u32, base: u32) -> u32 {
    let a = rgba & 255;
    ((((rgba >> (shift + 8)) & 255) * a + base * (255 - a) + 127) / 255) << shift
}

const fn palette(scheme: ColorScheme, accent: Accent, high: bool) -> Palette {
    let light = matches!(scheme, ColorScheme::Light);
    let colors = colors(accent, scheme);
    let accent = if high { colors.strong } else { colors.ink };
    let ink = if light { 0x202020 } else { 0xeeeeee };
    let base = if light { 255 } else { 41 };
    let accent_soft = soft_channel(colors.soft, 16, base)
        | soft_channel(colors.soft, 8, base)
        | soft_channel(colors.soft, 0, base);
    Palette {
        scheme,
        paper: if light { 0xffffff } else { 0x171717 },
        card: if light { 0xffffff } else { 0x262626 },
        ink,
        quiet: if high {
            ink
        } else if light {
            0x575757
        } else {
            0xb5b5b5
        },
        // Small shortcut labels must survive a pressed menu row.
        shortcut: if high {
            ink
        } else if light {
            0x575757
        } else {
            0xc2c2c2
        },
        disabled: if light { 0x6f6f6f } else { 0x909090 },
        line: if light { 0xdfdfdf } else { 0x404040 },
        accent,
        accent_soft,
        accent_solid: colors.solid,
        accent_solid_over: colors.over,
        on_accent_solid: 0xffffff,
        on_accent: if light { 0xffffff } else { 0x171717 },
        focus: accent,
        hover: if light { 0xf2f2f2 } else { 0x373737 },
        pressed: if light { 0xe6e6e6 } else { 0x424242 },
        selected: accent_soft,
        danger: if light { 0xa0243a } else { 0xffacb7 },
        selection: colors.selection,
    }
}

impl Theme {
    pub fn palette(self) -> Palette {
        palette(
            self.scheme,
            self.accent,
            self.borders == BorderPolicy::HighContrast,
        )
    }

    pub(super) fn current(self) -> Color {
        Color::hex(colors(self.accent, self.scheme).soft)
    }

    pub(super) fn strong(self) -> Color {
        Color::opaque(colors(self.accent, self.scheme).strong)
    }

    /// The Settings rail shares the dialog's filtered backdrop.
    pub fn rail_overlay(self) -> Color {
        self.themed_color(0x0000000f, 0x00000038)
    }
}
