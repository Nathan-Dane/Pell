use super::*;
use crate::tests::contrast;

const ROLES: [SurfaceRole; 15] = [
    SurfaceRole::Window,
    SurfaceRole::Island,
    SurfaceRole::Space,
    SurfaceRole::SpaceSheet,
    SurfaceRole::Panel,
    SurfaceRole::Dock(DockSide::Right),
    SurfaceRole::Sheet,
    SurfaceRole::Popup,
    SurfaceRole::Menu,
    SurfaceRole::Dialog,
    SurfaceRole::Card,
    SurfaceRole::FileRow { active: false },
    SurfaceRole::FileRow { active: true },
    SurfaceRole::SelectedTab,
    SurfaceRole::Field,
];

fn samples_backdrop(role: SurfaceRole) -> bool {
    matches!(
        role,
        SurfaceRole::Window
            | SurfaceRole::Island
            | SurfaceRole::Space
            | SurfaceRole::SpaceSheet
            | SurfaceRole::Panel
            | SurfaceRole::Dock(_)
            | SurfaceRole::Sheet
            | SurfaceRole::Popup
            | SurfaceRole::Menu
            | SurfaceRole::Dialog
    )
}

#[test]
fn toolbar_weight_tracks_contrast_in_both_schemes() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        assert_eq!(theme.icon_weight(), 500.);
        assert_eq!(
            Theme {
                borders: BorderPolicy::HighContrast,
                ..theme
            }
            .icon_weight(),
            600.
        );
    }
}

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
            let high = borders == BorderPolicy::HighContrast;
            let expected = if high {
                Theme {
                    material: Material::Opaque,
                    ..theme
                }
                .surface(role)
            } else {
                base
            };
            let mut ring = theme.focus_ring();
            if high {
                ring.stroke.color = theme.strong();
            }
            assert_eq!(changed.focus_ring(), ring);
            assert_eq!(
                changed.surface(role),
                SurfaceRecipe {
                    border: changed.surface(role).border,
                    ..expected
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
                fill: opaque.surface(role).fill,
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
                shadow_details: &[],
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
        surface_radius: 9.,
        ..theme.shape
    };
    let changed = Theme { shape, ..theme };
    assert_eq!(
        changed.surface(SurfaceRole::Menu),
        SurfaceRecipe {
            geometry: Geometry {
                radius: 9.,
                inset: 4.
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
        (10., 3., 7.)
    );
    assert_eq!(
        (menu.radius, menu.inset, menu.inner_radius()),
        (10., 4., 6.)
    );
    assert_eq!(theme.surface(SurfaceRole::Field).geometry.radius, 7.);
    assert_eq!(theme.surface(SurfaceRole::Card).geometry.inset, 12.);
    assert_eq!(theme.surface(SurfaceRole::Dialog).geometry.radius, 14.);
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
    assert_eq!(ICON_SIZES, [16., 18., 24.]);
    assert_eq!(CONTROL_ICON_SIZES, [10., 12., 14.]);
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

pub(super) fn composite(fill: Color, backdrop: u32) -> u32 {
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
                if underlay == permitted && samples_backdrop(role) {
                    assert!(recipe.fill.alpha < 1.);
                    assert!(recipe.backdrop.is_some());
                } else {
                    assert_eq!(recipe.backdrop, None);
                    if underlay != permitted || role != SurfaceRole::SelectedTab {
                        assert_eq!(recipe, default.surface(role));
                    }
                }
                let parent = match role {
                    SurfaceRole::Card => {
                        composite(theme.surface(SurfaceRole::Dialog).fill, backdrop)
                    }
                    SurfaceRole::FileRow { .. } => {
                        composite(theme.surface(SurfaceRole::Panel).fill, backdrop)
                    }
                    SurfaceRole::SelectedTab => {
                        composite(theme.surface(SurfaceRole::Island).fill, backdrop)
                    }
                    _ => backdrop,
                };
                assert_foregrounds(theme, composite(recipe.fill, parent));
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
            0.72,
            0.72,
        ),
        (
            ColorScheme::Dark,
            Underlay::Dark { max_channel: 0x27 },
            0.70,
            0.70,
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

#[test]
fn decisions_use_the_study_scrim_and_attention_wash() {
    for (scheme, wash) in [
        (ColorScheme::Light, 0xf0ac3421),
        (ColorScheme::Dark, 0xf0ac3426),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        assert_eq!(
            theme.decision_scrim(),
            theme.themed_color(0x0000001a, 0x00000052)
        );
        assert_eq!(theme.attention_wash(), Color::hex(wash));
    }
}

#[test]
fn solid_fallback_uses_the_effective_fills_and_sizes() {
    use SurfaceRole::*;

    for (role, radius, inset, light, dark) in [
        (Window, 0., 0., 0xfafafa, 0x1b1b1b),
        (Island, 10., 3., 0xffffff, 0x292929),
        (Space, 12., 5., 0xffffff, 0x292929),
        (SpaceSheet, 12., 5., 0xffffff, 0x292929),
        (Dock(DockSide::Left), 0., 12., 0xebebeb, 0x202020),
        (Sheet, 0., 12., 0xf7f7f7, 0x252525),
        (Popup, 10., 12., 0xfdfdfd, 0x2b2b2b),
        (Menu, 10., 4., 0xfdfdfd, 0x2b2b2b),
        (Dialog, 14., 16., 0xfafafa, 0x2a2a2a),
        (SelectedTab, 7., 0., 0xe3f0ef, 0x2a4341),
    ] {
        for (scheme, rgb) in [(ColorScheme::Light, light), (ColorScheme::Dark, dark)] {
            let face = Theme {
                scheme,
                ..Theme::default()
            }
            .surface(role);
            assert_eq!(face.fill, Color::opaque(rgb), "{scheme:?} {role:?}");
            assert_eq!(face.geometry, Geometry { radius, inset });
            assert_eq!(face.backdrop, None);
        }
    }
    assert_eq!(
        (COMPACT_DIALOG_MAX_WIDTH, COMPACT_DIALOG_INSET),
        (480., 16.)
    );
}

#[test]
fn translucent_backdrops_keep_the_window_glass_and_frost_distinct() {
    let light = Theme {
        material: Material::Translucent(Underlay::Light { min_channel: 192 }),
        ..Theme::default()
    };
    for (role, fill, blur, saturation) in [
        (SurfaceRole::Window, Color::new(0xfafafa, 0.77), 30., 0.78),
        (SurfaceRole::Island, Color::new(0xffffff, 0.72), 24., 1.3),
        (SurfaceRole::Panel, Color::new(0xebebeb, 0.80), 24., 1.3),
        (
            SurfaceRole::SpaceSheet,
            Color::new(0xffffff, 0.80),
            24.,
            1.3,
        ),
        (SurfaceRole::Menu, Color::new(0xfdfdfd, 0.72), 24., 1.3),
        (SurfaceRole::Popup, Color::new(0xfdfdfd, 0.72), 24., 1.3),
        (SurfaceRole::Sheet, Color::new(0xf7f7f7, 0.78), 24., 1.3),
    ] {
        let face = light.surface(role);
        assert_eq!(face.fill, fill);
        assert_eq!(face.backdrop, Some(Backdrop { blur, saturation }));
    }
    let tab = light.surface(SurfaceRole::SelectedTab);
    assert_eq!(tab.fill, Color::hex(0x0078701c));
    assert_eq!(tab.backdrop, None);
}

#[test]
fn files_rows_have_distinct_inset_edges_and_docks_have_one_inside_rule() {
    use SurfaceRole::*;

    for (scheme, entity, card_line, current, field_edge, rule, hover, action) in [
        (
            ColorScheme::Light,
            0xffffffff,
            0x0000000f,
            0x0078701c,
            0x0078701c,
            0x0000001c,
            0x0000000d,
            0x004743ff,
        ),
        (
            ColorScheme::Dark,
            0x262626ff,
            0xffffff12,
            0x2fc4b62b,
            0x2fc4b62b,
            0xffffff1f,
            0xffffff12,
            0xa9efe6ff,
        ),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        for side in [DockSide::Left, DockSide::Right] {
            let dock = theme.surface(Dock(side));
            assert_eq!(dock.geometry.radius, 0.);
            assert_eq!(dock.border_placement, BorderPlacement::DockRule(side));
            assert_eq!(dock.border.expect("dock contour").color, Color::hex(rule));
            assert!(dock.shadow.is_none() && dock.shadow_details.is_empty());
            contrast(
                theme.file_row_foreground(true).rgb,
                composite(Color::hex(current), dock.fill.rgb),
                4.5,
            );
        }
        let card = theme.surface(Card);
        assert_eq!(card.fill, Color::hex(entity));
        assert_eq!(
            card.border.expect("card contour").color,
            Color::hex(card_line)
        );
        assert_eq!(card.border_placement, BorderPlacement::Inset);

        for (active, fill, edge) in [(false, entity, card_line), (true, current, field_edge)] {
            let row = theme.surface(FileRow { active });
            assert_eq!(row.geometry.radius, 9.);
            assert_eq!(row.fill, Color::hex(fill));
            assert_eq!(row.border_placement, BorderPlacement::Inset);
            assert_eq!(
                row.border,
                Some(Stroke {
                    color: Color::hex(edge),
                    width: 1.
                })
            );
            assert!(row.shadow.is_none() && row.shadow_details.is_empty());
        }
        assert_eq!(theme.file_row_hover(), Color::hex(hover));
        assert_eq!(theme.file_row_foreground(true), Color::hex(action));
    }
}

#[test]
fn the_sidebar_keeps_island_border_policy_with_its_own_geometry_and_shadow() {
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
            let island = theme.surface(SurfaceRole::Island);
            let space = theme.surface(SurfaceRole::Space);
            assert_eq!(space.fill, island.fill);
            assert_ne!(space.shadow, island.shadow);
            assert_eq!(
                SurfaceRecipe {
                    geometry: island.geometry,
                    shadow: island.shadow,
                    shadow_details: island.shadow_details,
                    ..space
                },
                island
            );
            assert_eq!(space.geometry.radius, 12.);
            let sheet = theme.surface(SurfaceRole::SpaceSheet);
            assert_eq!(sheet, space);
            if borders == BorderPolicy::HighContrast {
                let edge = space.border.expect("high contrast edge");
                assert_eq!(edge.color, Color::opaque(theme.palette().ink));
            }
            // The filter and hovered rows share this wash over the sidebar.
            for face in [space, sheet] {
                let wash = composite(theme.control(ControlRole::Quiet).hover, face.fill.rgb);
                contrast(theme.palette().quiet, wash, 4.5);
                contrast(theme.palette().ink, wash, 4.5);
            }
        }
    }
}

#[test]
fn files_secondary_uses_quiet_ink_and_stays_readable() {
    for (scheme, secondary) in [
        (ColorScheme::Light, 0x575757),
        (ColorScheme::Dark, 0xb5b5b5),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        assert_eq!(theme.files_secondary(), Color::opaque(secondary));
        assert_eq!(theme.palette().quiet, secondary);
        let row = theme.control(ControlRole::Quiet);
        for role in [
            SurfaceRole::Space,
            SurfaceRole::SpaceSheet,
            SurfaceRole::Menu,
        ] {
            let rest = theme.surface(role).fill.rgb;
            for state in [row.fill, row.hover] {
                contrast(secondary, composite(state, rest), 4.5);
            }
            // Only icons use it on a pressed row. The name there is in ink.
            contrast(secondary, composite(row.pressed, rest), 3.);
        }
    }
}

#[test]
fn list_details_and_scroll_indicators_stay_visible_in_both_themes() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let row = theme.control(ControlRole::Quiet);
        for role in [
            SurfaceRole::Space,
            SurfaceRole::SpaceSheet,
            SurfaceRole::Menu,
        ] {
            let rest = theme.surface(role).fill.rgb;
            for state in [row.fill, row.hover, row.pressed] {
                contrast(theme.file_row_detail().rgb, composite(state, rest), 4.5);
            }
        }
        // The editor scrolls over the window, lists over the other two.
        let thumb = Color::new(theme.palette().quiet, SCROLL_THUMB_OPACITY);
        for role in [SurfaceRole::Window, SurfaceRole::Space, SurfaceRole::Menu] {
            let track = theme.surface(role).fill.rgb;
            contrast(composite(thumb, track), track, 3.);
        }
    }
}

#[test]
fn floating_surfaces_keep_elevation_without_standard_outlines() {
    use SurfaceRole::*;
    let layer = |value, offset_y, blur, spread, inset| Shadow {
        color: Color::hex(value),
        offset_y,
        blur,
        spread,
        inset,
    };
    for (scheme, soft, near, deep) in [
        (
            ColorScheme::Light,
            layer(0x0000001c, 2., 8., -2., false),
            layer(0x0000000f, 1., 2., 0., false),
            layer(0x00000045, 16., 40., -14., false),
        ),
        (
            ColorScheme::Dark,
            layer(0x00000070, 2., 10., -2., false),
            layer(0x0000004d, 1., 2., 0., false),
            layer(0x000000a6, 20., 52., -14., false),
        ),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        for role in [Island, Space, SpaceSheet, Popup, Sheet, Menu, Dialog] {
            let face = theme.surface(role);
            let (soft, near) = match (role, scheme) {
                (Space | SpaceSheet, ColorScheme::Light) => (
                    layer(0x00000030, 2., 16., 0., false),
                    layer(0x00000018, 0., 4., 0., false),
                ),
                (Space | SpaceSheet, ColorScheme::Dark) => (
                    layer(0x00000078, 2., 14., -1., false),
                    layer(0x00000050, 0., 3., 0., false),
                ),
                _ => (soft, near),
            };
            assert_eq!(face.border, None);
            assert_eq!(
                theme
                    .local_surface(role)
                    .expect("local surface")
                    .recipe
                    .border,
                None
            );
            for borders in [BorderPolicy::Defined, BorderPolicy::HighContrast] {
                assert!(Theme { borders, ..theme }.surface(role).border.is_some());
            }
            assert_eq!(face.border_placement, BorderPlacement::Outside);
            assert_eq!(face.shadow, Some(if role == Dialog { deep } else { soft }));
            if role == Dialog {
                assert_eq!(face.shadow_details, &[layer(0x00000014, 1., 3., 0., false)]);
            } else if role == Island && scheme == ColorScheme::Dark {
                assert_eq!(
                    face.shadow_details,
                    &[near, layer(0xffffff0a, 1., 0., 0., true)]
                );
            } else {
                assert_eq!(face.shadow_details, &[near]);
            }
        }
        for borders in [BorderPolicy::Subtle, BorderPolicy::HighContrast] {
            let tab = Theme { borders, ..theme }.surface(SelectedTab);
            assert_eq!(tab.border, None);
            assert_eq!(tab.shadow, None);
            assert!(tab.shadow_details.is_empty());
            contrast(theme.selected_tab_foreground().rgb, tab.fill.rgb, 4.5);
        }
    }
}

#[test]
fn files_shadows_match_across_opaque_and_blurred_faces_and_respect_flat_mode() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let flat = Theme {
            elevation: ElevationPolicy::Flat,
            ..theme
        };
        for role in [SurfaceRole::Space, SurfaceRole::SpaceSheet] {
            let faces = |t: Theme| {
                [
                    t.surface(role),
                    t.blurred_surface(role),
                    t.local_surface(role).expect("local blur").recipe,
                ]
            };
            let opaque = theme.surface(role);
            for (raised, flat) in faces(theme).into_iter().zip(faces(flat)) {
                assert_eq!(raised.shadow, opaque.shadow);
                assert_eq!(raised.shadow_details, opaque.shadow_details);
                assert_eq!(raised.border, None);
                assert_eq!(
                    flat,
                    SurfaceRecipe {
                        shadow: None,
                        shadow_details: &[],
                        ..raised
                    }
                );
            }
        }
    }
}

#[test]
fn live_blur_keeps_geometry_and_respects_high_contrast_without_a_bound() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            material: Material::Translucent(Underlay::Unknown),
            ..Theme::default()
        };
        for role in ROLES {
            let solid = theme.surface(role);
            let glass = theme.blurred_surface(role);
            if matches!(
                role,
                SurfaceRole::Island | SurfaceRole::Window | SurfaceRole::Space
            ) {
                assert!(glass.backdrop.is_some());
                assert!(glass.fill.alpha < 1.);
                assert_eq!(
                    SurfaceRecipe {
                        fill: solid.fill,
                        backdrop: None,
                        ..glass
                    },
                    solid
                );
            } else if role != SurfaceRole::SelectedTab {
                assert_eq!(glass, solid);
            }
            let high = Theme {
                borders: BorderPolicy::HighContrast,
                ..theme
            };
            assert_eq!(high.blurred_surface(role), high.surface(role));
        }
    }
}

#[test]
fn native_window_tints_are_independent_of_local_filter_strength() {
    for (scheme, tint) in [
        (ColorScheme::Light, Color::new(0xfafafa, 0.925)),
        (ColorScheme::Dark, Color::new(0x1b1b1b, 0.90)),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let window = theme.blurred_surface(SurfaceRole::Window);
        assert_eq!(window.fill, tint);
        assert_eq!(
            window.backdrop,
            theme.surface_recipe(SurfaceRole::Window, true).backdrop
        );
    }
}

#[test]
fn dark_islands_stay_lighter_than_the_window_on_the_same_backdrop() {
    let theme = Theme {
        scheme: ColorScheme::Dark,
        ..Theme::default()
    };
    let island = theme.blurred_surface(SurfaceRole::Island).fill;
    let window = theme.blurred_surface(SurfaceRole::Window).fill;
    // Channels composite independently, so this also covers chromatic bases.
    for level in 0..=255 {
        let base = level * 0x010101;
        let raised = composite(island, base);
        let flat = composite(window, base);
        for shift in [0_u32, 8, 16] {
            assert!(((raised >> shift) & 255) >= ((flat >> shift) & 255) + 4);
        }
    }
}

#[test]
fn live_blur_protects_text_focus_and_scroll_tracks_at_both_srgb_extremes() {
    use SurfaceRole::*;

    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let p = theme.palette();
        for backdrop in [0, 0xffffff] {
            for role in [Window, Island] {
                for parent in composite_variants(theme.blurred_surface(role).fill, backdrop) {
                    if role == Window {
                        assert_foregrounds(theme, parent);
                        let thumb = Color::new(p.quiet, SCROLL_THUMB_OPACITY);
                        contrast(composite(thumb, parent), parent, 3.);
                    } else {
                        assert_island_controls(theme, parent);
                    }
                }
            }
        }
    }
}

fn composite_variants(fill: Color, backdrop: u32) -> [u32; 2] {
    let rounded = Color::new(fill.rgb, (fill.alpha * 255.).round() / 255.);
    [composite(fill, backdrop), composite(rounded, backdrop)]
}

#[test]
fn local_island_preserves_paper_and_limits_extreme_pixels_before_tinting() {
    for (scheme, min, max, tint) in [
        (
            ColorScheme::Light,
            [157; 3],
            [255; 3],
            Color::new(0xffffff, 0.72),
        ),
        (
            ColorScheme::Dark,
            [0; 3],
            [96; 3],
            Color::new(0x292929, 0.70),
        ),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let local = theme
            .local_surface(SurfaceRole::Island)
            .expect("standard contrast");
        assert_eq!((local.min_rgb, local.max_rgb), (min, max));
        assert_eq!(local.recipe.fill, tint);
        assert_eq!(local.recipe.backdrop.expect("local filter").blur, 24.);
        assert!(
            Theme {
                borders: BorderPolicy::HighContrast,
                ..theme
            }
            .local_surface(SurfaceRole::Island)
            .is_none()
        );

        let clamp = |mut rgb: [u8; 3]| {
            for (i, channel) in rgb.iter_mut().enumerate() {
                *channel = (*channel).clamp(local.min_rgb[i], local.max_rgb[i]);
            }
            rgb
        };
        let [_, r, g, b] = theme.palette().paper.to_be_bytes();
        assert_eq!(clamp([r, g, b]), [r, g, b]);
        let (limit, inside, outside) = match scheme {
            ColorScheme::Light => (min, min.map(|v| v + 1), min.map(|v| v - 1)),
            ColorScheme::Dark => (max, max.map(|v| v - 1), max.map(|v| v + 1)),
        };
        assert_eq!(clamp(inside), inside);
        assert_eq!(clamp(limit), limit);
        assert_eq!(clamp(outside), limit);
        for pixel in [[0; 3], [255; 3], [r, g, b], inside, limit, outside] {
            let [r, g, b] = clamp(pixel);
            for parent in composite_variants(tint, u32::from_be_bytes([0, r, g, b])) {
                assert_island_controls(theme, parent);
            }
        }
    }
}

#[test]
fn an_island_keeps_its_resting_color_when_ink_arrives() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let paper = theme.palette().paper;
        let local = theme
            .local_surface(SurfaceRole::Island)
            .expect("standard contrast");
        let blank = composite(local.recipe.fill, paper);
        let window = composite(theme.blurred_surface(SurfaceRole::Window).fill, paper);
        let unfiltered = composite(local.clear, window);
        for shift in [0_u32, 8, 16] {
            let channel = |rgb: u32| (rgb >> shift) & 255;
            assert!(
                channel(blank).abs_diff(channel(unfiltered)) <= 5,
                "{blank:06x} beside {unfiltered:06x}"
            );
        }
    }
}

#[test]
fn a_selected_tab_lets_ink_through_and_stays_distinct_from_its_island() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let p = theme.palette();
        let local = theme
            .local_surface(SurfaceRole::Island)
            .expect("standard contrast");
        let tab = theme.blurred_surface(SurfaceRole::SelectedTab).fill;
        let faces = [0., 0.15].map(|ink| {
            let island = composite(
                local.recipe.fill,
                composite(Color::new(p.ink, ink), p.paper),
            );
            (island, composite(tab, island))
        });
        let green = |rgb: u32| (rgb >> 8) & 255;
        // Before the filter strengthens the ink any further.
        assert!(green(faces[0].1).abs_diff(green(faces[1].1)) >= 2);
        for (island, tab) in faces {
            assert_ne!(island, tab);
        }
    }
}

fn assert_files_controls(theme: Theme, parent: u32) {
    assert_foregrounds(theme, parent);
    let p = theme.palette();
    let thumb = Color::new(p.quiet, SCROLL_THUMB_OPACITY);
    contrast(composite(thumb, parent), parent, 3.);
    let row = theme.control(ControlRole::Quiet);
    let secondary = theme.files_secondary().rgb;
    for (state, minimum) in [(row.fill, 4.5), (row.hover, 4.5), (row.pressed, 3.)] {
        let bg = composite(state, parent);
        contrast(secondary, bg, minimum);
        contrast(p.ink, bg, 4.5);
        contrast(p.focus, bg, 3.);
    }
}

#[test]
fn a_docked_sidebar_shows_the_desktop_through_the_window_tint_and_stays_readable() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let solid = theme.surface(SurfaceRole::Space);
        let glass = theme.blurred_surface(SurfaceRole::Space);
        assert_eq!(glass.fill.rgb, solid.fill.rgb);
        let window = theme.blurred_surface(SurfaceRole::Window).fill;
        let [black, white] = [0, 0xffffff].map(|desktop| {
            let parents = composite_variants(window, desktop);
            for parent in parents {
                for face in composite_variants(glass.fill, parent) {
                    assert_files_controls(theme, face);
                }
            }
            composite(glass.fill, parents[0])
        });
        for shift in [0_u32, 8, 16] {
            let channel = |rgb: u32| (rgb >> shift) & 255;
            assert!(channel(white) - channel(black) >= 8);
            // Whatever is behind the window, the face stays near its solid tone.
            for face in [black, white] {
                assert!(channel(face).abs_diff(channel(solid.fill.rgb)) <= 20);
            }
        }
    }
}

#[test]
fn files_backgrounds_brighten_only_the_sidebar_and_protect_pressed_rows() {
    use SurfaceRole::*;
    for (scheme, rgb, panel, alpha, native, bound) in [
        (
            ColorScheme::Light,
            0xffffff,
            0xebebeb,
            0.80,
            0.50,
            Underlay::Light { min_channel: 192 },
        ),
        (
            ColorScheme::Dark,
            0x292929,
            0x202020,
            0.78,
            0.60,
            Underlay::Dark { max_channel: 64 },
        ),
    ] {
        let theme = Theme {
            scheme,
            accent: Accent::Ember,
            ..Theme::default()
        };
        let glass = Theme {
            material: Material::Translucent(bound),
            ..theme
        };
        for role in [Panel, Dock(DockSide::Left), Dock(DockSide::Right)] {
            assert_eq!(theme.surface(role).fill, Color::opaque(panel));
            assert_eq!(glass.surface(role).fill, Color::new(panel, alpha));
        }
        assert_eq!(theme.blurred_surface(Space).fill, Color::new(rgb, native));
        for role in [Space, SpaceSheet] {
            assert_eq!(theme.surface(role).fill, Color::opaque(rgb));
            assert_eq!(glass.surface(role).fill, Color::new(rgb, alpha));
            let local = theme.local_surface(role).expect("filtered Files");
            let (bounded, filtered) = match scheme {
                ColorScheme::Light => (0xc0c0c0, 0xbebebe),
                ColorScheme::Dark => (0x404040, 0x5b5b5b),
            };
            for (fill, backdrop) in [
                (glass.surface(role).fill, bounded),
                (local.recipe.fill, filtered),
            ] {
                for face in composite_variants(fill, backdrop) {
                    assert_local_contrast(theme, role, face);
                }
            }
        }
    }
}

#[test]
fn files_shows_ink_beneath_it_and_stays_readable() {
    for (scheme, role, density, visible) in [
        (ColorScheme::Light, SurfaceRole::SpaceSheet, 0.15, 8),
        (ColorScheme::Dark, SurfaceRole::SpaceSheet, 0.15, 6),
        (ColorScheme::Light, SurfaceRole::Space, 0.1, 8),
        (ColorScheme::Dark, SurfaceRole::Space, 0.1, 6),
    ] {
        let theme = Theme {
            scheme,
            ..Theme::default()
        };
        let p = theme.palette();
        let local = theme.local_surface(role).expect("standard contrast");
        assert_eq!(
            local.recipe.fill.rgb,
            match scheme {
                ColorScheme::Light => 0xffffff,
                ColorScheme::Dark => 0x212121,
            }
        );
        let low = u32::from_be_bytes([0, local.min_rgb[0], local.min_rgb[1], local.min_rgb[2]]);
        let high = u32::from_be_bytes([0, local.max_rgb[0], local.max_rgb[1], local.max_rgb[2]]);
        for pixel in [low, high, p.paper] {
            for face in composite_variants(local.recipe.fill, pixel) {
                assert_files_controls(theme, face);
            }
        }
        let blank = composite(local.recipe.fill, p.paper);
        assert_eq!(local.clear, Color::opaque(blank));
        if role == SurfaceRole::Space {
            // The native dock has its own aperture over the window tint.
            let window = composite(theme.blurred_surface(SurfaceRole::Window).fill, p.paper);
            let resting = composite(theme.blurred_surface(role).fill, window);
            assert!((resting & 255).abs_diff(blank & 255) <= 5);
        }
        // Ordinary prose stays inside the limits, so its shape survives them.
        // Prose covers about a tenth of its paper.
        let prose = composite(Color::new(p.ink, density * local.ink_gain), p.paper);
        let inked = composite(local.recipe.fill, prose);
        for shift in [8_u32, 16] {
            let channel = |rgb: u32| (rgb >> shift) & 255;
            assert!((channel(low)..=channel(high)).contains(&channel(prose)));
            assert!(channel(blank).abs_diff(channel(inked)) >= visible);
        }
    }
}

fn assert_island_controls(theme: Theme, parent: u32) {
    assert_foregrounds(theme, parent);
    let p = theme.palette();
    let tab = composite(theme.blurred_surface(SurfaceRole::SelectedTab).fill, parent);
    let button = theme.control(ControlRole::Quiet);
    for state in [button.fill, button.hover, button.pressed] {
        let selected = composite(state, tab);
        contrast(theme.selected_tab_foreground().rgb, selected, 4.5);
        contrast(p.focus, selected, 3.);

        let bg = composite(state, parent);
        contrast(button.foreground.rgb, bg, 4.5);
        contrast(button.focus.expect("enabled focus").color.rgb, bg, 3.);
        contrast(theme.blurred_island_detail().rgb, bg, 4.5);
        // History, file markers and the selection glyph.
        for icon in [p.ink, p.quiet, p.accent, p.danger] {
            contrast(icon, bg, 3.);
        }
    }
}

#[test]
fn accents_keep_neutral_containers_and_legible_actions() {
    use Accent::*;
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let baseline = Theme {
            scheme,
            ..Theme::default()
        };
        assert_eq!(baseline.accent, Lagoon);
        for accent in [Lagoon, Ember, Rose, Fern, Nether] {
            let theme = Theme { accent, ..baseline };
            let p = theme.palette();
            assert_eq!(p.focus, p.accent);
            assert_eq!(
                p.accent_soft,
                composite(theme.current(), theme.surface(SurfaceRole::Island).fill.rgb)
            );
            assert_ne!(p.accent, p.danger);
            assert_ne!(p.accent, theme.warning().rgb);
            assert_eq!(p.danger, baseline.palette().danger);
            assert_eq!(theme.warning(), baseline.warning());
            contrast(p.on_accent, p.accent, 4.5);
            contrast(p.ink, p.selection, 4.5);
            contrast(p.accent, p.selection, 3.);
            for bg in [p.paper, p.card, p.hover, p.pressed, p.accent_soft] {
                for fg in [p.ink, p.accent, p.danger] {
                    contrast(fg, bg, 4.5);
                }
            }
            let primary = theme.control(ControlRole::Affirmative);
            assert_eq!(primary.foreground, Color::opaque(0xffffff));
            for fill in [primary.fill, primary.hover, primary.pressed] {
                contrast(primary.foreground.rgb, fill.rgb, 4.5);
                contrast(primary.focus.expect("focus").color.rgb, fill.rgb, 3.);
            }
            let high = Theme {
                borders: BorderPolicy::HighContrast,
                ..theme
            };
            assert_eq!(high.palette().accent, theme.strong().rgb);
            assert_eq!(high.palette().shortcut, p.ink);
            for role in ROLES {
                assert!(high.local_surface(role).is_none());
                let eligible = samples_backdrop(role) && role != SurfaceRole::Window;
                let local = theme.local_surface(role);
                assert_eq!(local.is_some(), eligible);
                let Some(local) = local else { continue };
                assert_eq!(Some(local), baseline.local_surface(role));
                use SurfaceRole::*;
                let (light, dark) = match role {
                    Island | Menu | Popup => (0.72, 0.70),
                    Space | SpaceSheet | Panel | Dock(_) => (0.80, 0.78),
                    Sheet | Dialog => (0.78, 0.76),
                    _ => panic!("unexpected local face {role:?}"),
                };
                assert_eq!(
                    local.recipe.fill.alpha,
                    if scheme == ColorScheme::Light {
                        light
                    } else {
                        dark
                    }
                );
                assert_eq!(
                    local.recipe.backdrop,
                    Some(Backdrop {
                        blur: 24.,
                        saturation: 1.3
                    })
                );
                for channels in [local.min_rgb, local.max_rgb] {
                    let [r, g, b] = channels;
                    for face in
                        composite_variants(local.recipe.fill, u32::from_be_bytes([0, r, g, b]))
                    {
                        assert_local_contrast(theme, role, face);
                    }
                }
            }
        }
    }
}

fn assert_local_contrast(theme: Theme, role: SurfaceRole, face: u32) {
    use SurfaceRole::*;
    let p = theme.palette();
    let button = theme.control(ControlRole::Quiet);
    assert_foregrounds(theme, face);
    match role {
        Island => assert_island_controls(theme, face),
        Space | SpaceSheet | Panel | Dock(_) => {
            assert_files_controls(theme, face);
            let row = composite(theme.surface(FileRow { active: true }).fill, face);
            for state in [button.fill, button.hover, button.pressed] {
                let bg = composite(state, row);
                contrast(theme.file_row_foreground(true).rgb, bg, 4.5);
                contrast(p.focus, bg, 3.);
            }
        }
        Menu | Popup | Dialog | Sheet => {
            let field = theme.surface(Field);
            contrast(field.border.expect("field outline").color.rgb, face, 3.);
            for state in [button.fill, button.hover, button.pressed] {
                contrast(p.shortcut, composite(state, face), 4.5);
            }
            let selected = theme.menu_row(ControlRole::Selected);
            contrast(selected.foreground.rgb, composite(selected.fill, face), 4.5);
        }
        _ => panic!("unexpected local face {role:?}"),
    }
}
