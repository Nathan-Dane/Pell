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

// Everything that floats casts the same small shadow: a soft one that reaches
// every edge, and a closer one that grounds it. Dark paper needs more of both.
const LIGHT_SOFT: Shadow = drop(0x1724371f, 3., 12., -1.);
const LIGHT_NEAR: Shadow = drop(0x1623340f, 1., 3., 0.);
const DARK_SOFT: Shadow = drop(0x02050a6b, 3., 12., -1.);
const DARK_NEAR: Shadow = drop(0x02050a40, 1., 3., 0.);

const LIGHT_ISLAND: &[Shadow] = &[LIGHT_NEAR, light(0xffffff9e, 1.)];
const DARK_ISLAND: &[Shadow] = &[DARK_NEAR, light(0xffffff18, 1.)];
const LIGHT_POPUP: &[Shadow] = &[LIGHT_NEAR, light(0x1623380a, -1.), light(0xfffffff0, 1.)];
const DARK_POPUP: &[Shadow] = &[DARK_NEAR, light(0x00000021, -1.), light(0xffffff26, 1.)];

impl Theme {
    pub fn shadow(self, elevation: Elevation) -> Option<Shadow> {
        use ColorScheme::{Dark, Light};
        use Elevation::*;

        if self.elevation == ElevationPolicy::Flat {
            return None;
        }
        Some(match (self.scheme, elevation) {
            (_, Flat) => return None,
            (Light, Island | Popup | Menu) => LIGHT_SOFT,
            (Dark, Island | Popup | Menu) => DARK_SOFT,
            // A decision stands above everything else, so it also casts this far.
            (Light, Dialog) => drop(0x0e162a3d, 18., 48., -16.),
            (Dark, Dialog) => drop(0x02081599, 22., 62., -16.),
            (Light, SelectedTab) => drop(0x203f751c, 1., 4., 0.),
            (Dark, SelectedTab) => drop(0x00000022, 1., 3., 0.),
        })
    }

    pub(super) fn shadow_details(self, elevation: Elevation) -> &'static [Shadow] {
        use ColorScheme::{Dark, Light};
        use Elevation::*;

        if self.elevation == ElevationPolicy::Flat {
            return &[];
        }
        match (self.scheme, elevation) {
            (Light, Island) => LIGHT_ISLAND,
            (Dark, Island) => DARK_ISLAND,
            (Light, Menu) => &[LIGHT_NEAR],
            (Dark, Menu) => &[DARK_NEAR],
            (Light, Popup | Dialog) => LIGHT_POPUP,
            (Dark, Popup | Dialog) => DARK_POPUP,
            _ => &[],
        }
    }
}
