//! Portable recipes in logical pixels and sRGB. The kit chooses the material
//! for each surface using the user's preference and the available backdrop.

use crate::{DARK, LIGHT, Palette};

mod controls;
mod highlight;
pub use controls::{ControlRecipe, ControlRole};
pub use highlight::{HighlightRecipe, HighlightTone};

pub const SPACING: [f32; 7] = [2., 4., 6., 8., 12., 16., 20.];
pub const CONTROL_HEIGHTS: [f32; 4] = [24., 28., crate::CONTROL_HEIGHT, 36.];
pub const ICON_SIZES: [f32; 2] = [16., 18.];
pub const MENU_ROW_HEIGHT: f32 = CONTROL_HEIGHTS[1];
pub const COARSE_MENU_ROW_HEIGHT: f32 = CONTROL_HEIGHTS[3];
pub const MENU_GROUP_GAP: f32 = 7.;
pub const MENU_INSET: f32 = 5.;
pub const MENU_ROW_PADDING: f32 = SPACING[3];

pub mod type_size {
    pub const DETAIL: f32 = 12.;
    pub const CONTROL: f32 = crate::LABEL_SIZE;
    pub const BODY: f32 = 14.;
    pub const PANEL: f32 = crate::BODY_SIZE;
    pub const TITLE: f32 = 19.;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BorderPolicy {
    #[default]
    Subtle,
    Defined,
    Minimal,
    HighContrast,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Material {
    #[default]
    Opaque,
    /// Falls back to opaque unless the bound is at least 192 for light themes
    /// or at most 64 for dark themes.
    Translucent(Underlay),
}

/// A guarantee for every sRGB channel of the effective backdrop beneath the
/// surface, after any backdrop effects. Resolve each surface with its own bound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underlay {
    #[default]
    Unknown,
    Light {
        min_channel: u8,
    },
    Dark {
        max_channel: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeProfile {
    pub control_radius: f32,
    pub surface_radius: f32,
    pub dialog_radius: f32,
}

impl Default for ShapeProfile {
    fn default() -> Self {
        Self {
            control_radius: crate::CONTROL_RADIUS,
            surface_radius: crate::ISLAND_RADIUS,
            dialog_radius: 20.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub radius: f32,
    pub inset: f32,
}

impl Geometry {
    /// Concentric radius for an item placed at the recipe's inset.
    pub fn inner_radius(self) -> f32 {
        (self.radius - self.inset).max(0.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceRole {
    Window,
    Island,
    Panel,
    Menu,
    Dialog,
    Card,
    Field,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderRole {
    Surface,
    Overlay,
    Control,
    Entity,
    Field,
    Divider,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ElevationPolicy {
    #[default]
    Raised,
    Flat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Elevation {
    Flat,
    Island,
    Menu,
    Dialog,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    /// Packed sRGB channels as 0xRRGGBB.
    pub rgb: u32,
    /// Straight alpha in 0..=1.
    pub alpha: f32,
}

impl Color {
    const fn new(rgb: u32, alpha: f32) -> Self {
        Self { rgb, alpha }
    }

    const fn opaque(rgb: u32) -> Self {
        Self::new(rgb, 1.)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke {
    pub color: Color,
    pub width: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusRing {
    pub stroke: Stroke,
    /// Distance from the surface edge to the ring.
    pub outset: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub color: Color,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub blur: f32,
    /// Saturation multiplier.
    pub saturation: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceRecipe {
    pub fill: Color,
    pub backdrop: Option<Backdrop>,
    pub geometry: Geometry,
    pub border: Option<Stroke>,
    pub shadow: Option<Shadow>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Theme {
    pub scheme: ColorScheme,
    pub borders: BorderPolicy,
    pub shape: ShapeProfile,
    pub material: Material,
    pub elevation: ElevationPolicy,
}

impl Theme {
    /// Semantic foregrounds and interaction colors as opaque sRGB.
    pub fn palette(self) -> Palette {
        match self.scheme {
            ColorScheme::Light => LIGHT,
            ColorScheme::Dark => DARK,
        }
    }

    pub fn warning(self) -> Color {
        Color::opaque(match self.scheme {
            ColorScheme::Light => 0x80420c,
            ColorScheme::Dark => 0xffcd8b,
        })
    }

    pub fn surface(self, role: SurfaceRole) -> SurfaceRecipe {
        use SurfaceRole::*;

        let (radius, inset, border, elevation) = match role {
            // The window recipe paints the client fill. The OS owns the frame.
            Window => (0., 0., None, Elevation::Flat),
            Island => (
                self.shape.surface_radius,
                crate::ISLAND_INSET,
                Some(BorderRole::Surface),
                Elevation::Island,
            ),
            Panel => (
                self.shape.surface_radius,
                12.,
                Some(BorderRole::Surface),
                Elevation::Island,
            ),
            Menu => (
                self.shape.surface_radius,
                MENU_INSET,
                Some(BorderRole::Overlay),
                Elevation::Menu,
            ),
            Dialog => (
                self.shape.dialog_radius,
                16.,
                Some(BorderRole::Overlay),
                Elevation::Dialog,
            ),
            Card => (
                self.shape.surface_radius,
                12.,
                Some(BorderRole::Entity),
                Elevation::Flat,
            ),
            Field => (
                self.shape.control_radius,
                0.,
                Some(BorderRole::Field),
                Elevation::Flat,
            ),
        };
        let (fill, backdrop) = self.surface_material(role);
        SurfaceRecipe {
            fill,
            backdrop,
            geometry: Geometry { radius, inset },
            border: border.and_then(|role| self.border(role)),
            shadow: self.shadow(elevation),
        }
    }

    pub fn border(self, role: BorderRole) -> Option<Stroke> {
        use BorderPolicy::*;
        use BorderRole::*;

        let palette = self.palette();
        let ink = |alpha| Color::new(palette.ink, alpha);
        let color = match (self.borders, role) {
            // Opaque field boundaries preserve contrast in both sRGB and
            // linear-light compositing.
            (Subtle | Minimal, Field) => Color::opaque(palette.quiet),
            (Defined, Field) | (HighContrast, _) => Color::opaque(palette.ink),
            (Subtle, Surface | Entity) => ink(0.08),
            (Subtle, Overlay | Control | Divider) => ink(0.14),
            (Defined, Surface | Entity | Divider) => ink(0.30),
            (Defined, Control) => ink(0.40),
            (Defined, Overlay) => ink(0.52),
            (Minimal, Surface | Control | Entity) => return None,
            (Minimal, Overlay | Divider) => ink(0.14),
        };
        Some(Stroke { color, width: 1. })
    }

    /// The adapter decides when keyboard focus should be shown.
    pub fn focus_ring(self) -> FocusRing {
        FocusRing {
            stroke: Stroke {
                color: Color::opaque(self.palette().focus),
                width: 2.,
            },
            outset: 2.,
        }
    }

    pub fn shadow(self, elevation: Elevation) -> Option<Shadow> {
        if self.elevation == ElevationPolicy::Flat {
            return None;
        }
        use ColorScheme::*;
        use Elevation::*;
        let (offset_y, blur, spread, rgb, alpha) = match (self.scheme, elevation) {
            (_, Flat) => return None,
            (Light, Island) => (5., 12., -4., 0x172437, 0.15),
            (Dark, Island) => (4., 11., -3., 0x060911, 0.25),
            (Light, Menu) => (6., 16., -6., 0x172437, 0.18),
            (Dark, Menu) => (6., 16., -6., 0x040915, 0.33),
            (Light, Dialog) => (18., 48., -16., 0x0e162a, 0.24),
            (Dark, Dialog) => (22., 62., -16., 0x020815, 0.60),
        };
        Some(Shadow {
            color: Color::new(rgb, alpha),
            offset_y,
            blur,
            spread,
        })
    }

    fn surface_material(self, role: SurfaceRole) -> (Color, Option<Backdrop>) {
        use SurfaceRole::*;

        let palette = self.palette();
        let (rgb, alpha) = match (self.scheme, role) {
            (ColorScheme::Light, Window) => (0xf6f8fb, 0.77),
            (ColorScheme::Dark, Window) => (0x1b1f27, 0.92),
            (ColorScheme::Light, Island) => (0xffffff, 0.68),
            (ColorScheme::Dark, Island) => (0x333a46, 0.885),
            (ColorScheme::Light, Panel) => (0xf9fafc, 0.61),
            (ColorScheme::Dark, Panel) => (0x202630, 0.84),
            (ColorScheme::Light, Menu) => (0xf6f8fb, 0.76),
            (ColorScheme::Dark, Menu) => (0x262c37, 0.84),
            (ColorScheme::Light, Dialog) => (0xf6f8fb, 0.87),
            (ColorScheme::Dark, Dialog) => (0x262c37, 0.95),
            (_, Card) => return (Color::opaque(palette.card), None),
            (_, Field) => return (Color::opaque(palette.paper), None),
        };
        // Per-channel bounds also bound the blended fill. The contrast tests
        // exercise the darkest permitted light backdrop and the lightest dark one.
        let safe_underlay = match (self.scheme, self.material) {
            (ColorScheme::Light, Material::Translucent(Underlay::Light { min_channel })) => {
                min_channel >= 0xc0
            }
            (ColorScheme::Dark, Material::Translucent(Underlay::Dark { max_channel })) => {
                max_channel <= 0x40
            }
            _ => false,
        };
        if !safe_underlay {
            return (Color::opaque(rgb), None);
        }
        let (blur, saturation) = match role {
            Menu | Dialog => (24., 0.85),
            _ => (14., 0.90),
        };
        (Color::new(rgb, alpha), Some(Backdrop { blur, saturation }))
    }
}

#[cfg(test)]
mod tests;
