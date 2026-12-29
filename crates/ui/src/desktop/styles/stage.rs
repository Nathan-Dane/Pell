use super::*;
use gpui::{Bounds, Pixels, div, point, px, size};

// A Windows overlay also reserves the area below its caption buttons for
// dragging. Keep the panel below both, without changing the table viewport.
pub(super) fn panel_top(caption: pell_platform::Caption) -> Pixels {
    match caption {
        pell_platform::Caption::Overlay { height, .. } => {
            height.max(px(crate::frame::TOP + crate::frame::GROUP))
        }
        _ => px(14.),
    }
}

fn ease(x: f32) -> f32 {
    let curve = |a: f32, b: f32, t: f32| 3. * (1. - t) * t * ((1. - t) * a + t * b) + t * t * t;
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..14 {
        let t = (lo + hi) * 0.5;
        if curve(0.45, 0.2, t) < x {
            lo = t;
        } else {
            hi = t;
        }
    }
    curve(0.05, 1., (lo + hi) * 0.5)
}

impl Host {
    pub(crate) fn style_open(&self) -> bool {
        self.tabs.styles.open
    }
    pub(crate) fn style_progress(&self) -> f32 {
        self.tabs.styles.progress
    }
    pub(crate) fn style_hit(&mut self, role: Role, window: &mut Window, cx: &mut Context<Self>) {
        if !self.style_open() || self.tabs.styles.closing {
            return;
        }
        if self.tabs.styles.question.is_some() {
            self.style_action(Action::Cancel, window, cx);
            return;
        }
        let part = match role {
            Role::Header => Part::Header,
            Role::Pinned => Part::Pinned,
            Role::Total => Part::Total,
            Role::Row | Role::Number => Part::Rows,
        };
        self.style_action(Action::Part(part), window, cx);
        self.tabs.styles.text.visit(Some(role));
        self.tabs.styles.jump = Some(role);
    }
    pub(crate) fn style_stage(
        &mut self,
        p: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.style_open() {
            return None;
        }
        if self.style_target() != self.tabs.styles.owner || self.table_blocked() {
            self.retire_styles(window, cx);
            return None;
        }
        let state = &mut self.tabs.styles;
        let reduced = cx.reduce_motion() || pell_platform::reduced_motion();
        let elapsed = state
            .started
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_secs_f32();
        let phase =
            styles::stage_phase(elapsed, reduced, state.closing.then_some(state.entry_phase));
        if !state.closing {
            state.entry_phase = phase;
        }
        let moving = if state.closing {
            phase > 0.
        } else {
            phase < 1.
        };
        if moving {
            window.request_animation_frame();
        } else if state.closing {
            self.retire_styles(window, cx);
            if let Some(entry) = &self.tabs.styles.entry {
                window.focus(entry, cx);
            }
            return None;
        }

        state.progress = if reduced {
            phase
        } else if phase == 1. {
            1.
        } else {
            ease(phase)
        };
        let travel = if reduced { 1. } else { self.style_progress() };
        let opacity = if reduced { phase } else { 1. };
        let viewport = window.viewport_size();
        let narrow = viewport.width <= px(630.);
        let pane = self.document_pane(window);
        let left = px(pane.start) * (1. - travel);
        let width = (viewport.width
            - left
            - (viewport.width - px(pane.end)) * (1. - travel)
            - if narrow { px(0.) } else { px(374.) * travel })
        .max(px(1.));
        let (sheet, bottom, grid_height) = styles::sheet_layout(viewport.height.into(), travel);
        let height = if narrow {
            px(grid_height)
        } else {
            viewport.height
        };
        let bounds = Bounds::new(point(left, px(0.)), size(width, height));
        let mut root = crate::application("style-stage", p)
            .relative()
            .overflow_hidden();
        if phase < 1. {
            let sidebar = self.sidebar_layer(
                div()
                    .id("style-sidebar")
                    .absolute()
                    .size_full()
                    .left(px(if reduced {
                        0.
                    } else if pane.start > 0. {
                        -pane.start * travel
                    } else {
                        f32::from(viewport.width - px(pane.end)) * travel
                    }))
                    .opacity(if reduced { 1. - phase } else { 1. }),
                p,
                window,
                cx,
            );
            root = root.child(sidebar);
            let fade = if reduced {
                1. - phase
            } else {
                (1. - phase * 440. / 140.).max(0.)
            };
            if fade > 0. {
                let header = self.desktop_header(
                    div()
                        .id("style-chrome")
                        .absolute()
                        .size_full()
                        .opacity(fade),
                    p,
                    Default::default(),
                    window,
                    cx,
                );
                root = root
                    .child(header)
                    .child(self.style_tools_backdrop(p, window, cx).opacity(fade));
            }
            root = root.child(div().absolute().inset_0().occlude());
        }
        let grid = self.style_grid(p, bounds, window, cx);
        root = root.child(
            div()
                .absolute()
                .left(left)
                .top_0()
                .w(width)
                .h(height)
                .child(grid),
        );
        if self.tabs.styles.question.is_some() {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_any_mouse_down(cx.listener(|host, _, window, cx| {
                        cx.stop_propagation();
                        host.style_action(Action::Cancel, window, cx);
                    })),
            );
        }
        let panel_width = if narrow {
            (viewport.width - px(16.)).max(px(1.))
        } else {
            px(352.)
        };
        let panel_height = if narrow {
            px(sheet)
        } else {
            viewport.height - px(14.) - panel_top(self.caption)
        };
        let right = if narrow {
            px(8.)
        } else {
            px(14.) - px(374.) * (1. - travel)
        };
        // The native drag mask is painted last. Reserve the entire panel
        // header, including the style name, reset and undo targets.
        if !narrow && self.caption == pell_platform::Caption::TrafficLights {
            let end = viewport.width - right;
            self.islands.workspace = Some(crate::chrome::WorkspaceIslands {
                files: (end - panel_width, end),
                gap: None,
                tabs: None,
                native_edge: viewport.width,
            });
        }
        let slot = div()
            .id("style-slot")
            .absolute()
            .opacity(opacity)
            .w(panel_width)
            .h(panel_height)
            .right(right)
            .bottom(if narrow { px(bottom) } else { px(14.) });
        Some(root.child(self.style_layer(slot, p, true, window, cx)))
    }
    pub(in crate::desktop) fn style_entry(
        &mut self,
        p: Palette,
        width: Pixels,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let entry = self
            .tabs
            .styles
            .entry
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let face = crate::controls::panel::action(
            self,
            cx,
            p,
            &entry,
            l::TITLE,
            if enabled {
                crate::ButtonKind::Quiet
            } else {
                crate::ButtonKind::Disabled
            },
            None,
        );
        face.min_h(px(pell_design::CONTROL_HEIGHT))
            .w(width)
            .min_w(width)
            .px_0()
            .child(crate::controls::panel::art::brush(if enabled {
                p.ink
            } else {
                p.disabled
            }))
            .when(enabled, |e| {
                e.track_focus(&entry).on_click(
                    cx.listener(|host, _, window, cx| host.style_action(Action::Open, window, cx)),
                )
            })
            .into_any_element()
    }
}

#[test]
fn panel_clears_the_native_overlay_and_drag_band() {
    use pell_platform::Caption;
    assert_eq!(panel_top(Caption::TrafficLights), px(14.));
    assert_eq!(panel_top(Caption::System), px(14.));
    for height in [px(32.), px(64.)] {
        let top = panel_top(Caption::Overlay {
            right: px(138.),
            height,
        });
        assert!(top >= height);
        assert!(top >= px(crate::frame::TOP + crate::frame::GROUP));
    }
}
