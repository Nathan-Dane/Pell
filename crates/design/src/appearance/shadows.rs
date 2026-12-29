//! Ordered optical layers. Contours are resolved separately by border policy.

use super::{Color, ColorScheme, Elevation, ElevationPolicy, Shadow, Theme};

const fn drop(rgba: u32, y: f32, blur: f32, spread: f32) -> Shadow {
    Shadow {
        color: Color::hex(rgba),
        offset_y: y,
        blur,
        spread,
        inset: false,
    }
}

const fn light(rgba: u32, y: f32) -> Shadow {
    Shadow {
        inset: true,
        ..drop(rgba, y, 0., 0.)
    }
}

// Floating surfaces use a soft shadow and a closer one at the edge.
// Decisions have their own deeper pair.
const LIGHT_SOFT: Shadow = drop(0x0000001c, 2., 8., -2.);
const LIGHT_NEAR: Shadow = drop(0x0000000f, 1., 2., 0.);
const DARK_SOFT: Shadow = drop(0x00000070, 2., 10., -2.);
const DARK_NEAR: Shadow = drop(0x0000004d, 1., 2., 0.);
const DARK_ISLAND: &[Shadow] = &[DARK_NEAR, light(0xffffff0a, 1.)];
const DIALOG_NEAR: Shadow = drop(0x00000014, 1., 3., 0.);

impl Theme {
    pub fn shadow(self, elevation: Elevation) -> Option<Shadow> {
        use ColorScheme::{Dark, Light};
        use Elevation::*;

        if self.elevation == ElevationPolicy::Flat {
            return None;
        }
        Some(match (self.scheme, elevation) {
            (_, Flat | SelectedTab) => return None,
            (Light, Island | Popup | Menu) => LIGHT_SOFT,
            (Dark, Island | Popup | Menu) => DARK_SOFT,
            // A decision stands above everything else, so it also casts this far.
            (Light, Dialog) => drop(0x00000045, 16., 40., -14.),
            (Dark, Dialog) => drop(0x000000a6, 20., 52., -14.),
        })
    }

    pub(super) fn shadow_details(self, elevation: Elevation) -> &'static [Shadow] {
        use ColorScheme::{Dark, Light};
        use Elevation::*;

        if self.elevation == ElevationPolicy::Flat {
            return &[];
        }
        match (self.scheme, elevation) {
            (Light, Island | Popup | Menu) => &[LIGHT_NEAR],
            (Dark, Island) => DARK_ISLAND,
            (Dark, Menu | Popup) => &[DARK_NEAR],
            (_, Dialog) => &[DIALOG_NEAR],
            _ => &[],
        }
    }
}
