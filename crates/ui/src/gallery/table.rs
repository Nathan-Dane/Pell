//! Retain the synthetic pane across frames. No document or file actions.
use super::{Chrome, Host, Palette, application, controls_scroll_insets, is_controls_caption_gap};
use crate::content::table::Renderer;
use gpui::{Context, Div, KeyDownEvent, ScrollEvent, Stateful, Window, prelude::*, px};
use pell_views::{presentation::gallery_table, surface::table::GridState};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct TablePreset {
    pub large: bool,
    pub header: bool,
    pub pin: bool,
    pub compact: bool,
}

pub(crate) struct Scene {
    grid: GridState<'static>,
    renderer: Renderer,
}

impl Scene {
    pub(crate) fn new(preset: TablePreset) -> Self {
        let mut grid = if preset.large {
            gallery_table::large()
        } else {
            gallery_table::small()
        };
        grid.set_header(preset.header);
        grid.set_requested_pins(usize::from(preset.pin));
        grid.set_compact(preset.compact);
        Self {
            grid,
            renderer: Renderer::default(),
        }
    }
}

impl Host {
    pub(crate) fn gallery_table(
        &mut self,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let size = window.viewport_size();
        let caption = self.caption;
        let chrome = Chrome::layout(caption, size.width);
        let (top, _) = controls_scroll_insets(caption, chrome);
        let scene = self.table.as_mut().expect("table scene");
        let key = scene.grid.surface_key();
        let height = (size.height - top).as_f32().max(0.);
        let table = scene
            .renderer
            .render(&mut scene.grid, size.width.as_f32(), height, p, window);
        application("table-gallery", p)
            .track_focus(&self.focus)
            .pt(top)
            .child(table)
            .on_scroll(cx.listener(move |host, event: &ScrollEvent, _, cx| {
                if event.position.y < top
                    && !is_controls_caption_gap(caption, chrome, size.width, top, event.position)
                {
                    return;
                }
                let Some(scene) = &mut host.table else { return };
                let delta = event.delta.pixel_delta(px(scene.renderer.row_height()));
                let (x, y) = if event.modifiers.shift && delta.x == px(0.) {
                    (-delta.y.as_f32(), 0.)
                } else {
                    (-delta.x.as_f32(), -delta.y.as_f32())
                };
                if scene.renderer.scroll(&mut scene.grid, key, x, y) {
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _, cx| {
                let Some(scene) = &mut host.table else { return };
                let keypress = &event.keystroke;
                if keypress.modifiers != Default::default() {
                    return;
                }
                let row = scene.renderer.row_height();
                let page = (height - row).max(row);
                let (x, y) = match keypress.key.as_str() {
                    "left" => (-row, 0.),
                    "right" => (row, 0.),
                    "up" => (0., -row),
                    "down" => (0., row),
                    "pageup" => (0., -page),
                    "pagedown" => (0., page),
                    _ => return,
                };
                if scene.renderer.scroll(&mut scene.grid, key, x, y) {
                    cx.notify();
                }
                cx.stop_propagation();
            }))
    }
}
