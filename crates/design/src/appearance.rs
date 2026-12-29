//! Portable recipes in logical pixels and sRGB. The kit chooses the material
//! for each surface using the user's preference and the available backdrop.

mod neutral;
pub use neutral::{Accent, DARK, LIGHT};

mod controls;
mod highlight;
mod shadows;
pub use controls::{ControlRecipe, ControlRole};
pub use highlight::{HighlightRecipe, HighlightTone};

pub const SPACING: [f32; 7] = [2., 4., 6., 8., 12., 16., 20.];
pub const CONTROL_HEIGHTS: [f32; 4] = [24., crate::CONTROL_HEIGHT, 32., 36.];
/// Each size has its own drawing. Never scale an icon to another size.
pub const ICON_SIZES: [f32; 3] = [16., 18., 24.];
/// Chevrons, close, checks and other small controls.
pub const CONTROL_ICON_SIZES: [f32; 3] = [10., 12., 14.];
/// Standard icon weight on the font weight scale.
pub const ICON_WEIGHT: f32 = 500.;
pub const MENU_ROW_HEIGHT: f32 = CONTROL_HEIGHTS[1];
pub const COARSE_MENU_ROW_HEIGHT: f32 = CONTROL_HEIGHTS[3];
pub const MENU_GROUP_GAP: f32 = 7.;
pub const MENU_INSET: f32 = 4.;
pub const SPACE_INSET: f32 = 5.;
/// Keeps a quiet scroll indicator at 3:1 or more on the surfaces that scroll.
pub const SCROLL_THUMB_OPACITY: f32 = 0.7;
pub const MENU_ROW_PADDING: f32 = SPACING[3];
pub const DIALOG_INSET: f32 = 16.;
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
            dialog_radius: 14.,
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
    /// The inset sidebar casts a broader shadow than a toolbar island.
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
    Space,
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
    pub accent: Accent,
    pub borders: BorderPolicy,
    pub shape: ShapeProfile,
    pub material: Material,
    pub elevation: ElevationPolicy,
}

impl Theme {
    pub fn icon_weight(self) -> f32 {
        if self.borders == BorderPolicy::HighContrast {
            600.
        } else {
            ICON_WEIGHT
        }
    }

    pub fn warning(self) -> Color {
        Color::opaque(match self.scheme {
            ColorScheme::Light => 0x80420c,
            ColorScheme::Dark => 0xffcd8b,
        })
    }

    pub fn decision_scrim(self) -> Color {
        self.themed_color(0x0000001a, 0x00000052)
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
        self.surface_recipe(
            role,
            translucent && self.borders != BorderPolicy::HighContrast,
        )
    }

    /// Per-channel limits apply after saturation and before the tint. A single
    /// filtered backdrop can therefore serve faces with different contrast needs.
    pub fn local_surface(self, role: SurfaceRole) -> Option<LocalSurface> {
        use SurfaceRole::*;
        if self.borders == BorderPolicy::HighContrast {
            return None;
        }
        // Preserve the pressed title on an island, the scroll thumb and stacked
        // row states in Files, and small shortcuts and fields in overlays.
        let (floor, ceiling, ink_gain) = match role {
            Island => (157, 96, 2.),
            Space | SpaceSheet if self.scheme == ColorScheme::Light => (169, 255, 2.4),
            Space | SpaceSheet => (0, 45, 0.64),
            Panel | Dock(_) => (190, 91, 1.9),
            Menu | Popup | Sheet | Dialog => (192, 60, 1.),
            _ => return None,
        };
        let (min_rgb, max_rgb) = match self.scheme {
            ColorScheme::Light => ([floor; 3], [255; 3]),
            ColorScheme::Dark => ([0; 3], [ceiling; 3]),
        };
        let mut recipe = self.surface_recipe(role, true);
        if matches!(role, Space | SpaceSheet) {
            // Blank tiles must composite to the opaque Files face. In dark
            // mode compensate for paper at 23 and cap the result at 46 to
            // protect pressed Ember text. The light floor keeps the thumb legible.
            recipe.fill = match self.scheme {
                ColorScheme::Light => Color::new(0xffffff, 0.66),
                ColorScheme::Dark => Color::new(0x2f2f2f, 0.74),
            };
        }
        let clear = match role {
            Island => self.blurred_surface(Island).fill,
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

    /// Settings uses a lighter tint than a decision over its own dimmed backdrop.
    pub fn settings_surface(self) -> Option<LocalSurface> {
        let mut local = self.local_surface(SurfaceRole::Dialog)?;
        local.recipe.fill.alpha = match self.scheme {
            ColorScheme::Light => 0.74,
            ColorScheme::Dark => 0.72,
        };
        local.clear = local.recipe.fill.over(self.palette().paper);
        Some(local)
    }

    /// The native compositor controls window blur. Protect unknown desktop
    /// colors separately from the bounded, locally filtered editor pixels.
    pub fn blurred_surface(self, role: SurfaceRole) -> SurfaceRecipe {
        use ColorScheme::{Dark, Light};
        use SurfaceRole::*;

        if self.borders == BorderPolicy::HighContrast {
            return self.surface_recipe(role, false);
        }
        let mut recipe = self.surface_recipe(role, true);
        recipe.fill = match (self.scheme, role) {
            (Light, Window) => Color::new(0xfafafa, 0.925),
            (Dark, Window) => Color::new(0x1b1b1b, 0.90),
            (Light, Island) => Color::new(0xffffff, 0.90),
            (Dark, Island) => Color::new(0x252525, 0.90),
            (_, SelectedTab) => recipe.fill,
            _ => return self.surface_recipe(role, false),
        };
        recipe
    }

    fn surface_recipe(self, role: SurfaceRole, translucent: bool) -> SurfaceRecipe {
        use SurfaceRole::*;

        // The larger panel keeps the same inner arc as its controls.
        let panel_radius = if self.shape.surface_radius == 0. {
            0.
        } else {
            self.shape.control_radius + SPACE_INSET
        };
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
                panel_radius,
                SPACE_INSET,
                Some(BorderRole::Surface),
                Elevation::Space,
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
            Card => (panel_radius, 12., Some(BorderRole::Entity), Elevation::Flat),
            FileRow { .. } => (
                // The row is 9 px on the standard profile and square on the square profile.
                (panel_radius - 3.).max(0.),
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
            (BorderPolicy::Subtle | BorderPolicy::Minimal, _)
                if border_placement == BorderPlacement::Outside =>
            {
                None
            }
            (BorderPolicy::Subtle, FileRow { active: true }) => Some(Stroke {
                color: self.current(),
                width: 1.,
            }),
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

    pub fn file_row_hover(self) -> Color {
        self.themed_color(0x0000000d, 0xffffff12)
    }

    pub fn file_row_foreground(self, active: bool) -> Color {
        if active {
            self.strong()
        } else {
            Color::opaque(self.palette().ink)
        }
    }

    pub fn file_row_detail(self) -> Color {
        Color::opaque(self.palette().shortcut)
    }

    /// Secondary text on the brightest permitted pressed island.
    pub fn blurred_island_detail(self) -> Color {
        if self.borders == BorderPolicy::HighContrast {
            return Color::opaque(self.palette().ink);
        }
        self.themed_color(0x555555ff, 0xccccccff)
    }

    pub fn files_secondary(self) -> Color {
        Color::opaque(self.palette().quiet)
    }

    /// The title can sit above both the selection wash and a pressed button.
    pub fn selected_tab_foreground(self) -> Color {
        self.strong()
    }

    pub fn border(self, role: BorderRole) -> Option<Stroke> {
        use BorderPolicy::*;
        use BorderRole::*;

        let palette = self.palette();
        let ink = |alpha| Color::new(palette.ink, alpha);
        let color = match (self.borders, role) {
            // Opaque field boundaries preserve contrast in both sRGB and
            // linear-light compositing.
            (Subtle | Minimal, Field) => self.themed_color(0x767676ff, 0x8a8a8aff),
            (Defined, Field) | (HighContrast, _) => Color::opaque(palette.ink),
            (Subtle, Surface | Entity) => self.themed_color(0x0000000f, 0xffffff12),
            (Subtle | Minimal, Overlay) => self.themed_color(0x0000001f, 0xffffff21),
            (Subtle, Control) => self.themed_color(0x00000021, 0xffffff24),
            (Subtle | Minimal, Divider) => self.themed_color(0x0000001c, 0xffffff1f),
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

        let (rgb, alpha) = match (self.scheme, role) {
            (Light, Window) => (0xfafafa, 0.77),
            (Dark, Window) => (0x1b1b1b, 0.92),
            (Light, Island) => (0xffffff, 0.72),
            (Dark, Island) => (0x292929, 0.70),
            (Light, Space | SpaceSheet) => (0xffffff, 0.80),
            (Dark, Space | SpaceSheet) => (0x292929, 0.78),
            (Light, Panel | Dock(_)) => (0xebebeb, 0.80),
            (Dark, Panel | Dock(_)) => (0x202020, 0.78),
            (Light, Menu | Popup) => (0xfdfdfd, 0.72),
            (Dark, Menu | Popup) => (0x2b2b2b, 0.70),
            (Light, Sheet) => (0xf7f7f7, 0.78),
            (Dark, Sheet) => (0x252525, 0.76),
            (Light, Dialog) => (0xfafafa, 0.78),
            (Dark, Dialog) => (0x2a2a2a, 0.76),
            (_, SelectedTab) if !translucent => {
                return (Color::opaque(self.palette().accent_soft), None);
            }
            (Dark, SelectedTab) => {
                // Keep some of the ink visible, but attenuate the brightest
                // pixels beneath a pressed title with a resting island base.
                let wash = self.current();
                let alpha = wash.alpha + (1. - wash.alpha) * 0.65;
                let rgb = Color::new(wash.rgb, wash.alpha / alpha).over(0x242424).rgb;
                return (Color::new(rgb, alpha), None);
            }
            (Light, SelectedTab) | (_, FileRow { active: true }) => return (self.current(), None),
            (_, Card | FileRow { active: false }) => {
                return (Color::opaque(self.palette().card), None);
            }
            // Resolve the well on its dialog so the edge also works on hostile underlays.
            (Light, Field) => return (Color::hex(0x0000000f).over(0xfafafa), None),
            (Dark, Field) => return (Color::hex(0xffffff12).over(0x2a2a2a), None),
        };
        if !translucent {
            return (Color::opaque(rgb), None);
        }
        let backdrop = if role == Window {
            Backdrop {
                blur: 30.,
                saturation: 0.78,
            }
        } else {
            Backdrop {
                blur: 24.,
                saturation: 1.3,
            }
        };
        (Color::new(rgb, alpha), Some(backdrop))
    }
}

#[cfg(test)]
mod tests;
