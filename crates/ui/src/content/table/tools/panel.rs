use super::*;
use crate::field::search::{Fit, Search};
use pell_design::appearance::SurfaceRole;

pub(crate) const DIRECTIONS: [Option<Direction>; 3] = [
    None,
    Some(Direction::Ascending),
    Some(Direction::Descending),
];

impl<F: Dispatch> Toolbar<'_, F> {
    fn radio(
        &self,
        target: Target,
        label: String,
        checked: bool,
        cx: &Context<Host>,
    ) -> Stateful<Div> {
        let kind = if checked {
            ButtonKind::Selected
        } else {
            ButtonKind::Quiet
        };
        self.control(target, label.clone(), kind, cx)
            .role(Role::RadioButton)
            .aria_toggled(toggled(checked))
            .min_h(px(28.))
            .h(px(28.))
            .text_size(px(12.))
            .child(label)
    }

    fn columns(&self, tool: TableTool, cx: &Context<Host>) -> Stateful<Div> {
        let (label, index) = if tool == Sort {
            (copy::SORT_BY, self.choices.sort_column)
        } else {
            (copy::FILTER_BY, self.choices.filter_column)
        };
        let name = |i| copy::column_name(self.grid, i).expect("sample column");
        if !self.choosing {
            let value = name(index);
            return self
                .control(
                    Target::Column,
                    format!("{label}, {value}"),
                    ButtonKind::Normal,
                    cx,
                )
                .aria_expanded(false)
                .w_full()
                .justify_between()
                .px(px(8.))
                .text_size(px(12.))
                .child(value)
                .child(icon::text_icon(Icon::ChevronDown, IconSize::Medium));
        }
        let list = div()
            .id("table-columns")
            .role(Role::ListBox)
            .aria_label(label)
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(self.scroll)
            .w_full();
        list.children((0..self.grid.index().columns()).map(|i| {
            let value = name(i);
            let kind = if i == index {
                ButtonKind::Selected
            } else {
                ButtonKind::Quiet
            };
            self.control(Target::Option(i), value.clone(), kind, cx)
                .role(Role::ListBoxOption)
                .aria_selected(i == index)
                .min_h(px(28.))
                .h(px(28.))
                .text_size(px(12.))
                .w_full()
                .child(value)
        }))
    }

    fn pins_panel(&self, cx: &Context<Host>) -> Div {
        let (pins, max) = self.pins;
        let names = (0..pins.min(3))
            .map(|i| copy::column_name(self.grid, i).expect("pinned sample column"))
            .collect::<Vec<_>>();
        let choices = div()
            .id("pin-count")
            .role(Role::RadioGroup)
            .aria_label(copy::COLUMNS)
            .flex()
            .flex_wrap()
            .gap(px(2.))
            .w_full()
            .children((0..=max).map(|i| {
                let title = if i == 0 {
                    copy::NONE.into()
                } else {
                    i.to_string()
                };
                self.radio(Target::Pin(i), title, i == pins, cx)
                    .aria_label(copy::first(i))
                    .min_w(px(if i == 0 { 48. } else { 30. }))
                    .flex_grow(1.)
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(copy::PIN),
            )
            .child(choices)
            .child(
                div()
                    .text_color(rgb(self.p.quiet))
                    .child(copy::pin_note(&names, pins)),
            )
    }

    fn filter_footer(&self, cx: &Context<Host>) -> Div {
        let header = usize::from(self.grid.header());
        let filtered = self.grid.order().is_some_and(|o| o.filter.is_some());
        let found = copy::found(
            self.grid.display_rows().saturating_sub(header),
            self.grid.index().records().saturating_sub(header),
            filtered,
        );
        let kind = if self.choices.contains.is_empty() {
            ButtonKind::Disabled
        } else {
            ButtonKind::Quiet
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .text_color(rgb(self.p.quiet))
            .child(found)
            .child(
                self.control(Target::Clear, copy::CLEAR.into(), kind, cx)
                    .px(px(9.))
                    .child(copy::CLEAR),
            )
    }

    pub(super) fn panel(
        &self,
        layout: &Layout,
        i: usize,
        tool: TableTool,
        cx: &Context<Host>,
    ) -> Div {
        let (label, height) = match tool {
            Pins => (copy::PIN, 112. + if self.pins.1 > 6 { 30. } else { 0. }),
            Sort => (copy::SORT, 82.),
            Filter => (copy::FILTER, 92. + Fit::standard().height()),
            _ => return div(),
        };
        let height = if self.choosing {
            16. + 28. * self.grid.index().columns() as f32
        } else {
            height
        };
        let Some(bounds) = layout.popover(i, height) else {
            return div();
        };
        let dispatch = self.dispatch;
        let target = layout.targets[i];
        let top = self.top;
        let left = self.left;
        let face = surfaces::paint(div(), surfaces::recipe(self.p, SurfaceRole::Popup));
        let base = shield(place(face.id("table-popup"), bounds))
            .role(Role::Dialog)
            .aria_label(label)
            .p(px(8.))
            .text_size(px(12.))
            .line_height(px(16.))
            .on_mouse_down_out(cx.listener(
                move |host, event: &gpui::MouseDownEvent, window, cx| {
                    let x = event.position.x.as_f32() - left;
                    let y = event.position.y.as_f32() - top;
                    if !(target.left..target.right).contains(&x)
                        || !(target.top..target.bottom).contains(&y)
                    {
                        dispatch(host, Event::Dismiss, window, cx);
                    }
                },
            ));
        let body = div()
            .id("table-panel-body")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .overflow_y_scroll();
        let body = match tool {
            Pins => body.child(self.pins_panel(cx)),
            _ if self.choosing => body.child(self.columns(tool, cx)),
            Sort => body.child(self.columns(tool, cx)).child(
                div()
                    .id("table-orders")
                    .role(Role::RadioGroup)
                    .aria_label(copy::ORDER)
                    .flex()
                    .gap(px(2.))
                    .children(copy::ORDERS.into_iter().enumerate().map(|(i, name)| {
                        self.radio(
                            Target::Order(i),
                            name.into(),
                            self.choices.direction == DIRECTIONS[i],
                            cx,
                        )
                        .flex_grow(1.)
                    })),
            ),
            _ => body
                .child(self.columns(tool, cx))
                .child(
                    Search {
                        id: "table-filter",
                        label: copy::CONTAINS,
                        hint: copy::HINT,
                        fit: Fit::standard(),
                    }
                    .face(self.input, true, self.p, cx),
                )
                .child(self.filter_footer(cx)),
        };
        div().absolute().inset_0().child(base.child(body))
    }
}
