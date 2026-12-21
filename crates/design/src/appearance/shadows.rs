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

const POPUP: Shadow = drop(0x17243738, 10., 24., -8.);
const POPUP_NEAR: Shadow = drop(0x1623340d, 2., 4., 0.);

const LIGHT_ISLAND: &[Shadow] = &[drop(0x16233409, 1., 2., 0.), light(0xffffff9e, 1.)];
const DARK_ISLAND: &[Shadow] = &[light(0xffffff18, 1.)];
const LIGHT_POPUP: [Shadow; 3] = [POPUP_NEAR, light(0x1623380a, -1.), light(0xfffffff0, 1.)];
const DARK_POPUP: [Shadow; 3] = [POPUP_NEAR, light(0x00000021, -1.), light(0xffffff26, 1.)];
const LIGHT_DIALOG: &[Shadow] = &[POPUP, LIGHT_POPUP[0], LIGHT_POPUP[1], LIGHT_POPUP[2]];
const DARK_DIALOG: &[Shadow] = &[POPUP, DARK_POPUP[0], DARK_POPUP[1], DARK_POPUP[2]];

impl Theme {
    pub fn shadow(self, elevation: Elevation) -> Option<Shadow> {
        use ColorScheme::{Dark, Light};
        use Elevation::*;

        if self.elevation == ElevationPolicy::Flat {
            return None;
        }
        Some(match (self.scheme, elevation) {
            (_, Flat) => return None,
            (Light, Island) => drop(0x17243725, 5., 12., -4.),
            (Dark, Island) => drop(0x06091140, 4., 11., -3.),
            (_, Popup) => POPUP,
            (Light, Menu) => drop(0x1724372e, 6., 16., -6.),
            (Dark, Menu) => drop(0x04091555, 6., 16., -6.),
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
            (Light, Popup) => &LIGHT_POPUP,
            (Dark, Popup) => &DARK_POPUP,
            (Light, Dialog) => LIGHT_DIALOG,
            (Dark, Dialog) => DARK_DIALOG,
            _ => &[],
        }
    }
}
