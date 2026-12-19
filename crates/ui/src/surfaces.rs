//! Paint portable surface recipes onto existing GPUI elements.
use super::Palette;
use gpui::{
    BorderStyle, Bounds, BoxShadow, Canvas, FocusHandle, Hsla, PaintQuad, Pixels, Styled, canvas,
    px, quad, rgb, transparent_black,
};
use pell_design::appearance::{
    BorderPlacement, Color, ControlRecipe, DockSide, Material, Shadow, Stroke, SurfaceRecipe,
    SurfaceRole,
};
use pell_platform::{Backdrop, Surface};

pub(crate) fn recipe(p: Palette, role: SurfaceRole) -> SurfaceRecipe {
    let surface = match role {
        SurfaceRole::Window => Surface::Window,
        _ => Surface::Local,
    };
    let mut theme = p.theme;
    theme.material = match pell_platform::backdrop(surface) {
        Backdrop::Opaque => Material::Opaque,
    };
    theme.surface(role)
}

pub(super) fn color(value: Color) -> Hsla {
    let mut rgba = rgb(value.rgb);
    rgba.a = value.alpha;
    rgba.into()
}

// Taffy snaps border boxes to device pixels. GPUI floors and ceils shadow
// bounds, so a full logical pixel of spread at 110 DPI covers two device
// pixels outside a snapped face. Keep the one-pixel design token and
// compensate only the raster spread of opaque exterior contours.
const OUTSIDE_SPREAD_FACTOR: f32 = 0.75;

fn contour(stroke: Stroke, placement: BorderPlacement, opaque: bool) -> BoxShadow {
    let width = px(stroke.width);
    let at = |x| BoxShadow::new(x, px(0.), color(stroke.color));
    match (placement, opaque) {
        (BorderPlacement::Inset, _) | (BorderPlacement::Outside, false) => {
            at(px(0.)).spread_radius(width).inset()
        }
        (BorderPlacement::Outside, true) => {
            at(px(0.)).spread_radius(px(stroke.width * OUTSIDE_SPREAD_FACTOR))
        }
        (BorderPlacement::DockRule(side), opaque) => {
            let outside = match side {
                DockSide::Left => width,
                DockSide::Right => -width,
            };
            if opaque {
                at(outside)
            } else {
                // Inset shadows paint the complement of the shifted hole.
                at(-outside).inset()
            }
        }
    }
}

fn paint_shadow(shadow: Shadow) -> BoxShadow {
    let layer = BoxShadow::new(px(0.), px(shadow.offset_y), color(shadow.color))
        // GPUI takes Gaussian sigma. CSS blur radius is twice sigma.
        .blur_radius(px(shadow.blur / 2.))
        .spread_radius(px(shadow.spread));
    if shadow.inset { layer.inset() } else { layer }
}

pub(super) fn focus_cue(focus: &FocusHandle, radius: f32, stroke: Stroke) -> Canvas<()> {
    // The absolute canvas spans the padding box on a standard control.
    focus_outline(focus, (radius - 2.).max(0.), stroke).inset_0()
}

pub(super) fn menu_focus_cue(
    focus: &FocusHandle,
    radius: f32,
    stroke: Stroke,
    reserved_border: f32,
) -> Canvas<()> {
    // Expand from the padding box to the full border box in layout, so the
    // negative insets snap together with the row's reserved border.
    let inset = px(-reserved_border);
    focus_outline(focus, radius, stroke)
        .top(inset)
        .right(inset)
        .bottom(inset)
        .left(inset)
}

fn focus_outline(focus: &FocusHandle, radius: f32, stroke: Stroke) -> Canvas<()> {
    let focus = focus.clone();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if focus.is_focused(window) {
                window.paint_quad(focus_quad(bounds, radius, stroke));
            }
        },
    )
    .absolute()
}

fn focus_quad(bounds: Bounds<Pixels>, radius: f32, stroke: Stroke) -> PaintQuad {
    quad(
        bounds,
        px(radius),
        transparent_black(),
        px(stroke.width),
        color(stroke.color),
        BorderStyle::default(),
    )
}

pub(super) fn paint_control<E: Styled>(element: E, recipe: ControlRecipe) -> E {
    element
        .bg(color(recipe.fill))
        .text_color(color(recipe.foreground))
        .rounded(px(recipe.radius))
        .shadow(
            recipe
                .border
                .into_iter()
                .map(|stroke| contour(stroke, BorderPlacement::Inset, false))
                .collect(),
        )
}

pub(crate) fn paint<E: Styled>(element: E, recipe: SurfaceRecipe) -> E {
    // GPUI paints outer layers before the fill and inset layers over it.
    // Opaque fills hide the center of an exterior shadow. On translucent
    // faces paint the contour one stroke-width inward so it cannot tint the
    // center. This also keeps it visible inside a scrolling surface's clip.
    let shadows = recipe
        .shadow
        .into_iter()
        .chain(recipe.shadow_details.iter().copied())
        .map(paint_shadow)
        .chain(
            recipe
                .border
                .map(|stroke| contour(stroke, recipe.border_placement, recipe.fill.alpha == 1.)),
        )
        .collect();
    element
        .bg(color(recipe.fill))
        .rounded(px(recipe.geometry.radius))
        .shadow(shadows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::div;
    use pell_design::appearance::{
        BorderPolicy, ColorScheme, ControlRole, ElevationPolicy, ShapeProfile, Theme, Underlay,
    };

    #[test]
    fn focus_quad_leaves_the_contour_and_interaction_fill_visible() {
        let outer = Bounds::new(gpui::point(px(10.), px(20.)), gpui::size(px(80.), px(32.)));
        let padding_box = outer.dilate(px(-2.));
        for borders in [
            BorderPolicy::Subtle,
            BorderPolicy::Defined,
            BorderPolicy::Minimal,
            BorderPolicy::HighContrast,
        ] {
            let theme = Theme {
                borders,
                ..Theme::default()
            };
            let face = theme.control(ControlRole::Affirmative);
            let mut baseline = div().border_2().px_2();
            let mut painted = paint_control(div().border_2().px_2(), face);
            let style = painted.style();
            assert_eq!(style.border_widths, baseline.style().border_widths);
            assert_eq!(style.padding, baseline.style().padding);
            let shadows = style.box_shadow.as_deref().expect("control paint list");
            let stroke = face.focus.expect("affirmative focus");
            let cue = focus_quad(padding_box, face.radius - 2., stroke);
            assert_eq!(cue.bounds, outer.dilate(px(-2.)));
            assert_eq!(cue.border_widths, gpui::Edges::from(px(2.)));
            assert_eq!(cue.corner_radii, gpui::Corners::from(px(face.radius - 2.)));
            assert_eq!(cue.background, gpui::Background::from(transparent_black()));
            assert_eq!(cue.border_color, color(stroke.color));
            if matches!(borders, BorderPolicy::Minimal | BorderPolicy::Subtle) {
                assert!(shadows.is_empty());
            } else {
                let [edge] = shadows else {
                    panic!("expected one inset contour");
                };
                assert!(edge.inset);
                assert_eq!(
                    cue.bounds.origin.x - outer.origin.x - edge.spread_radius,
                    px(1.)
                );
            }
        }
    }

    #[test]
    fn surface_roles_paint_their_recipes_in_both_themes() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let theme = Theme {
                scheme,
                ..Theme::default()
            };
            for (role, radius) in [
                (SurfaceRole::Window, 0.),
                (SurfaceRole::Island, 12.),
                (SurfaceRole::Popup, 12.),
                (SurfaceRole::Menu, 12.),
                (SurfaceRole::Dialog, 20.),
                (SurfaceRole::Sheet, 0.),
                (SurfaceRole::Card, 12.),
                (SurfaceRole::FileRow { active: true }, 9.),
                (SurfaceRole::FileRow { active: false }, 9.),
                (SurfaceRole::SelectedTab, 8.),
            ] {
                let expected = theme.surface(role);
                let recipe = recipe(Palette::for_scheme(scheme), role);
                assert_eq!(recipe, expected);

                let mut baseline = div().rounded(px(radius)).px_2().border_2();
                let mut painted = paint(div().px_2().border_2(), recipe);
                let style = painted.style();
                assert_eq!(
                    style.background,
                    div().bg(color(expected.fill)).style().background
                );
                assert_eq!(style.corner_radii, baseline.style().corner_radii);
                assert_eq!(style.padding, baseline.style().padding);
                assert_eq!(style.border_widths, baseline.style().border_widths);

                let shadows = style.box_shadow.as_deref().expect("explicit paint list");
                let drops_and_glints = expected
                    .shadow
                    .into_iter()
                    .chain(expected.shadow_details.iter().copied());
                let layer_count =
                    usize::from(expected.shadow.is_some()) + expected.shadow_details.len();
                assert_eq!(
                    shadows.len(),
                    layer_count + usize::from(expected.border.is_some())
                );

                for (painted, shadow) in shadows.iter().zip(drops_and_glints) {
                    assert_eq!(painted.inset, shadow.inset);
                    assert_eq!(painted.offset, gpui::point(px(0.), px(shadow.offset_y)));
                    assert_eq!(painted.blur_radius, px(shadow.blur / 2.));
                    assert_eq!(painted.spread_radius, px(shadow.spread));
                    assert_eq!(painted.color, color(shadow.color));
                    assert_eq!(painted.color.a, shadow.color.alpha);
                }
                if let Some(stroke) = expected.border {
                    let contour = &shadows[layer_count];
                    assert_eq!(
                        contour.inset,
                        expected.border_placement == BorderPlacement::Inset
                    );
                    assert_eq!(contour.offset, gpui::point(px(0.), px(0.)));
                    assert_eq!(contour.blur_radius, px(0.));
                    let spread = if contour.inset {
                        stroke.width
                    } else {
                        stroke.width * OUTSIDE_SPREAD_FACTOR
                    };
                    assert_eq!(contour.spread_radius, px(spread));
                    assert_eq!(contour.color, color(stroke.color));
                    assert_eq!(contour.color.a, stroke.color.alpha);
                }
            }
        }
    }

    #[test]
    fn menu_outline_avoids_excess_device_pixels_on_snapped_faces() {
        for (scheme, rgb) in [
            (ColorScheme::Light, 0x24364e),
            (ColorScheme::Dark, 0xffffff),
        ] {
            let face = Theme {
                scheme,
                ..Theme::default()
            }
            .surface(SurfaceRole::Menu);
            let edge = face.border.expect("menu outline");
            let shadow = contour(edge, face.border_placement, true);
            assert_eq!(edge.width, 1.);
            assert_eq!(
                edge.color,
                Color {
                    rgb,
                    alpha: 26. / 255.
                }
            );
            assert_eq!(shadow.color, color(edge.color));
            assert_eq!(shadow.blur_radius, px(0.));

            // Window::cover_bounds floors near edges and ceils far edges.
            let spread = f32::from(shadow.spread_radius);
            for (scale, pixels) in [(1., 1.), (110. / 96., 1.), (1.25, 1.), (1.5, 2.), (2., 2.)] {
                let left = 11. / scale;
                let right = 263. / scale;
                assert_eq!(((left - spread) * scale).floor(), 11. - pixels);
                assert_eq!(((right + spread) * scale).ceil(), 263. + pixels);
            }
        }
    }

    #[test]
    fn menu_focus_outline_uses_the_full_row_bounds_and_the_theme_stroke() {
        let bounds = Bounds::new(gpui::point(px(10.), px(20.)), gpui::size(px(220.), px(28.)));
        for (scheme, rgb) in [
            (ColorScheme::Light, 0x315fc5),
            (ColorScheme::Dark, 0xa5c7ff),
        ] {
            let face = Theme {
                scheme,
                ..Theme::default()
            }
            .menu_row(ControlRole::Quiet);
            let stroke = face.focus.expect("enabled menu focus");
            let outline = focus_quad(bounds, face.radius, stroke);
            assert_eq!(outline.bounds, bounds);
            assert_eq!(outline.corner_radii, gpui::Corners::from(px(7.)));
            assert_eq!(outline.border_widths, gpui::Edges::from(px(2.)));
            assert_eq!(outline.border_color, Hsla::from(gpui::rgb(rgb)));
            assert_eq!(
                outline.background,
                gpui::Background::from(transparent_black())
            );
        }
    }

    #[test]
    fn border_and_elevation_policies_replace_previous_paint_independently() {
        let mut theme = Theme {
            borders: BorderPolicy::Minimal,
            shape: ShapeProfile {
                surface_radius: 17.,
                ..ShapeProfile::default()
            },
            ..Theme::default()
        };
        let mut raised = paint(
            div().shadow_md(),
            recipe(Palette::new(theme), SurfaceRole::Island),
        );
        let shadows = raised
            .style()
            .box_shadow
            .as_deref()
            .expect("explicit paint list");
        assert!(matches!(shadows, [far, near, highlight]
            if !far.inset && !near.inset && highlight.inset));
        assert_eq!(
            raised.style().corner_radii,
            div().rounded(px(17.)).style().corner_radii
        );

        theme.elevation = ElevationPolicy::Flat;
        let mut flat = paint(raised, recipe(Palette::new(theme), SurfaceRole::Island));
        assert_eq!(flat.style().box_shadow.as_deref(), Some([].as_slice()));

        theme.borders = BorderPolicy::Defined;
        let mut outlined = paint(flat, recipe(Palette::new(theme), SurfaceRole::Island));
        let shadows = outlined
            .style()
            .box_shadow
            .as_deref()
            .expect("explicit paint list");
        assert!(matches!(shadows, [stroke] if !stroke.inset));
    }

    #[test]
    fn translucent_contours_leave_the_center_clear_without_changing_elevation() {
        let theme = Theme {
            material: Material::Translucent(Underlay::Light { min_channel: 192 }),
            ..Theme::default()
        };
        let bounds = Bounds::new(gpui::point(px(10.), px(20.)), gpui::size(px(80.), px(32.)));
        let center = gpui::point(px(50.), px(36.));
        let near_top = gpui::point(px(50.), px(20.5));

        for role in [SurfaceRole::Island, SurfaceRole::Menu, SurfaceRole::Dialog] {
            let face = theme.surface(role);
            assert!(face.fill.alpha < 1.);
            let mut element = paint(div(), face);
            let shadows = element
                .style()
                .box_shadow
                .as_deref()
                .expect("surface paint");
            let (edge, elevation) = shadows.split_last().expect("exterior contour fallback");
            let expected: Vec<_> = face
                .shadow
                .into_iter()
                .chain(face.shadow_details.iter().copied())
                .map(paint_shadow)
                .collect();
            assert_eq!(elevation, expected.as_slice());
            assert_eq!(
                edge.color,
                color(face.border.expect("surface contour").color)
            );
            assert_eq!(edge.offset, gpui::point(px(0.), px(0.)));
            assert_eq!(edge.spread_radius, px(1.));
            assert!(inset_covers(edge, bounds, near_top));
            assert!(!inset_covers(edge, bounds, center));
        }
    }

    #[test]
    fn dock_rule_marks_only_the_document_facing_edge_in_both_materials() {
        let bounds = Bounds::new(gpui::point(px(10.), px(20.)), gpui::size(px(80.), px(32.)));
        let center = gpui::point(px(50.), px(36.));
        for (side, x, edge, opposite) in [
            (DockSide::Left, 1., 89.5, 10.5),
            (DockSide::Right, -1., 10.5, 89.5),
        ] {
            for material in [
                Material::Opaque,
                Material::Translucent(Underlay::Light { min_channel: 192 }),
            ] {
                let face = Theme {
                    material,
                    ..Theme::default()
                }
                .surface(SurfaceRole::Dock(side));
                let mut element = paint(div(), face);
                let Some([rule]) = element.style().box_shadow.as_deref() else {
                    panic!("expected a single rule");
                };
                assert_eq!(rule.spread_radius, px(0.));
                assert_eq!(rule.blur_radius, px(0.));
                assert_eq!(rule.color, color(face.border.expect("dock rule").color));

                assert_eq!(face.fill.alpha == 1., material == Material::Opaque);
                if material == Material::Opaque {
                    assert!(!rule.inset);
                    assert_eq!(rule.offset, gpui::point(px(x), px(0.)));
                    // The opaque face masks the interior of the shifted shape.
                    let shape = bounds + rule.offset;
                    let visible = |point| shape.contains(&point) && !bounds.contains(&point);
                    assert!(visible(gpui::point(px(edge + x), center.y)));
                    assert!(!visible(gpui::point(px(opposite - x), center.y)));
                    assert!(!visible(center));
                } else {
                    assert_eq!(rule.offset, gpui::point(px(-x), px(0.)));
                    assert!(inset_covers(rule, bounds, gpui::point(px(edge), center.y)));
                    assert!(!inset_covers(
                        rule,
                        bounds,
                        gpui::point(px(opposite), center.y)
                    ));
                    assert!(!inset_covers(rule, bounds, center));
                }
            }
        }
    }

    // Sample straight edges and the center, away from antialiased corners.
    fn inset_covers(
        shadow: &BoxShadow,
        bounds: Bounds<Pixels>,
        point: gpui::Point<Pixels>,
    ) -> bool {
        assert!(shadow.inset);
        assert_eq!(shadow.blur_radius, px(0.));
        let hole = (bounds + shadow.offset).dilate(-shadow.spread_radius);
        bounds.contains(&point) && !hole.contains(&point)
    }

    #[test]
    fn window_and_local_backdrops_resolve_their_own_material() {
        let requested = Theme {
            material: Material::Translucent(Underlay::Light { min_channel: 192 }),
            borders: BorderPolicy::Defined,
            elevation: ElevationPolicy::Flat,
            ..Theme::default()
        };
        for role in [SurfaceRole::Window, SurfaceRole::Menu] {
            assert!(requested.surface(role).backdrop.is_some());
            let resolved = Theme {
                material: Material::Opaque,
                ..requested
            };
            let recipe = recipe(Palette::new(requested), role);
            assert_eq!(recipe, resolved.surface(role));
            assert_eq!(recipe.fill.alpha, 1.);
            assert_eq!(recipe.backdrop, None);
        }
    }
}
