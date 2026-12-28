use super::*;
use pell_design::appearance::{BorderPolicy, ColorScheme, SurfaceRole};

fn track(p: Palette) -> gpui::Rgba {
    gpui::rgba(if p.theme.scheme == ColorScheme::Dark {
        0xa8caff21
    } else {
        0x35578e14
    })
}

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
        let button = self.control(target, label.clone(), kind, cx);
        pin_choice(button, self.p, label, checked)
    }

    fn columns(&self, cx: &Context<Host>) -> Stateful<Div> {
        let (label, index) = (copy::FILTER_BY, self.choices.filter_column);
        let name = |i| copy::column_name(self.grid, i).expect("sample column");
        if !self.choosing {
            let value = name(index);
            return self
                .control(
                    Target::Column,
                    format!("{label}, {value}"),
                    ButtonKind::Quiet,
                    cx,
                )
                .aria_expanded(false)
                .min_h(px(28.))
                .h(px(28.))
                .rounded(px(8.))
                .bg(track(self.p))
                .w_full()
                .justify_between()
                .px(px(8.))
                .text_size(px(12.))
                .child(div().min_w_0().truncate().child(value))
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

    fn numbers(&self, cx: &Context<Host>) -> Stateful<Div> {
        let on = self.grid.row_numbers();
        let dark = self.p.theme.scheme == ColorScheme::Dark;
        let (background, knob) = match (dark, on) {
            (false, false) => (0x7f8da5, 0xffffff),
            (false, true) => (0x315cbc, 0xffffff),
            (true, false) => (0x6d7a90, 0xf2f5fc),
            (true, true) => (0xabcaff, 0x142444),
        };
        let label = copy::structure::ROW_NUMBERS;
        self.control(Target::RowNumbers, label.into(), ButtonKind::Quiet, cx)
            .role(Role::Switch)
            .aria_toggled(toggled(on))
            .w_full()
            .h(px(32.))
            .rounded(px(7.))
            .px(px(6.))
            .justify_between()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_size(px(12.))
            .child(label)
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(34.))
                    .h(px(20.))
                    .rounded(px(10.))
                    .bg(rgb(background))
                    .child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .left(px(if on { 16. } else { 2. }))
                            .size(px(16.))
                            .rounded(px(8.))
                            .bg(rgb(knob))
                            .shadow_sm(),
                    ),
            )
    }

    fn pins_panel(&self, body: Stateful<Div>, cx: &Context<Host>) -> Stateful<Div> {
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
            .flex_none()
            .max_h(px(150.))
            .overflow_y_scroll()
            .track_scroll(self.scroll)
            .rounded(px(8.))
            .p(px(2.))
            .bg(track(self.p))
            .when(self.p.theme.borders == BorderPolicy::HighContrast, |d| {
                d.border_1().border_color(rgb(self.p.line)).p(px(1.))
            })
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
        body.child(
            div()
                .flex_none()
                .px(px(6.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(copy::PIN),
        )
        .child(choices)
        .child(
            div()
                .flex_none()
                .px(px(6.))
                .text_color(rgb(self.p.quiet))
                .child(copy::pin_note(&names, pins)),
        )
        .child(self.numbers(cx))
    }

    fn filter_input(&self, cx: &Context<Host>) -> Stateful<Div> {
        TextField::element(self.input, "table-filter", copy::CONTAINS, self.p, true, cx)
            .h(px(28.))
            .rounded(px(8.))
            .bg(track(self.p))
            .shadow(Vec::new())
            .when(self.input.read(cx).blank(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .text_size(px(12.))
                        .text_color(rgb(self.p.quiet))
                        .child(gpui::Text::new_inaccessible(copy::HINT.into())),
                )
            })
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
            Pins => (
                copy::PIN,
                144. + 24. * (self.pins.1.saturating_sub(6).div_ceil(8).min(5) as f32),
            ),
            Filter => (copy::FILTER, 116.),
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
            .track_scroll(self.panel_scroll)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .overflow_y_scroll();
        let body = match tool {
            Pins => self.pins_panel(body, cx),
            _ if self.choosing => body.child(self.columns(cx)),
            _ => body
                .child(self.columns(cx))
                .child(self.filter_input(cx))
                .child(self.filter_footer(cx)),
        };
        div().absolute().inset_0().child(base.child(body))
    }
}

// The shared button already owns hover and pressed states.
fn pin_choice(button: Stateful<Div>, p: Palette, label: String, checked: bool) -> Stateful<Div> {
    button
        .role(Role::RadioButton)
        .aria_toggled(toggled(checked))
        .min_h(px(24.))
        .h(px(24.))
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(rgb(if checked { p.accent } else { p.quiet }))
        .when(checked, |b| {
            let face = if p.theme.scheme == ColorScheme::Dark {
                0x5b6d88
            } else {
                p.selected
            };
            b.bg(rgb(face))
                .shadow_sm()
                .when(p.theme.borders == BorderPolicy::HighContrast, |b| {
                    b.border_1().border_color(rgb(p.accent))
                })
        })
        .child(label)
}

#[test]
fn pin_choices_keep_the_shared_button_hover() {
    for scheme in [ColorScheme::Light, ColorScheme::Dark] {
        let p = Palette::for_scheme(scheme);
        for checked in [true, false] {
            let button = div().id("pin-test").hover(|s| s.bg(rgb(p.selected)));
            let _choice = pin_choice(button, p, "2".into(), checked);
        }
    }
}
