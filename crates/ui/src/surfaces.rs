//! Paint portable surface recipes onto existing GPUI elements.
mod blur;
mod local;
pub(crate) use local::{Layer, Local, Source};

use super::Palette;
use gpui::{
    BorderStyle, Bounds, BoxShadow, Canvas, ContentMask, Corners, FocusHandle, Hsla, PaintQuad,
    Pixels, Styled, Window, canvas, point, px, quad, rgb, transparent_black,
};
use pell_design::appearance::{
    BorderPlacement, Color, ControlRecipe, DockSide, Material, Shadow, Stroke, SurfaceRecipe,
    SurfaceRole,
};
use pell_platform::MaterialCapabilities;

pub(super) fn window_recipe(p: Palette, capabilities: MaterialCapabilities) -> SurfaceRecipe {
    if capabilities.window_blur {
        p.theme.blurred_surface(SurfaceRole::Window)
    } else {
        recipe(p, SurfaceRole::Window)
    }
}

/// The docked sidebar's face over the window tint, or none when the window is
/// opaque. [`Layer::dock`] chooses between it and the filtered text.
fn docked_face(
    p: Palette,
    capabilities: MaterialCapabilities,
    radius: f32,
) -> Option<SurfaceRecipe> {
    let mut face = capabilities
        .window_blur
        .then(|| p.theme.blurred_surface(SurfaceRole::Space))
        .filter(|face| face.backdrop.is_some())?;
    face.geometry.radius = radius;
    Some(face)
}

fn paint_glass(face: SurfaceRecipe, bounds: Bounds<Pixels>, window: &mut Window) {
    let corners = Corners::from(px(face.geometry.radius));
    let shadows = layers(face, false);
    paint_outside(bounds, face.geometry.radius, &shadows, window);
    window.paint_quad(quad(
        bounds,
        corners,
        color(face.fill),
        px(0.),
        transparent_black(),
        BorderStyle::default(),
    ));
    window.paint_inset_shadows(bounds, corners, &shadows);
}

/// The drop shadows that every floating surface casts, for an opaque face with
/// its own colors.
pub(super) fn floating_shadows(p: Palette) -> Vec<BoxShadow> {
    let recipe = recipe(p, SurfaceRole::Menu);
    recipe
        .shadow
        .into_iter()
        .chain(recipe.shadow_details.iter().copied())
        .map(paint_shadow)
        .collect()
}

/// The drop shadows, inset light and edge of a face, back to front.
fn layers(face: SurfaceRecipe, opaque: bool) -> Vec<BoxShadow> {
    face.shadow
        .into_iter()
        .chain(face.shadow_details.iter().copied())
        .map(paint_shadow)
        .chain(
            face.border
                .map(|stroke| contour(stroke, face.border_placement, opaque)),
        )
        .collect()
}

/// Paint drop shadows around a translucent face, but not beneath it. GPUI
/// paints them under the whole shape, where they would darken the fill.
fn paint_outside(bounds: Bounds<Pixels>, radius: f32, shadows: &[BoxShadow], window: &mut Window) {
    let corners = Corners::from(px(radius));
    let client = Bounds::new(Default::default(), window.viewport_size());
    for bounds_outside in outside(bounds, radius, client, window.scale_factor()) {
        let mask = ContentMask {
            bounds: bounds_outside,
        };
        window.with_content_mask(Some(mask), |window| {
            window.paint_drop_shadows(bounds, corners, shadows);
        });
    }
}

/// Disjoint strips that cover the client around a rounded face. The corners
/// follow the curve to the nearest device pixel, so the shadow meets the edge.
fn outside(
    face: Bounds<Pixels>,
    radius: f32,
    client: Bounds<Pixels>,
    scale: f32,
) -> Vec<Bounds<Pixels>> {
    let strip = |left, top, right, bottom| {
        Bounds::from_corners(point(left, top), point(right, bottom)).intersect(&client)
    };
    let radius = radius.max(0.) * scale;
    let steps = radius.ceil() as usize;
    let device = |pixels: f32| px(pixels / scale);
    let depth = device(steps as f32);
    let mut strips = vec![
        strip(client.left(), client.top(), client.right(), face.top()),
        strip(
            client.left(),
            face.bottom(),
            client.right(),
            client.bottom(),
        ),
        strip(
            client.left(),
            face.top() + depth,
            face.left(),
            face.bottom() - depth,
        ),
        strip(
            face.right(),
            face.top() + depth,
            client.right(),
            face.bottom() - depth,
        ),
    ];
    // How far the curve is from the side, through the middle of a pixel row.
    let inset = |step: usize| {
        let rise = (radius - step as f32 - 0.5).max(0.);
        (radius - (radius * radius - rise * rise).sqrt()).round()
    };
    let mut start = 0;
    while start < steps {
        // Rows near the straight side share an inset, and so a strip.
        let same = (start..steps).take_while(|&step| inset(step) == inset(start));
        let end = start + same.count();
        let (near, far) = (device(start as f32), device(end as f32));
        let inset = device(inset(start));
        for (top, bottom) in [
            (face.top() + near, face.top() + far),
            (face.bottom() - far, face.bottom() - near),
        ] {
            strips.push(strip(client.left(), top, face.left() + inset, bottom));
            strips.push(strip(face.right() - inset, top, client.right(), bottom));
        }
        start = end;
    }
    strips.retain(|strip| !strip.is_empty());
    strips
}

// Keep the default opaque. Only a live editor layer can supply local ink.
// Native window blur cannot sample pixels inside the client.
pub(crate) fn recipe(p: Palette, role: SurfaceRole) -> SurfaceRecipe {
    let mut theme = p.theme;
    theme.material = Material::Opaque;
    rasterize_exterior(theme.surface(role), p.scale_factor)
}

fn rasterize_exterior(mut recipe: SurfaceRecipe, scale: f32) -> SurfaceRecipe {
    if recipe.fill.alpha == 1.
        && recipe.border_placement != BorderPlacement::Inset
        && let Some(stroke) = recipe.border.as_mut()
    {
        // Taffy snaps border boxes to device pixels. GPUI floors and ceils
        // translated or spread shadow bounds. Use the middle of the bin
        // that covers the nearest whole number of device pixels, leaving
        // room for floating-point error when converting back to pixels.
        let device_width = (stroke.width * scale).round().max(1.);
        stroke.width = (device_width - 0.5) / scale;
    }
    recipe
}

pub(super) fn color(value: Color) -> Hsla {
    let mut rgba = rgb(value.rgb);
    rgba.a = value.alpha;
    rgba.into()
}

fn contour(stroke: Stroke, placement: BorderPlacement, opaque: bool) -> BoxShadow {
    let width = px(stroke.width);
    let at = |x| BoxShadow::new(x, px(0.), color(stroke.color));
    match (placement, opaque) {
        (BorderPlacement::Inset, _) | (BorderPlacement::Outside, false) => {
            at(px(0.)).spread_radius(width).inset()
        }
        (BorderPlacement::Outside, true) => at(px(0.)).spread_radius(width),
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

/// A line around the element that holds this, touching its edge. The center
/// stays clear, so a translucent fill keeps its color. It takes no space or
/// input.
pub(super) fn outside_edge(radius: f32, stroke: Stroke) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            window.paint_quad(outside_quad(bounds, radius, stroke, window.scale_factor()));
        },
    )
    .absolute()
    .inset_0()
}

/// The width is a whole number of device pixels, so the line never overlaps the
/// element or leaves a gap beside it.
fn outside_quad(bounds: Bounds<Pixels>, radius: f32, stroke: Stroke, scale: f32) -> PaintQuad {
    let width = (stroke.width * scale).round().max(1.) / scale;
    focus_quad(
        bounds.dilate(px(width)),
        radius + width,
        Stroke { width, ..stroke },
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
    let shadows = layers(recipe, recipe.fill.alpha == 1.);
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
                (SurfaceRole::Space, 12.),
                (SurfaceRole::SpaceSheet, 12.),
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
                assert_eq!(
                    SurfaceRecipe {
                        border: expected.border,
                        ..recipe
                    },
                    expected
                );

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
                assert_eq!(
                    recipe.border.map(|stroke| stroke.color),
                    expected.border.map(|stroke| stroke.color)
                );
                if let Some(stroke) = recipe.border {
                    let contour = &shadows[layer_count];
                    assert_eq!(
                        contour.inset,
                        expected.border_placement == BorderPlacement::Inset
                    );
                    assert_eq!(contour.offset, gpui::point(px(0.), px(0.)));
                    assert_eq!(contour.blur_radius, px(0.));
                    assert_eq!(contour.spread_radius, px(stroke.width));
                    assert_eq!(contour.color, color(stroke.color));
                    assert_eq!(contour.color.a, stroke.color.alpha);
                }
            }
        }
    }

    const DEVICE_WIDTHS: [(f32, f32); 7] = [
        (1., 1.),
        (110. / 96., 1.),
        (1.25, 1.),
        (1.5, 2.),
        (2., 2.),
        (3., 3.),
        (4., 4.),
    ];

    #[test]
    fn menu_outline_uses_the_nearest_device_width_at_the_window_scale() {
        for (scheme, rgb) in [
            (ColorScheme::Light, 0x24364e),
            (ColorScheme::Dark, 0xffffff),
        ] {
            let native = Palette::for_scheme(scheme);
            let portable = native.theme.surface(SurfaceRole::Menu);
            let border = portable.border.expect("portable menu outline");
            assert_eq!(
                border,
                Stroke {
                    width: 1.,
                    color: Color {
                        rgb,
                        alpha: 26. / 255.
                    }
                }
            );

            for (scale_factor, pixels) in DEVICE_WIDTHS {
                let p = Palette {
                    scale_factor,
                    ..native
                };
                let face = recipe(p, SurfaceRole::Menu);
                assert_eq!(
                    SurfaceRecipe {
                        border: portable.border,
                        ..face
                    },
                    portable
                );
                let mut element = paint(div(), face);
                let shadows = element.style().box_shadow.as_deref().expect("menu paint");
                let [soft, near, edge] = shadows else {
                    panic!("expected an elevation shadow and an exterior outline");
                };
                assert_eq!(
                    *soft,
                    paint_shadow(portable.shadow.expect("menu elevation"))
                );
                assert_eq!(*near, paint_shadow(portable.shadow_details[0]));
                assert_eq!(edge.color, color(border.color));
                assert_eq!(edge.blur_radius, px(0.));
                assert!(!edge.inset);

                // Window::cover_bounds floors near edges and ceils far edges.
                let spread = f32::from(edge.spread_radius);
                let left = 11. / scale_factor;
                let right = 263. / scale_factor;
                assert_eq!(((left - spread) * scale_factor).floor(), 11. - pixels);
                assert_eq!(((right + spread) * scale_factor).ceil(), 263. + pixels);
            }
        }
    }

    #[test]
    fn opaque_dock_rules_snap_to_the_document_edge_at_each_scale() {
        for (scale_factor, pixels) in DEVICE_WIDTHS {
            let p = Palette {
                scale_factor,
                ..Palette::for_scheme(ColorScheme::Light)
            };
            for side in [DockSide::Left, DockSide::Right] {
                let role = SurfaceRole::Dock(side);
                let portable = p.theme.surface(role);
                assert_eq!(portable.border.expect("portable dock rule").width, 1.);
                let face = recipe(p, role);
                assert_eq!(
                    SurfaceRecipe {
                        border: portable.border,
                        ..face
                    },
                    portable
                );
                let mut element = paint(div(), face);
                let Some([rule]) = element.style().box_shadow.as_deref() else {
                    panic!("expected only a dock rule");
                };
                assert_eq!(rule.spread_radius, px(0.));
                assert_eq!(rule.blur_radius, px(0.));
                assert!(!rule.inset);

                let left = 11. / scale_factor;
                let right = 263. / scale_factor;
                let offset = f32::from(rule.offset.x);
                let painted_left = ((left + offset) * scale_factor).floor();
                let painted_right = ((right + offset) * scale_factor).ceil();
                match side {
                    DockSide::Left => {
                        assert!(painted_left >= 11.);
                        assert_eq!(painted_right, 263. + pixels);
                    }
                    DockSide::Right => {
                        assert_eq!(painted_left, 11. - pixels);
                        assert!(painted_right <= 263.);
                    }
                }
            }
        }
    }

    #[test]
    fn inset_and_translucent_strokes_keep_their_logical_width() {
        let p = Palette {
            scale_factor: 4.,
            ..Palette::for_scheme(ColorScheme::Dark)
        };
        let face = p.theme.surface(SurfaceRole::Card);
        assert!(face.border.is_some());
        assert_eq!(recipe(p, SurfaceRole::Card), face);
        let field = p.theme.surface(SurfaceRole::Field);
        assert_eq!(recipe(p, SurfaceRole::Field), field);
        let translucent = Theme {
            material: Material::Translucent(Underlay::Dark { max_channel: 64 }),
            ..p.theme
        };
        for role in [
            SurfaceRole::Menu,
            SurfaceRole::Dock(DockSide::Left),
            SurfaceRole::Dock(DockSide::Right),
        ] {
            let face = translucent.surface(role);
            assert!(face.fill.alpha < 1.);
            assert_eq!(rasterize_exterior(face, p.scale_factor), face);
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
    fn an_outside_edge_surrounds_the_element_and_leaves_its_center_clear() {
        let field = Bounds::new(gpui::point(px(24.), px(75.)), gpui::size(px(182.), px(30.)));
        let stroke = Stroke {
            width: 1.,
            ..Theme::default().focus_ring().stroke
        };
        for (scale, device) in [(1., 1.), (1.25, 1.), (1.5, 2.), (2., 2.)] {
            let edge = outside_quad(field, 7., stroke, scale);
            let width = edge.border_widths.top;
            assert!((f32::from(width) * scale - device).abs() < 1e-4, "{scale}");
            assert_eq!(edge.border_widths, gpui::Edges::from(width));
            assert_eq!(edge.bounds, field.dilate(width));
            assert_eq!(edge.corner_radii, gpui::Corners::from(px(7.) + width));
            assert_eq!(edge.background, gpui::Background::from(transparent_black()));
            assert_eq!(edge.border_color, color(stroke.color));
        }
    }

    #[test]
    fn pointer_hints_cast_the_shadow_of_a_menu_without_its_edge() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let hint = floating_shadows(p);
            let island = layers(recipe(p, SurfaceRole::Island), true);
            assert_eq!(hint.len(), 2);
            assert_eq!(hint, island[..2]);
            assert!(hint.iter().all(|layer| !layer.inset));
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
    fn only_the_window_root_paints_the_native_tint() {
        use SurfaceRole::{Dialog, Island, Menu, Window};
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let native = MaterialCapabilities {
                window_blur: true,
                local_blur: false,
            };
            let tint = window_recipe(p, native);
            assert_eq!(tint, p.theme.blurred_surface(Window));
            assert!(tint.fill.alpha < 1.);
            assert_eq!(
                window_recipe(p, MaterialCapabilities::default()),
                recipe(p, Window)
            );
            // The caption mask uses the ordinary Window recipe.
            for role in [Window, Dialog, Menu, Island] {
                let face = recipe(p, role);
                assert_eq!(face.fill.alpha, 1.);
                assert!(face.backdrop.is_none());
            }
            assert!(
                crate::application("document", p)
                    .style()
                    .background
                    .is_none()
            );
            assert!(
                crate::content_layer("document-backdrop", p)
                    .style()
                    .background
                    .is_none()
            );
        }
    }

    #[test]
    fn a_docked_face_needs_window_blur_and_keeps_its_shadow_outside() {
        let blurred = MaterialCapabilities {
            window_blur: true,
            local_blur: false,
        };
        let p = Palette::for_scheme(ColorScheme::Light);
        let radius = pell_design::placement::browser::PANEL_RADIUS;
        let face = docked_face(p, blurred, radius).expect("translucent dock");
        assert_eq!(face.geometry.radius, radius);
        assert!(docked_face(p, MaterialCapabilities::default(), radius).is_none());
        let high = Palette::new(Theme {
            borders: BorderPolicy::HighContrast,
            ..Theme::default()
        });
        assert!(docked_face(high, blurred, radius).is_none());

        let client = Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(300.), px(200.)));
        let face = Bounds::new(gpui::point(px(8.), px(48.)), gpui::size(px(244.), px(144.)));
        for (scale, radius) in [(1., radius), (1.25, radius), (2., radius), (2., 12.)] {
            let strips = outside(face, radius, client, scale);
            assert!(strips.len() <= 4 + 4 * 24, "{}", strips.len());
            for y in 0..(200. * scale) as usize {
                for x in 0..(300. * scale) as usize {
                    let at =
                        gpui::point(px((x as f32 + 0.5) / scale), px((y as f32 + 0.5) / scale));
                    let hits = strips.iter().filter(|strip| strip.contains(&at)).count();
                    assert!(hits <= 1, "{at:?} is painted twice");
                    // Distance past the rounded edge, positive outside.
                    let half = gpui::point(face.size.width / 2., face.size.height / 2.);
                    let away = at - face.origin - half;
                    let dx = f32::from(away.x).abs() - f32::from(half.x) + radius;
                    let dy = f32::from(away.y).abs() - f32::from(half.y) + radius;
                    let distance = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - radius;
                    // Within a device pixel the edge itself is partly covered.
                    if distance * scale < -1. {
                        assert_eq!(hits, 0, "{at:?} shows through the face");
                    } else if distance * scale > 1. {
                        assert_eq!(hits, 1, "{at:?} lost its shadow");
                    }
                }
            }
        }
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
            assert_eq!(recipe, rasterize_exterior(resolved.surface(role), 1.));
            assert_eq!(recipe.fill.alpha, 1.);
            assert_eq!(recipe.backdrop, None);
        }
    }
}
