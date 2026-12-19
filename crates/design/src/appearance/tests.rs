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
    let theme = Theme {
        material: Material::Translucent(Underlay::Light { min_channel: 0xc0 }),
        ..Theme::default()
    };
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
    assert_eq!(theme.surface(SurfaceRole::Card).geometry.inset, 12.);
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
fn field_boundary_has_contrast_in_every_border_policy() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        for borders in [
            BorderPolicy::Subtle,
            BorderPolicy::Defined,
            BorderPolicy::Minimal,
            BorderPolicy::HighContrast,
        ] {
            let theme = Theme {
                scheme,
                borders,
                ..Theme::default()
            };
            let field = theme.surface(SurfaceRole::Field);
            let stroke = field.border.expect("field boundary");
            assert_eq!(stroke.color.alpha, 1.);
            contrast(stroke.color.rgb, field.fill.rgb, 3.);
        }
    }
}

#[test]
fn foregrounds_survive_permitted_and_hostile_underlays() {
    for (scheme, permitted, boundary, hostile, hostile_rgb, unsafe_bound, outside_bound) in [
        (
            ColorScheme::Light,
            Underlay::Light { min_channel: 0xc0 },
            0xc0c0c0,
            Underlay::Dark { max_channel: 0 },
            0x000000,
            Underlay::Light { min_channel: 0xbf },
            0xbfbfbf,
        ),
        (
            ColorScheme::Dark,
            Underlay::Dark { max_channel: 0x40 },
            0x404040,
            Underlay::Light { min_channel: 255 },
            0xffffff,
            Underlay::Dark { max_channel: 0x41 },
            0x414141,
        ),
    ] {
        let default = Theme {
            scheme,
            ..Theme::default()
        };
        assert_eq!(default.material, Material::Opaque);
        for (underlay, backdrop) in [
            (permitted, boundary),
            (hostile, hostile_rgb),
            (Underlay::Unknown, hostile_rgb),
            (unsafe_bound, outside_bound),
        ] {
            let theme = Theme {
                material: Material::Translucent(underlay),
                ..default
            };
            for role in ROLES {
                let recipe = theme.surface(role);
                if underlay == permitted && !matches!(role, SurfaceRole::Card | SurfaceRole::Field)
                {
                    assert!(recipe.fill.alpha < 1.);
                    assert!(recipe.backdrop.is_some());
                } else {
                    assert_eq!(recipe, default.surface(role));
                    assert_eq!(recipe.fill.alpha, 1.);
                    assert_eq!(recipe.backdrop, None);
                }
                assert_foregrounds(theme, composite(recipe.fill, backdrop));
            }
        }
    }
}

#[test]
fn local_surfaces_can_opt_in_over_an_opaque_window() {
    for (scheme, underlay, island_alpha, menu_alpha) in [
        (
            ColorScheme::Light,
            Underlay::Light { min_channel: 0xf6 },
            0.68,
            0.76,
        ),
        (
            ColorScheme::Dark,
            Underlay::Dark { max_channel: 0x27 },
            0.885,
            0.84,
        ),
    ] {
        let window_theme = Theme {
            scheme,
            ..Theme::default()
        };
        let window = window_theme.surface(SurfaceRole::Window).fill;
        assert_eq!(window.alpha, 1.);
        let local = Theme {
            material: Material::Translucent(underlay),
            ..window_theme
        };
        for (role, alpha) in [
            (SurfaceRole::Island, island_alpha),
            (SurfaceRole::Menu, menu_alpha),
        ] {
            let recipe = local.surface(role);
            assert_eq!(recipe.fill.alpha, alpha);
            assert_foregrounds(local, composite(recipe.fill, window.rgb));
        }
    }
}

fn assert_foregrounds(theme: Theme, background: u32) {
    let palette = theme.palette();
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
