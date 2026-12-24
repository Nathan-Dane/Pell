//! Native controls for a table. The host owns focus, draft and dispatch.
mod panel;
pub(crate) use panel::DIRECTIONS;

use crate::{
    ButtonKind, Host, Palette, button,
    field::TextField,
    icon::{self, Hint, Icon, IconSize},
    island,
    modal::filename::measure_at,
    surfaces,
};
use TableTool::*;
use gpui::{
    Context, Div, Entity, FocusHandle, Role, SharedString, Stateful, Toggled, Window, div,
    prelude::*, px, rgb,
};
use pell_design::table::{
    Bounds,
    tools::{self, Layout},
};
use pell_views::{
    presentation::{
        Control,
        table_tools::{self as copy, Choices, TableTool},
    },
    surface::table::{Direction, GridState, TableError, TablePane},
    tool::Tool,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Tool(TableTool),
    Command(Tool),
    Column,
    Option(usize),
    Pin(usize),
    Order(usize),
    Input,
    Clear,
}

#[derive(Clone, Copy)]
pub(crate) enum Event {
    Activate(Target),
    Dismiss,
}

pub(crate) trait Dispatch:
    Fn(&mut Host, Event, &mut Window, &mut Context<Host>) + Copy + 'static
{
}
impl<F: Fn(&mut Host, Event, &mut Window, &mut Context<Host>) + Copy + 'static> Dispatch for F {}

pub(crate) struct Toolbar<'a, F> {
    pub grid: &'a GridState<'a, &'a mut TablePane>,
    pub files: FileAvailability,
    pub history: &'a [Control; 2],
    pub top: f32,
    pub left: f32,
    pub scroll: &'a gpui::ScrollHandle,
    pub choices: &'a Choices,
    pub pins: (usize, usize),
    pub open: Option<TableTool>,
    pub choosing: bool,
    /// The button whose hint keyboard focus shows.
    pub hint: Option<Target>,
    pub tooltips: bool,
    pub input: &'a Entity<TextField>,
    pub focus: &'a [(Target, FocusHandle)],
    pub keyboard: bool,
    pub p: Palette,
    pub dispatch: F,
}

const STATUS_SIZE: f32 = 12.;

pub(crate) struct Placement {
    pub layout: Layout,
    labels: [(String, f32); 2],
}

pub(crate) fn bar_width(width: f32) -> f32 {
    tools::layout(width, 100., 0., crate::BUTTON_GAP, [0.; 2])
        .map_or(0., |layout| layout.bar.right - layout.bar.left)
}

impl Placement {
    // Desktop measures its disclosure and feedback in the common status
    // lane. Move all targets with the bar and keep popovers pane-local.
    pub(super) fn desktop(&mut self, lower: pell_design::placement::LowerLayout, height: f32) {
        self.layout.status = None;
        self.layout.usable.bottom = (height - lower.clearance).max(0.);
        if let Some(slot) = lower.tools {
            let dx = slot.left - self.layout.bar.left;
            for b in self
                .layout
                .targets
                .iter_mut()
                .chain([&mut self.layout.bar, &mut self.layout.divider])
            {
                b.left += dx;
                b.right += dx;
            }
        }
    }

    pub fn new(
        grid: &GridState<'_, impl std::ops::Deref<Target = TablePane>>,
        width: f32,
        height: f32,
        window: &Window,
    ) -> Option<Self> {
        Self::measured(copy::status(grid), width, height, |text| {
            measure_at(window, text, STATUS_SIZE, false)
        })
    }

    fn measured(
        status: copy::Status,
        width: f32,
        height: f32,
        measure: impl Fn(&str) -> f32,
    ) -> Option<Self> {
        let labels = [status.location.unwrap_or_default(), status.size].map(|text| {
            // GPUI snaps the label edges independently. Reserve whole points
            // before Design adds the island inset and each label's padding.
            let width = measure(&text).ceil();
            (text, width)
        });
        let mut layout = tools::layout(
            width,
            height,
            0.,
            crate::BUTTON_GAP,
            labels.each_ref().map(|(_, w)| *w),
        )?;
        if labels[0].0.is_empty() {
            layout.status = None;
        }
        Some(Self { layout, labels })
    }
}

fn place<E: Styled>(element: E, b: Bounds) -> E {
    element
        .absolute()
        .left(px(b.left))
        .top(px(b.top))
        .w(px(b.right - b.left))
        .h(px(b.bottom - b.top))
}

fn shield(element: Stateful<Div>) -> Stateful<Div> {
    element
        .occlude()
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
}

#[derive(Clone, Copy)]
pub(crate) struct FileAvailability {
    pub save: bool,
    pub save_as: bool,
}

pub(crate) struct Item {
    pub target: Target,
    name: String,
    icon: Icon,
    active: bool,
    pub enabled: bool,
}

/// In layout order, with file availability supplied by the host.
pub(crate) fn items(
    grid: &GridState<'_, impl std::ops::Deref<Target = TablePane>>,
    pins: usize,
    history: &[Control; 2],
    files: FileAvailability,
) -> Result<Vec<Item>, TableError> {
    let shared = |tool: Tool, enabled| Item {
        target: Target::Command(tool),
        name: tool.label().into(),
        icon: tool.icon(),
        active: false,
        enabled,
    };
    let tools = copy::read_only(grid, pins)?.map(|button| Item {
        target: Target::Tool(button.tool),
        name: button.name,
        icon: button.icon,
        active: button.active,
        enabled: button.enabled,
    });
    let history = history
        .each_ref()
        .map(|c| shared(c.tool.expect("history tool"), c.activation.is_some()));
    let files = [
        shared(Tool::Save, files.save),
        shared(Tool::SaveAs, files.save_as),
    ];
    Ok(tools.into_iter().chain(history).chain(files).collect())
}

impl<F: Dispatch> Toolbar<'_, F> {
    fn control(
        &self,
        target: Target,
        name: String,
        kind: ButtonKind,
        cx: &Context<Host>,
    ) -> Stateful<Div> {
        let dispatch = self.dispatch;
        let id = self
            .focus
            .iter()
            .position(|(key, _)| *key == target)
            .expect("mounted table control");
        let el = button(self.keyboard, cx, self.p, ("table-control", id), "", kind)
            .aria_label(name)
            .px_0()
            .min_w_0()
            .flex_none();
        if kind == ButtonKind::Disabled {
            return el;
        }
        el.track_focus(&self.focus[id].1)
            .on_click(cx.listener(move |host, _, window, cx| {
                dispatch(host, Event::Activate(target), window, cx)
            }))
    }

    fn tool(&self, item: &Item, width: f32, cx: &Context<Host>) -> Stateful<Div> {
        let target = item.target;
        let expanded = self.open.is_some_and(|tool| target == Target::Tool(tool));
        let kind = if !item.enabled {
            ButtonKind::Disabled
        } else if item.active || expanded {
            ButtonKind::Selected
        } else {
            ButtonKind::Quiet
        };
        let ink = match kind {
            ButtonKind::Disabled => self.p.disabled,
            ButtonKind::Selected => self.p.accent,
            _ => self.p.ink,
        };
        self.control(target, item.name.clone(), kind, cx)
            .w(px(width))
            .h(px(pell_design::CONTROL_HEIGHT))
            .when(matches!(target, Target::Tool(Header | Compact)), |el| {
                el.aria_toggled(toggled(item.active))
            })
            .when(matches!(target, Target::Tool(Pins | Sort | Filter)), |el| {
                el.aria_expanded(expanded)
            })
            .when(self.tooltips, |el| {
                let (p, name) = (self.p, SharedString::from(item.name.clone()));
                el.tooltip(move |_, cx| cx.new(|_| Hint(p, name.clone())).into())
            })
            .child(icon::icon(item.icon, IconSize::Medium, ink))
    }

    pub fn render(&self, placement: Placement, window: &Window, cx: &Context<Host>) -> Div {
        let Placement { layout, labels } = placement;
        let Ok(items) = items(self.grid, self.pins.0, self.history, self.files) else {
            return div();
        };
        // GPUI retains pending presses by element ID. The filter entity lives
        // for exactly one index, so a held Undo cannot cross a rebuild.
        let bar_id = ("table-tools", self.input.entity_id());
        let mut bar = shield(place(island(self.p).id(bar_id), layout.bar))
            .role(Role::Group)
            .aria_label(copy::GROUP)
            .flex_nowrap()
            .p_0()
            .gap_0();
        let mut layer = div().absolute().inset_0();
        for (i, (item, b)) in items.iter().zip(layout.targets).enumerate() {
            let tool = self
                .tool(item, b.right - b.left, cx)
                .absolute()
                .left(px(b.left - layout.bar.left))
                .top(px(b.top - layout.bar.top));
            bar = bar.child(tool);
            if let Some(tool) = self.open
                && item.target == Target::Tool(tool)
            {
                layer = layer.child(self.panel(&layout, i, tool, cx));
            } else if self.hint == Some(item.target) {
                let width =
                    measure_at(window, &item.name, pell_design::LABEL_SIZE, false).ceil() + 18.;
                if let Some(b) = layout.tip(i, width, 30.) {
                    layer = layer.child(
                        place(icon::hint_face(self.p, [item.name.clone()]), b).overflow_hidden(),
                    );
                }
            }
        }
        let d = layout.divider;
        bar = bar.child(
            div()
                .absolute()
                .left(px(d.left - layout.bar.left))
                .top(px(d.top - layout.bar.top))
                .w(px(d.right - d.left))
                .h(px(d.bottom - d.top))
                .bg(rgb(self.p.ink))
                .opacity(0.17),
        );
        layer = layer.child(bar);
        if let Some(status) = layout.status {
            let count = if status.show_details { labels.len() } else { 1 };
            let face = shield(place(island(self.p).id("table-status"), status.bounds))
                .role(Role::Status)
                .overflow_hidden()
                .flex_nowrap()
                .text_size(px(STATUS_SIZE))
                .font_weight(gpui::FontWeight::NORMAL)
                .text_color(rgb(self.p.quiet))
                .children(labels.into_iter().take(count).map(|(text, width)| {
                    div()
                        .flex_none()
                        .px(px(tools::LABEL_PADDING))
                        .whitespace_nowrap()
                        .child(div().w(px(width)).child(text))
                }));
            layer = layer.child(face);
        }
        layer
    }
}

fn toggled(value: bool) -> Toggled {
    if value { Toggled::True } else { Toggled::False }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::presentation::gallery_table;

    #[test]
    fn status_reserves_whole_labels_and_omits_an_absent_location() {
        let mut grid = gallery_table::small();
        let place = |grid: &GridState<'_>, width| {
            Placement::measured(copy::status(grid), width, 390., |_| 71.2).expect("toolbar")
        };
        assert!(place(&grid, 1080.).layout.status.is_none());
        grid.set_selected(Some((0, 0)));
        assert!(place(&grid, 430.).layout.status.is_none());
        for width in [630., 631., 759., 760., 1080.] {
            let placement = place(&grid, width);
            let status = placement.layout.status.expect("visible position");
            assert_eq!(
                placement.labels,
                [("Row 1 · Col 1".into(), 72.), ("11 × 3".into(), 72.)]
            );
            assert_eq!(status.show_details, width >= 759.);
            let count = if status.show_details { 2. } else { 1. };
            assert_eq!(
                status.bounds.right - status.bounds.left,
                8. + count * (72. + 12.) + (count - 1.) * 2.
            );
        }
    }
}
