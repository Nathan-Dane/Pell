//! Full-client modal. The host mounts this above chrome and supplies only
//! passive paint behind it so Tab and accessibility cannot enter that tree.
use super::Target;
use crate::{Host, Palette, application, surfaces};
use gpui::{Context, Div, Role, Stateful, Window, div, prelude::*, px};
use pell_design::{
    appearance::{BorderPolicy, SurfaceRole},
    placement::ModalPanel,
};

pub(crate) struct Panel {
    pub layout: ModalPanel,
    pub palette: Palette,
    pub label: &'static str,
    pub serial: u64,
    pub backdrop: Target,
}

impl Panel {
    /// Navigation supplies the compact menu instead of the sidebar when
    /// layout.sidebar is absent. Slots own their scrolling and pinned content.
    pub(crate) fn render(
        self,
        navigation: impl IntoElement,
        main: impl IntoElement,
        host: &Host,
        cx: &Context<Host>,
        dismiss: impl Fn(&mut Host, &mut Window, &mut Context<Host>) + 'static,
    ) -> Stateful<Div> {
        let p = self.palette;
        let layout = self.layout;
        let inset = px(layout.inset);
        let mut paper = surfaces::recipe(p, SurfaceRole::Dialog);
        let mut rail = surfaces::recipe(p, SurfaceRole::Island);
        paper.fill = p.theme.panel_paper();
        rail.fill = p.theme.panel_navigation();
        if p.theme.borders != BorderPolicy::HighContrast {
            paper.border = None;
            rail.border = None;
        }
        let navigation = surfaces::paint(div(), rail)
            .rounded(px(14.))
            .flex()
            .flex_col()
            .flex_none()
            .min_h_0()
            .mt(inset)
            .ml(inset)
            .p(inset)
            .map(|el| match layout.sidebar {
                Some(width) => el.w(px(width)).mb(inset),
                None => el.mr(inset),
            })
            .child(navigation);
        let dialog = surfaces::paint(div().id("panel"), paper)
            .role(Role::Dialog)
            .aria_label(self.label)
            .a11y_synthetic_children(|b| b.parent_node().set_modal())
            .occlude()
            // A press on blank paper interrupts a held button too.
            .capture_any_mouse_down(cx.listener(|host, _, _, _| host.modal_press = None))
            .rounded(px(layout.radius))
            .w(px(layout.width))
            .h(px(layout.height))
            .overflow_hidden()
            .flex()
            .when(layout.sidebar.is_none(), |el| el.flex_col())
            .child(navigation)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(main),
            );

        // GPUI window material filters only behind the OS window. Keep
        // the barrier through release, including a press begun in the panel.
        application(("window-panel", self.serial), p)
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(
                host.guarded_row(
                    div()
                        .id("panel-backdrop")
                        .absolute()
                        .inset_0()
                        .bg(surfaces::color(p.theme.panel_scrim()))
                        .occlude(),
                    self.backdrop,
                    cx,
                    move |host, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        dismiss(host, window, cx);
                    },
                ),
            )
            .child(dialog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_design::appearance::{ColorScheme, Theme};

    #[test]
    fn modal_geometry_keeps_the_main_slot_and_switches_at_client_width() {
        let full = ModalPanel::fit(1080., 720.);
        assert_eq!((full.width, full.height), (960., 652.));
        assert_eq!(full, ModalPanel::fit(5120., 1440.));
        assert_eq!(full.sidebar, Some(222.));
        assert_eq!(
            full.width - full.inset - full.sidebar.expect("wide sidebar"),
            728.
        );
        let edge = ModalPanel::fit(732., 390.);
        assert_eq!(
            (edge.width, edge.height, edge.sidebar),
            (676., 346., Some(222.))
        );
        assert_eq!(ModalPanel::fit(731.5, 390.).sidebar, None);
        let narrow = ModalPanel::fit(430., 390.);
        assert_eq!(
            (narrow.width, narrow.height, narrow.sidebar),
            (414., 374., None)
        );
        assert_eq!(ModalPanel::fit(1., 1.).width, 0.);
    }

    #[test]
    fn modal_faces_are_opaque_and_the_unfiltered_client_is_strongly_dimmed() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            for borders in [BorderPolicy::Subtle, BorderPolicy::HighContrast] {
                let theme = Theme {
                    scheme,
                    borders,
                    ..Theme::default()
                };
                assert_eq!(theme.panel_paper().alpha, 1.);
                assert_eq!(theme.panel_navigation().alpha, 1.);
                assert!(theme.panel_scrim().alpha >= 0.7);
            }
        }
    }
}
