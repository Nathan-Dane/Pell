//! Paint portable surface recipes onto existing GPUI elements.
use super::Palette;
use gpui::{BoxShadow, Hsla, Styled, px, rgb};
use pell_design::appearance::{Color, ControlRecipe, Material, Stroke, SurfaceRecipe, SurfaceRole};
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

fn contour(stroke: Stroke) -> BoxShadow {
    // Paint the edge without reserving layout space.
    BoxShadow::new(px(0.), px(0.), color(stroke.color))
        .spread_radius(px(stroke.width))
        .inset()
}

pub(super) fn paint_control<E: Styled>(element: E, recipe: ControlRecipe) -> E {
    element
        .bg(color(recipe.fill))
        .text_color(color(recipe.foreground))
        .rounded(px(recipe.radius))
        .shadow(recipe.border.into_iter().map(contour).collect())
}

pub(crate) fn paint<E: Styled>(element: E, recipe: SurfaceRecipe) -> E {
    let mut shadows = Vec::new();
    if let Some(shadow) = recipe.shadow {
        shadows.push(
            BoxShadow::new(px(0.), px(shadow.offset_y), color(shadow.color))
                .blur_radius(px(shadow.blur))
                .spread_radius(px(shadow.spread)),
        );
    }
    if let Some(stroke) = recipe.border {
        shadows.push(contour(stroke));
    }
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
    fn control_contour_preserves_the_reserved_focus_border_and_padding() {
        let theme = Theme {
            borders: BorderPolicy::HighContrast,
            ..Theme::default()
        };
        let face = theme.control(ControlRole::Affirmative);
        let base = || div().border_2().px_2();
        let mut baseline = base();
        let mut painted = paint_control(base(), face);
        let style = painted.style();
        assert_eq!(style.border_widths, baseline.style().border_widths);
        assert_eq!(style.padding, baseline.style().padding);
        let shadows = style.box_shadow.as_deref().expect("control paint list");
        assert!(matches!(shadows, [edge] if edge.inset && edge.spread_radius == px(1.)));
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
                (SurfaceRole::Menu, 12.),
                (SurfaceRole::Dialog, 20.),
                (SurfaceRole::Card, 12.),
            ] {
                let expected = theme.surface(role);
                let recipe = recipe(Palette::for_scheme(scheme), role);
                assert_eq!(recipe, expected);

                let mut baseline = div().p_4().border_2().rounded(px(radius));
                let mut painted = paint(div().p_4().border_2(), recipe);
                let style = painted.style();
                assert_eq!(
                    style.background,
                    div().bg(rgb(expected.fill.rgb)).style().background
                );
                assert_eq!(style.corner_radii, baseline.style().corner_radii);
                assert_eq!(style.padding, baseline.style().padding);
                assert_eq!(style.border_widths, baseline.style().border_widths);

                let shadows = style.box_shadow.as_deref().expect("explicit paint list");
                assert_eq!(
                    shadows.len(),
                    usize::from(expected.shadow.is_some()) + usize::from(expected.border.is_some())
                );
                if let Some(shadow) = expected.shadow {
                    let outer = &shadows[0];
                    assert!(!outer.inset);
                    assert_eq!(outer.offset, gpui::point(px(0.), px(shadow.offset_y)));
                    assert_eq!(outer.blur_radius, px(shadow.blur));
                    assert!(outer.spread_radius < px(0.));
                    assert_eq!(outer.spread_radius, px(shadow.spread));
                    assert_eq!(outer.color, color(shadow.color));
                    assert_eq!(outer.color.a, shadow.color.alpha);
                }
                if let Some(stroke) = expected.border {
                    let contour = &shadows[usize::from(expected.shadow.is_some())];
                    assert!(contour.inset);
                    assert_eq!(contour.offset, gpui::point(px(0.), px(0.)));
                    assert_eq!(contour.blur_radius, px(0.));
                    assert_eq!(contour.spread_radius, px(stroke.width));
                    assert_eq!(contour.color, color(stroke.color));
                    assert_eq!(contour.color.a, stroke.color.alpha);
                }
            }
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
        assert!(matches!(shadows, [shadow] if !shadow.inset));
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
        assert!(matches!(shadows, [stroke] if stroke.inset));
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
