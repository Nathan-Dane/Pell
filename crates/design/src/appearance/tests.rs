use super::*;
use crate::tests::contrast;

const ROLES: [SurfaceRole; 7] = [
    SurfaceRole::Window,
    SurfaceRole::Island,
    SurfaceRole::Panel,
    SurfaceRole::Menu,
    SurfaceRole::Dialog,
    SurfaceRole::Card,
    SurfaceRole::Field,
];

#[test]
fn theme_axes_change_independently() {
    let theme = Theme::default();
    assert_eq!(theme.borders, BorderPolicy::Subtle);
    for role in ROLES {
        let base = theme.surface(role);
        for borders in [
            BorderPolicy::Defined,
            BorderPolicy::Minimal,
            BorderPolicy::HighContrast,
        ] {
            let changed = Theme { borders, ..theme };
            assert_eq!(changed.focus_ring(), theme.focus_ring());
            assert_eq!(
                changed.surface(role),
                SurfaceRecipe {
                    border: changed.surface(role).border,
                    ..base
                }
            );
        }
        let opaque = Theme {
            material: Material::Opaque,
            ..theme
        };
        assert_eq!(
            opaque.surface(role),
            SurfaceRecipe {
                fill: Color::opaque(base.fill.rgb),
                backdrop: None,
                ..base
            }
        );
        let flat = Theme {
            elevation: ElevationPolicy::Flat,
            ..theme
        };
        assert_eq!(
            flat.surface(role),
            SurfaceRecipe {
                shadow: None,
                ..base
            }
        );
        assert_eq!(flat.focus_ring(), theme.focus_ring());

        let dark = Theme {
            scheme: ColorScheme::Dark,
            ..theme
        };
        assert_eq!(dark.surface(role).geometry, base.geometry);
    }

    let menu = theme.surface(SurfaceRole::Menu);
    let shape = ShapeProfile {
        surface_radius: 10.,
        ..theme.shape
    };
    let changed = Theme { shape, ..theme };
    assert_eq!(
        changed.surface(SurfaceRole::Menu),
        SurfaceRecipe {
            geometry: Geometry {
                radius: 10.,
                inset: 5.
            },
            ..menu
        }
    );
    assert_eq!(
        changed.surface(SurfaceRole::Menu).geometry.inner_radius(),
        5.
    );
    assert_eq!(changed.focus_ring(), theme.focus_ring());
}

#[test]
fn borders_follow_semantic_roles() {
    let theme = Theme::default();
    let defined = Theme {
        borders: BorderPolicy::Defined,
        ..theme
    };
    let minimal = Theme {
        borders: BorderPolicy::Minimal,
        ..theme
    };
    let high_contrast = Theme {
        borders: BorderPolicy::HighContrast,
        ..theme
    };
    for role in [BorderRole::Surface, BorderRole::Control, BorderRole::Entity] {
        assert!(theme.border(role).is_some());
        assert_eq!(minimal.border(role), None);
    }
    for role in [BorderRole::Overlay, BorderRole::Field, BorderRole::Divider] {
        assert!(minimal.border(role).is_some());
        assert_ne!(defined.border(role), theme.border(role));
        assert_eq!(
            high_contrast.border(role),
            Some(Stroke {
                color: Color::opaque(theme.palette().ink),
                width: 1.
            })
        );
    }
    assert_ne!(
        defined.border(BorderRole::Control),
        defined.border(BorderRole::Entity)
    );
}

#[test]
fn default_geometry_matches_the_kit_scale() {
    let theme = Theme::default();
    let island = theme.surface(SurfaceRole::Island).geometry;
    let menu = theme.surface(SurfaceRole::Menu).geometry;
    let window = theme.surface(SurfaceRole::Window);
    assert_eq!(
        (island.radius, island.inset, island.inner_radius()),
        (12., 4., 8.)
    );
    assert_eq!(
        (menu.radius, menu.inset, menu.inner_radius()),
        (12., 5., 7.)
    );
    assert_eq!(theme.surface(SurfaceRole::Field).geometry.radius, 8.);
    assert_eq!(theme.surface(SurfaceRole::Dialog).geometry.radius, 20.);
    assert_eq!(
        (window.geometry.radius, window.border, window.shadow),
        (0., None, None)
    );
    assert_eq!(
        (MENU_ROW_HEIGHT, COARSE_MENU_ROW_HEIGHT, MENU_GROUP_GAP),
        (28., 36., 7.)
    );
    assert_eq!(SPACING, [2., 4., 6., 8., 12., 16., 20.]);
    assert_eq!(CONTROL_HEIGHTS, [24., 28., 32., 36.]);
    assert_eq!(ICON_SIZES, [16., 18.]);
    assert_eq!(
        [
            type_size::DETAIL,
            type_size::CONTROL,
            type_size::BODY,
            type_size::PANEL,
            type_size::TITLE
        ],
        [12., 13., 14., 15., 19.]
    );
}

fn composite(fill: Color, backdrop: u32) -> u32 {
    let channel = |shift: u32| {
        let foreground = ((fill.rgb >> shift) & 255) as f32;
        let background = ((backdrop >> shift) & 255) as f32;
        ((foreground * fill.alpha + background * (1. - fill.alpha)).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[test]
fn foregrounds_survive_default_and_opaque_materials() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        for material in [Material::Translucent, Material::Opaque] {
            let theme = Theme {
                scheme,
                material,
                ..Theme::default()
            };
            let palette = theme.palette();
            // Use the theme's paper as the representative window backdrop.
            let window = composite(theme.surface(SurfaceRole::Window).fill, palette.paper);
            for role in ROLES {
                let underlay = if role == SurfaceRole::Window {
                    palette.paper
                } else {
                    window
                };
                let background = composite(theme.surface(role).fill, underlay);
                for foreground in [
                    palette.ink,
                    palette.quiet,
                    palette.accent,
                    palette.danger,
                    theme.warning().rgb,
                ] {
                    contrast(foreground, background, 4.5);
                }
                contrast(theme.focus_ring().stroke.color.rgb, background, 3.);
            }
        }
    }
}
