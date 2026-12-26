//! Portable recipes in logical pixels and sRGB. The kit chooses the material
//! for each surface using the user's preference and the available backdrop.

use crate::{DARK, LIGHT, Palette};

mod controls;
mod highlight;
mod shadows;
pub use controls::{ControlRecipe, ControlRole};
pub use highlight::{HighlightRecipe, HighlightTone};

pub const SPACING: [f32; 7] = [2., 4., 6., 8., 12., 16., 20.];
pub const CONTROL_HEIGHTS: [f32; 4] = [24., 28., crate::CONTROL_HEIGHT, 36.];
/// Each size has its own drawing. Never scale an icon to another size.
pub const ICON_SIZES: [f32; 3] = [16., 18., 24.];
/// Chevrons, close, checks and other small controls.
pub const CONTROL_ICON_SIZES: [f32; 3] = [10., 12., 14.];
/// The weight of every icon, on the scale fonts use. Any value from 500 to 700 works.
pub const ICON_WEIGHT: f32 = 600.;
pub const MENU_ROW_HEIGHT: f32 = CONTROL_HEIGHTS[1];
pub const COARSE_MENU_ROW_HEIGHT: f32 = CONTROL_HEIGHTS[3];
pub const MENU_GROUP_GAP: f32 = 7.;
pub const MENU_INSET: f32 = 5.;
pub const SPACE_INSET: f32 = 5.;
/// Keeps a quiet scroll indicator at 3:1 or more on the surfaces that scroll.
pub const SCROLL_THUMB_OPACITY: f32 = 0.7;
pub const MENU_ROW_PADDING: f32 = SPACING[3];
pub const DIALOG_INSET: f32 = 18.;
pub const COMPACT_DIALOG_INSET: f32 = 16.;
pub const COMPACT_DIALOG_MAX_WIDTH: f32 = 480.;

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
    /// The inset sidebar. Quieter than an island, with the same edge and shadow.
    Space,
    /// The sidebar while it covers the document. It keeps the edge and shadow.
    SpaceSheet,
    /// Flush left-hand panel. Use Dock to choose the side explicitly.
    Panel,
    Dock(DockSide),
    Sheet,
    Popup,
    Menu,
    Dialog,
    Card,
    FileRow {
        active: bool,
    },
    SelectedTab,
    Field,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderPlacement {
    Inset,
    Outside,
    DockRule(DockSide),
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
    Popup,
    Menu,
    Dialog,
    SelectedTab,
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

    const fn hex(rgba: u32) -> Self {
        Self::new(rgba >> 8, (rgba & 0xff) as f32 / 255.)
    }

    const fn opaque(rgb: u32) -> Self {
        Self::new(rgb, 1.)
    }

    fn over(self, backdrop: u32) -> Self {
        let channel = |shift: u32| {
            let top = ((self.rgb >> shift) & 255) as f32;
            let base = ((backdrop >> shift) & 255) as f32;
            ((base + self.alpha * (top - base)).round() as u32) << shift
        };
        Self::opaque(channel(16) | channel(8) | channel(0))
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
    /// CSS box-shadow blur radius in logical pixels.
    pub blur: f32,
    pub spread: f32,
    pub inset: bool,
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
    pub border_placement: BorderPlacement,
    /// Farthest drop shadow, painted underneath the other layers.
    pub shadow: Option<Shadow>,
    /// Nearer shadows and inset light, in back-to-front order.
    pub shadow_details: &'static [Shadow],
}

/// A surface over locally filtered editor content, with inclusive sRGB channel
/// limits in RGB order for that content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalSurface {
    pub recipe: SurfaceRecipe,
    /// Replaces the tint where nothing was painted beneath.
    pub clear: Color,
    pub min_rgb: [u8; 3],
    pub max_rgb: [u8; 3],
    /// Multiplies the distance of filtered ink from blank paper, before it
    /// eases into the limits.
    pub ink_gain: f32,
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

    /// Strong dim for a client scene which cannot be filtered, including
    /// when accessibility preferences rule out a translucent material.
    pub fn panel_scrim(self) -> Color {
        self.themed_color(0x1b273cb8, 0x04070dd1)
    }

    pub fn panel_paper(self) -> Color {
        self.themed_color(0xe7ecf4ff, 0x1d222bff)
    }

    pub fn panel_navigation(self) -> Color {
        self.themed_color(0xf3f6faff, 0x2b323dff)
    }

    pub fn decision_scrim(self) -> Color {
        Color::hex(0x192d491f)
    }

    pub fn attention_wash(self) -> Color {
        self.themed_color(0xf0ac3421, 0xf0ac3426)
    }

    pub fn surface(self, role: SurfaceRole) -> SurfaceRecipe {
        use ColorScheme::{Dark, Light};

        let translucent = match (self.scheme, self.material) {
            (Light, Material::Translucent(Underlay::Light { min_channel })) => min_channel >= 0xc0,
            (Dark, Material::Translucent(Underlay::Dark { max_channel })) => max_channel <= 0x40,
            _ => false,
        };
        self.surface_recipe(role, translucent)
    }

    /// Ease each blurred sRGB pixel into these bounds before painting the
    /// surface tint. Only islands and Files float over the editor.
    /// Use the opaque surface when local filtering is unavailable.
    pub fn local_surface(self, role: SurfaceRole) -> Option<LocalSurface> {
        use ColorScheme::{Dark, Light};
        use SurfaceRole::{Island, Space, SpaceSheet};

        if self.borders == BorderPolicy::HighContrast {
            return None;
        }
        // Limit each pixel so that pressed labels stay legible after byte
        // rounding. Islands are small and mostly cover part of a paragraph, so
        // their filter keeps the shape of words and paragraph edges, and their
        // tint lets more of it through. The dark tint is brighter by as much as
        // it is thinner, which keeps the resting face. Blue adds little
        // luminance, so a dark selection keeps its hue up to a higher limit.
        // A dock filters like an island and keeps the tint it has over the window.
        // That is thinner than the sheet's, so its light face needs a higher floor.
        let tint = |alpha| Color::new(self.surface_recipe(role, true).fill.rgb, alpha);
        let (fill, blur, min_rgb, max_rgb) = match (self.scheme, role) {
            (Light, Island) => (Color::new(0xffffff, 0.64), 10., [168; 3], [255; 3]),
            (Dark, Island) => (Color::new(0x3c4451, 0.60), 10., [0; 3], [68, 78, 118]),
            (Light, Space) => (self.blurred_surface(role).fill, 10., [219; 3], [255; 3]),
            (Dark, Space) => (self.blurred_surface(role).fill, 10., [0; 3], [82, 82, 88]),
            (Light, SpaceSheet) => (tint(0.70), 20., [195; 3], [255; 3]),
            (Dark, SpaceSheet) => (tint(0.80), 20., [0; 3], [82, 82, 88]),
            _ => return None,
        };
        // Prose covers about a tenth of its paper. Strengthen it under islands and
        // a dock, so that it stands out from the gap between two paragraphs.
        let ink_gain = if role == SpaceSheet { 1. } else { 1.5 };
        let mut recipe = self.surface_recipe(role, true);
        recipe.fill = fill;
        recipe.backdrop.as_mut()?.blur = blur;
        let clear = match role {
            Island => self.blurred_surface(Island).fill,
            // Files covers much of the window. Blank paper beneath it looks
            // the same as the filter's own blank areas.
            _ => recipe.fill.over(self.palette().paper),
        };
        Some(LocalSurface {
            recipe,
            clear,
            min_rgb,
            max_rgb,
            ink_gain,
        })
    }

    /// Verified native blur with sRGB compositing and no input channel bound.
    /// Check window and island support separately. SelectedTab needs an island
    /// underneath, and Space the window tint. Paint Space's drop shadows only
    /// outside its edge, because they would show through. Other surfaces keep
    /// their opaque material recipes.
    pub fn blurred_surface(self, role: SurfaceRole) -> SurfaceRecipe {
        use ColorScheme::{Dark, Light};
        use SurfaceRole::*;

        if self.borders == BorderPolicy::HighContrast
            || !matches!(role, Window | Island | Space | SelectedTab)
        {
            return self.surface_recipe(role, false);
        }
        let mut recipe = self.surface_recipe(role, true);
        if role == Window {
            // Effective tints over unknown desktop colors. Keep the light
            // scroll thumb legible over black and dark islands raised over
            // white. The native compositor controls the window blur radius.
            recipe.fill = match self.scheme {
                Light => Color::new(0xfdfdfe, 0.925),
                Dark => Color::new(0x16191e, 0.90),
            };
            return recipe;
        }
        if role == Space {
            // The window tint already bounds the desktop beneath the dock.
            recipe.fill.alpha = match self.scheme {
                Light => 0.50,
                Dark => 0.60,
            };
            return recipe;
        }
        // Minimum 8-bit protection beneath the tint for both floating and
        // byte-rounded alpha. Keep the tint's own contribution unchanged.
        let protection: u8 = match (self.scheme, role) {
            (Light, Island) => 191, // pressed inactive tab and status
            (Dark, Island) => 217,
            // The active tab covers most of a small header island. Let the ink
            // through, but keep a darker base for its pressed title.
            (Dark, SelectedTab) => {
                recipe.fill = Color::new(0x232a35, 0.70);
                return recipe;
            }
            _ => return recipe,
        };
        let fill = recipe.fill;
        let base = (1. - fill.alpha) * (f32::from(protection) / 255.);
        let alpha = fill.alpha + base;
        let neutral = if self.scheme == Light { 255. } else { 0. };
        let channel = |shift: u32| {
            let value = ((fill.rgb >> shift) & 255) as f32;
            (((value * fill.alpha + neutral * base) / alpha).round() as u32) << shift
        };
        recipe.fill = Color::new(channel(16) | channel(8) | channel(0), alpha);
        recipe
    }

    fn surface_recipe(self, role: SurfaceRole, translucent: bool) -> SurfaceRecipe {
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
            Space | SpaceSheet => (
                self.shape.surface_radius,
                SPACE_INSET,
                Some(BorderRole::Surface),
                Elevation::Island,
            ),
            Panel | Dock(_) => (0., 12., Some(BorderRole::Divider), Elevation::Flat),
            Sheet => (0., 12., Some(BorderRole::Overlay), Elevation::Popup),
            Popup => (
                self.shape.surface_radius,
                12.,
                Some(BorderRole::Overlay),
                Elevation::Popup,
            ),
            Menu => (
                self.shape.surface_radius,
                MENU_INSET,
                Some(BorderRole::Overlay),
                Elevation::Menu,
            ),
            Dialog => (
                self.shape.dialog_radius,
                DIALOG_INSET,
                Some(BorderRole::Overlay),
                Elevation::Dialog,
            ),
            Card => (
                self.shape.surface_radius,
                12.,
                Some(BorderRole::Entity),
                Elevation::Flat,
            ),
            FileRow { .. } => (
                // The row is 9 px on the standard profile and square on the square profile.
                (self.shape.surface_radius - 3.).max(0.),
                0.,
                Some(BorderRole::Entity),
                Elevation::Flat,
            ),
            SelectedTab => (self.shape.control_radius, 0., None, Elevation::SelectedTab),
            Field => (
                self.shape.control_radius,
                0.,
                Some(BorderRole::Field),
                Elevation::Flat,
            ),
        };
        let border_placement = match role {
            Panel => BorderPlacement::DockRule(DockSide::Left),
            Dock(side) => BorderPlacement::DockRule(side),
            Island | Space | SpaceSheet | Sheet | Popup | Menu | Dialog => BorderPlacement::Outside,
            _ => BorderPlacement::Inset,
        };
        let border = match (self.borders, role) {
            (BorderPolicy::Subtle | BorderPolicy::Minimal, Sheet | Popup | Dialog) => {
                Some(self.stroke(0x1523380d, 0x1523380d))
            }
            (BorderPolicy::Subtle, FileRow { active: true }) => {
                Some(self.stroke(0x354d733b, 0xbfd8ff4d))
            }
            _ => border.and_then(|role| self.border(role)),
        };
        let (fill, backdrop) = self.surface_material(role, translucent);
        SurfaceRecipe {
            fill,
            backdrop,
            geometry: Geometry { radius, inset },
            border,
            border_placement,
            shadow: self.shadow(elevation),
            shadow_details: self.shadow_details(elevation),
        }
    }

    fn themed_color(self, light: u32, dark: u32) -> Color {
        Color::hex(match self.scheme {
            ColorScheme::Light => light,
            ColorScheme::Dark => dark,
        })
    }

    fn stroke(self, light: u32, dark: u32) -> Stroke {
        Stroke {
            color: self.themed_color(light, dark),
            width: 1.,
        }
    }

    pub fn file_row_hover(self) -> Color {
        self.quiet_over()
    }

    pub fn file_row_foreground(self, active: bool) -> Color {
        if active {
            self.action_ink()
        } else {
            self.text_ink()
        }
    }

    /// A listed file's folder. It stays readable while its row is pressed, which
    /// needs more light than quiet text on the dark theme.
    pub fn file_row_detail(self) -> Color {
        Color::opaque(match self.scheme {
            ColorScheme::Light => self.palette().quiet,
            ColorScheme::Dark => 0xc8d5e9,
        })
    }

    /// Inactive titles and status labels above a blurred island's quiet
    /// button. Ink beneath the island brings its face closer to them than any
    /// surface behind a file's details, so they need more contrast.
    pub fn blurred_island_detail(self) -> Color {
        self.themed_color(0x3f4f67ff, 0xe2eaf7ff)
    }

    /// Icons, hints and captions in Files. Its dark surfaces use a lighter tone
    /// than quiet text elsewhere.
    pub fn files_secondary(self) -> Color {
        Color::opaque(match self.scheme {
            ColorScheme::Light => self.palette().quiet,
            ColorScheme::Dark => 0xc1cde0,
        })
    }

    pub fn selected_tab_foreground(self) -> Color {
        self.themed_color(0x315abaff, 0xb5d2ffff)
    }

    fn quiet_over(self) -> Color {
        self.themed_color(0xffffffd9, 0xd7e5ff2c)
    }

    fn action_ink(self) -> Color {
        self.themed_color(0x234fadff, 0xb5d2ffff)
    }

    fn text_ink(self) -> Color {
        self.themed_color(0x202737ff, 0xf2f5fcff)
    }

    fn current(self) -> Color {
        self.themed_color(0x3567c51a, 0x76a4ff38)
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
            (Subtle, Surface) => self.themed_color(0x15233808, 0xffffff0a),
            (Subtle, Entity) => self.themed_color(0x3d5a8615, 0xc8ddff18),
            (Subtle | Minimal, Overlay) => self.themed_color(0x24364e1a, 0xffffff1a),
            (Subtle, Control | Divider) | (Minimal, Divider) => {
                self.themed_color(0x435b8026, 0xbfd8ff2b)
            }
            (Defined, Surface | Entity | Divider) => ink(0.30),
            (Defined, Control) => ink(0.40),
            (Defined, Overlay) => ink(0.52),
            (Minimal, Surface | Control | Entity) => return None,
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

    fn surface_material(self, role: SurfaceRole, translucent: bool) -> (Color, Option<Backdrop>) {
        use ColorScheme::{Dark, Light};
        use SurfaceRole::*;

        let (rgb, alpha, opaque, blur, saturation) = match (self.scheme, role) {
            (Light, Window) => (0xf6f8fb, 0.77, 0xeef1f6, 30., 0.78),
            (Dark, Window) => (0x1b1f27, 0.92, 0x1b1f27, 30., 0.78),
            (Light, Island) => (0xffffff, 0.68, 0xffffff, 14., 0.90),
            (Dark, Island) => (0x333a46, 0.885, 0x333a46, 14., 0.90),
            (Light, Space) => (0xf6f7f8, 0.68, 0xf6f7f8, 14., 0.90),
            (Dark, Space) => (0x2d343f, 0.885, 0x2d343f, 14., 0.90),
            (Light, SpaceSheet) => (0xf7fafd, 0.83, 0xf7f9fd, 20., 0.90),
            (Dark, SpaceSheet) => (0x2c333e, 0.96, 0x2c333e, 20., 0.90),
            (Light, Panel | Dock(_)) => (0xf9fafc, 0.61, 0xf8faff, 20., 0.90),
            (Dark, Panel | Dock(_)) => (0x202630, 214. / 255., 0x202630, 20., 0.90),
            (Light, Menu) => (0xf6f8fb, 0.76, 0xf8faff, 24., 0.85),
            (Dark, Menu) => (0x262c37, 0.84, 0x2b323e, 24., 0.85),
            (Light, Popup | Sheet) => (0xf6f8fb, 0.87, 0xf8faff, 24., 0.85),
            (Dark, Popup | Sheet) => (0x262c37, 0.95, 0x2b323e, 24., 0.85),
            (Light, Dialog) => (0xf6f8fb, 0.87, 0xf1f5fb, 24., 0.85),
            (Dark, Dialog) => (0x262c37, 0.95, 0x202b3e, 24., 0.85),
            (Light, SelectedTab) if translucent => return (Color::hex(0xffffffca), None),
            (Light, SelectedTab) => return (Color::opaque(0xe3ecff), None),
            (Dark, SelectedTab) => return (Color::opaque(0x404d60), None),
            (_, Card | FileRow { active: false }) => {
                return (self.themed_color(0xffffff61, 0xd7e5ff0e), None);
            }
            (_, FileRow { active: true }) => return (self.current(), None),
            (_, Field) => return (Color::opaque(self.palette().paper), None),
        };
        if translucent {
            (Color::new(rgb, alpha), Some(Backdrop { blur, saturation }))
        } else {
            (Color::opaque(opaque), None)
        }
    }
}

#[cfg(test)]
mod tests;
