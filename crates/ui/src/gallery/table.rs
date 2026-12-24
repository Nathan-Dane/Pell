//! Retain the synthetic pane across frames. No document or file actions.
use super::{Chrome, Host, Palette, application, controls_scroll_insets, is_controls_caption_gap};
use crate::content::table::Renderer;
use gpui::{
    Context, Div, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, ScrollEvent, Stateful,
    Window, prelude::*, px,
};
use pell_design::table::Movement;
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
        grid.set_selected(grid.file_record(0).map(|record| (record, 0)));
        Self {
            grid,
            renderer: Renderer::default(),
        }
    }
}

fn movement(key: &Keystroke, focused: bool) -> Option<Movement> {
    if !focused || key.modifiers.alt {
        return None;
    }
    let far = key.modifiers.platform || key.modifiers.control;
    Some(match (key.key.as_str(), far) {
        ("left", false) => Movement::Left,
        ("right", false) => Movement::Right,
        ("up", false) => Movement::Up,
        ("down", false) => Movement::Down,
        ("left", true) | ("home", false) => Movement::FirstColumn,
        ("right", true) | ("end", false) => Movement::LastColumn,
        ("up", true) => Movement::FirstRow,
        ("down", true) => Movement::LastRow,
        ("home", true) => Movement::FirstCell,
        ("end", true) => Movement::LastCell,
        ("pageup", _) => Movement::PageUp,
        ("pagedown", _) => Movement::PageDown,
        _ => return None,
    })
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
            .render(
                &mut scene.grid,
                size.width.as_f32(),
                height,
                self.focus.is_focused(window),
                p,
                window,
            )
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |host, event: &MouseDownEvent, window, cx| {
                    let Some(scene) = &mut host.table else { return };
                    if scene.renderer.pick(
                        &mut scene.grid,
                        key,
                        event.position.x.as_f32(),
                        (event.position.y - top).as_f32(),
                    ) {
                        window.focus(&host.focus, cx);
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            )
            .on_key_down(cx.listener(move |host, event: &KeyDownEvent, window, cx| {
                let Some(direction) = movement(&event.keystroke, host.focus.is_focused(window))
                else {
                    return;
                };
                let Some(scene) = &mut host.table else { return };
                if scene.renderer.navigate(&mut scene.grid, key, direction) {
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        application("table-gallery", p)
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_starts_at_the_first_cell_and_only_grid_keys_move_it() {
        let scene = Scene::new(TablePreset::default());
        assert_eq!(scene.grid.selected, Some((0, 0)));
        for (name, plain, far) in [
            ("left", Movement::Left, Movement::FirstColumn),
            ("right", Movement::Right, Movement::LastColumn),
            ("up", Movement::Up, Movement::FirstRow),
            ("down", Movement::Down, Movement::LastRow),
            ("home", Movement::FirstColumn, Movement::FirstCell),
            ("end", Movement::LastColumn, Movement::LastCell),
            ("pageup", Movement::PageUp, Movement::PageUp),
            ("pagedown", Movement::PageDown, Movement::PageDown),
        ] {
            let mut key = Keystroke::parse(name).expect("navigation key");
            assert_eq!(movement(&key, true), Some(plain));
            assert_eq!(movement(&key, false), None);
            key.modifiers.control = true;
            assert_eq!(movement(&key, true), Some(far));
            key.modifiers.control = false;
            key.modifiers.platform = true;
            assert_eq!(movement(&key, true), Some(far));
            assert_eq!(movement(&key, false), None);
            key.modifiers.platform = false;
            key.modifiers.alt = true;
            assert_eq!(movement(&key, true), None);
        }
    }
}
