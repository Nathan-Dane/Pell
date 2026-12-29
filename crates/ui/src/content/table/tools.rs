//! Native controls for a table. The host owns focus, draft and dispatch.
mod panel;

use crate::{
    ButtonKind, Host, Palette, button,
    field::TextField,
    icon::{self, Hint, Icon, IconSize},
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
    surface::table::{GridState, TableError, TablePane},
    tool::Tool,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Tool(TableTool),
    Command(Tool),
    Structure,
    Column,
    Option(usize),
    Pin(usize),
    RowNumbers,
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
    pub layer: surfaces::Layer,
    pub passive: bool,
    pub grid: &'a GridState<'a, &'a mut TablePane>,
    pub files: FileAvailability,
    pub history: &'a [Control; 2],
    pub top: f32,
    pub left: f32,
    pub scroll: &'a gpui::ScrollHandle,
    pub panel_scroll: &'a gpui::ScrollHandle,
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
    pub fn in_frame(
        width: f32,
        height: f32,
        lower: pell_design::placement::LowerLayout,
    ) -> Option<Self> {
        // A non-stacked file notice can leave less than the usual bar width.
        let reserved = (width - lower.tools?.width - 2. * pell_design::placement::EDGE).max(0.);
        let mut layout = tools::layout(width, height, reserved, crate::BUTTON_GAP, [0.; 2])?;
        layout.place_in_frame(lower, height);
        layout.usable.right = width;
        Some(Self {
            layout,
            labels: Default::default(),
        })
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
    let structure = Item {
        target: Target::Structure,
        name: copy::structure::TITLE.into(),
        icon: Icon::RowsAndColumns,
        active: false,
        enabled: grid.index().columns() > 0,
    };
    Ok(tools
        .into_iter()
        // All actions retains Sort and opens the column menu.
        .filter(|item| item.target != Target::Tool(Sort))
        .chain([structure])
        .chain(history)
        .chain(files)
        .collect())
}

impl Item {
    fn face(
        &self,
        p: Palette,
        i: usize,
        passive: bool,
        expanded: bool,
        control: impl FnOnce(ButtonKind) -> Stateful<Div>,
    ) -> Stateful<Div> {
        let kind = if !self.enabled {
            ButtonKind::Disabled
        } else if self.active || expanded {
            ButtonKind::Selected
        } else {
            ButtonKind::Quiet
        };
        let ink = match kind {
            ButtonKind::Disabled => p.disabled,
            ButtonKind::Selected => p.accent,
            _ => p.ink,
        };
        let face = if passive {
            // The shared button installs focus and pointer handlers even without a click listener.
            surfaces::paint_control(
                div()
                    .id(("table-paint", i))
                    .flex()
                    .items_center()
                    .justify_center(),
                p.theme.control(kind),
            )
        } else {
            control(kind)
        };
        face.child(icon::weighted_icon(
            self.icon,
            IconSize::Small,
            p.theme.icon_weight(),
            ink,
        ))
    }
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

    fn tool(&self, item: &Item, i: usize, cx: &Context<Host>) -> Stateful<Div> {
        let target = item.target;
        let expanded = !self.passive && self.open.is_some_and(|tool| target == Target::Tool(tool));
        item.face(self.p, i, self.passive, expanded, |kind| {
            self.control(target, item.name.clone(), kind, cx)
                .when(
                    matches!(target, Target::Tool(Header | Total | Compact)),
                    |el| el.aria_toggled(toggled(item.active)),
                )
                .when(matches!(target, Target::Tool(Pins | Filter)), |el| {
                    el.aria_expanded(expanded)
                })
                .when(self.tooltips, |el| {
                    let (p, name) = (self.p, SharedString::from(item.name.clone()));
                    el.tooltip(move |_, cx| cx.new(|_| Hint(p, name.clone())).into())
                })
        })
    }

    pub fn render(&self, placement: Placement, window: &Window, cx: &Context<Host>) -> Div {
        let Placement { layout, labels } = placement;
        let Ok(items) = items(self.grid, self.pins.0, self.history, self.files) else {
            return div();
        };
        // GPUI retains pending presses by element ID. The filter entity lives
        // for exactly one index, so a held Undo cannot cross a rebuild.
        let bar_id = ("table-tools", self.input.entity_id());
        let mut bar = place(self.layer.island(self.p).id(bar_id), layout.bar)
            .when(!self.passive, |bar| {
                shield(bar).role(Role::Group).aria_label(copy::GROUP)
            })
            .when(self.passive, |bar| {
                bar.a11y_synthetic_children(|builder| builder.parent_node().set_hidden())
            })
            .flex_nowrap()
            .p_0()
            .gap_0();
        let mut layer = div().absolute().inset_0();
        for (i, (item, b)) in items.iter().zip(layout.targets).enumerate() {
            let tool = self
                .tool(item, i, cx)
                .w(px(b.right - b.left))
                .h(px(pell_design::CONTROL_HEIGHT))
                .absolute()
                .left(px(b.left - layout.bar.left))
                .top(px(b.top - layout.bar.top));
            bar = bar.child(tool);
            if self.passive {
                continue;
            }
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
            let face = shield(place(
                self.layer.island(self.p).id("table-status"),
                status.bounds,
            ))
            .role(Role::Status)
            .overflow_hidden()
            .flex_nowrap()
            .text_size(px(STATUS_SIZE))
            .font_weight(gpui::FontWeight::NORMAL)
            .text_color(rgb(self.layer.detail(self.p)))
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
    fn covered_toolbar_paints_the_same_buttons_without_mounting_controls() {
        let p = Palette::new(Default::default());
        for (enabled, active, expected) in [
            (true, false, ButtonKind::Quiet),
            (true, true, ButtonKind::Selected),
            (false, false, ButtonKind::Disabled),
        ] {
            let item = Item {
                target: Target::Tool(Header),
                name: Tool::HeaderRow.label().into(),
                icon: Tool::HeaderRow.icon(),
                enabled,
                active,
            };
            let mut mounted = Vec::new();
            for passive in [false, true, false] {
                let mut face = item.face(p, 0, passive, false, |kind| {
                    mounted.push(kind);
                    surfaces::paint_control(div().id("live"), p.theme.control(kind))
                });
                let mut normal = surfaces::paint_control(div(), p.theme.control(expected));
                assert_eq!(face.style().background, normal.style().background);
            }
            assert_eq!(mounted, [expected, expected]);
        }
    }

    #[test]
    fn narrow_desktop_uses_frame_status_as_the_file_panel_opens_and_closes() {
        use pell_design::placement::{self, LowerInput, SelectionKind, StatusInput, StatusSide};
        let width = 430.;
        for sheet_open in [false, true, false] {
            let lower = placement::lower(LowerInput {
                client_width: width,
                left_inset: 0.,
                right_inset: 0.,
                tools_width: bar_width(width),
                tools_height: placement::GROUP,
                status: Some(StatusInput {
                    side: StatusSide::Right,
                    document_width: 220.,
                    selection_width: None,
                    selection_kind: Some(SelectionKind::Text),
                }),
                sheet_open,
            });
            let status = lower.status.expect("shared status");
            assert_eq!(status.stacked, !sheet_open);
            let placement = Placement::in_frame(width, 390., lower).expect("toolbar");
            assert!(placement.layout.status.is_none());
            assert_eq!(placement.layout.usable.right, width);
            assert_eq!(placement.layout.usable.bottom, 390. - lower.clearance);
            if sheet_open {
                assert!(placement.layout.bar.right <= status.shell.left);
            } else {
                assert!(placement.layout.bar.top >= 390. - status.shell.bottom);
            }
            assert_eq!(placement.layout.bar.left, lower.tools.expect("tools").left);
        }
    }

    #[test]
    fn status_reserves_whole_labels_and_omits_an_absent_location() {
        let mut grid = gallery_table::small();
        let place = |grid: &GridState<'_>, width| {
            Placement::measured(copy::status(grid), width, 390., |_| 71.2).expect("toolbar")
        };
        assert!(place(&grid, 1080.).layout.status.is_none());
        grid.set_selected(Some((0, 0)));
        assert!(place(&grid, 430.).layout.status.is_none());
        for width in [630., 631., 754., 756., 757., 1080.] {
            let placement = place(&grid, width);
            let status = placement.layout.status.expect("visible position");
            assert_eq!(
                placement.labels,
                [("Row 0 · Col 1".into(), 72.), ("11 × 3".into(), 72.)]
            );
            assert_eq!(status.show_details, width >= 757.);
            let count = if status.show_details { 2. } else { 1. };
            assert_eq!(
                status.bounds.right - status.bounds.left,
                6. + count * (72. + 12.) + (count - 1.) * 2.
            );
        }
    }
}
