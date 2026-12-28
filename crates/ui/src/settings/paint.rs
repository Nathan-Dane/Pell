use super::*;
use gpui::{FontWeight, Toggled};
use pell_design::appearance::{BorderPolicy, SurfaceRole};

struct Frame<'a> {
    ui: &'a SettingsPanel,
    view: Presentation<'a>,
    fit: Layout,
    p: Palette,
}

fn line() -> Div {
    div().flex().items_center().gap(px(6.)).min_w_0()
}
fn toggle(active: bool) -> Toggled {
    if active {
        Toggled::True
    } else {
        Toggled::False
    }
}
fn item(row: &Row, target: Target) -> bool {
    matches!(target,Target::Choice(id,_)|Target::Control(id)|Target::Reset(id) if id==row.id)
}
mod menu;
mod rows;
pub(super) use menu::{RetiredList, jump, trigger};
fn progress(start: Instant, ms: f32, w: &Window) -> f32 {
    let t = (start.elapsed().as_secs_f32() * 1000. / ms).min(1.);
    if t < 1. {
        w.request_animation_frame()
    }
    1. - (1. - t).powi(3)
}

impl Frame<'_> {
    fn edge(&self) -> u32 {
        if self.p.theme.borders == BorderPolicy::HighContrast {
            self.p.ink
        } else {
            self.p.line
        }
    }
    fn button(&self, t: Target, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let h = self.ui.handle(t, cx);
        let id = self
            .ui
            .handles
            .borrow()
            .iter()
            .position(|(target, _)| *target == t)
            .expect("button has a stable focus slot");
        let p = self.p;
        let base = line()
            .id(("settings-button", id))
            .justify_center()
            .rounded(px(7.))
            .min_h(px(30.))
            .border_2()
            .border_color(gpui::transparent_black());
        let Some(offer) = self.view.offer(t) else {
            return base;
        };
        let label = self
            .view
            .label(t)
            .expect("offered control has a label")
            .to_owned();
        let press = offer.clone();
        let trigger = trigger(&self.view, t);
        base.track_focus(&h)
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .when(
                self.ui.cue && self.view.focus == t && !self.ui.on_reload,
                |b| b.border_color(rgb(p.focus)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _, w, cx| {
                    w.prevent_default();
                    ui.cue = false;
                    if trigger {
                        ui.send(&press, Input::Activate, w, cx);
                        ui.drag_menu = ui.panel.present().popup == Some(t);
                    } else {
                        ui.press = Some(press.clone());
                    }
                }),
            )
            .on_click(cx.listener(move |ui, e: &gpui::ClickEvent, w, cx| {
                cx.stop_propagation();
                let original = if matches!(e, gpui::ClickEvent::Mouse(_)) {
                    ui.press.take().filter(|o| o.target() == t)
                } else {
                    Some(offer.clone())
                };
                if let Some(o) = original {
                    ui.send(&o, Input::Activate, w, cx)
                }
            }))
    }
    fn icon(&self, t: Target, i: Icon, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        self.button(t, cx)
            .w(px(30.))
            .flex_none()
            .hover(|b| b.bg(rgb(self.p.hover)))
            .child(icon::lead(i, self.p.quiet))
    }
    fn header(&self, cx: &Context<SettingsPanel>) -> Div {
        let v = &self.view;
        let slim = v.narrow;
        let mut bar = line().flex_none().h(px(62.)).px(px(self.fit.pad - 6.));
        if slim && !self.ui.finder {
            bar = bar
                .child(self.dropdown(
                    Target::Selector,
                    v.title,
                    (self.fit.width - 112.).clamp(60., 210.),
                    cx,
                ))
                .child(div().flex_1())
                .child(self.icon(Target::Search, Icon::Search, cx));
        } else {
            if slim {
                bar = bar.child(self.dropdown(Target::Selector, "", 36., cx));
            } else {
                bar = bar.child(
                    div()
                        .flex_1()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(17.))
                        .child(v.title),
                );
            }
            let field = &self.ui.search;
            let input = if v.popup.is_none() {
                let offer = v.offer(Target::Search).expect("search in active panel");
                TextField::element(
                    field,
                    "settings-search",
                    labels::SEARCH,
                    self.p,
                    self.ui.cue,
                    cx,
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ui, _, w, cx| {
                        ui.cue = false;
                        ui.send(&offer, Input::Focus, w, cx)
                    }),
                )
                .into_any_element()
            } else {
                TextField::paint_only(field, self.p, cx).into_any_element()
            };
            let blank = field.read(cx).blank();
            bar = bar.child(
                div()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .when(!slim, |b| b.max_w(px(210.)))
                    .child(input)
                    .when(blank, |b| {
                        b.child(
                            div()
                                .absolute()
                                .left(px(10.))
                                .top(px(7.))
                                .text_size(px(12.))
                                .text_color(rgb(self.p.quiet))
                                .child(gpui::Text::new_inaccessible(labels::SEARCH.into())),
                        )
                    }),
            );
            if !v.query.is_empty() {
                bar = bar.child(self.icon(Target::Clear, Icon::Close, cx))
            }
        }
        bar.child(self.icon(Target::Close, Icon::Close, cx))
    }

    fn rail(&self, w: &Window, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let mut rail = div()
            .id("settings-rail")
            .track_scroll(&self.ui.rail_scroll)
            .flex()
            .flex_col()
            .flex_none()
            .overflow_y_scroll()
            .w(px(self.fit.rail))
            .h_full()
            .bg(rgb(self.p.paper))
            .p(px(12.))
            .gap(px(5.))
            .child(
                div()
                    .flex_none()
                    .px(px(10.))
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(labels::SETTINGS),
            );
        for (i, n) in self.view.navigation.iter().enumerate() {
            if self.ui.focus_due && self.view.focus == Target::Page(n.destination) {
                self.ui.rail_scroll.scroll_to_item(i + 1)
            }
            let active = self.view.selected == n.destination && self.view.query.trim().is_empty();
            rail = rail.child(
                self.button(Target::Page(n.destination), cx)
                    .flex_none()
                    .justify_between()
                    .px(px(10.))
                    .h(px(36.))
                    .aria_selected(active)
                    .when(active, |b| {
                        let shift = self
                            .ui
                            .page
                            .filter(|_| !self.ui.style.reduced_motion)
                            .map_or(0., |(start, d)| -d * 41. * (1. - progress(start, 190., w)));
                        b.relative()
                            .child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .top(px(shift))
                                    .h(px(32.))
                                    .rounded(px(6.))
                                    .bg(rgb(self.p.selected)),
                            )
                            .text_color(rgb(self.p.accent))
                    })
                    .when(!active, |b| b.hover(|b| b.bg(rgb(self.p.hover))))
                    .child(n.name)
                    .when(n.changed > 0, |b| b.child(n.changed.to_string())),
            );
        }
        rail
    }
}
impl Frame<'_> {
    fn body(&self, w: &Window, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let v = &self.view;
        let mut body = div()
            .id("settings-body")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&self.ui.scroll)
            .px(px(self.fit.pad))
            .pb(px(14.));
        if let Some((start, direction)) = self.ui.page {
            let reduced = self.ui.style.reduced_motion;
            let t = progress(start, if reduced { 80. } else { 170. }, w);
            body = body.opacity(t).when(!reduced, |b| {
                b.relative().left(px(6. * direction.signum() * (1. - t)))
            });
        }
        let mut index = 0;
        if self.fit.preview(v) {
            body = body.child(self.preview(w));
            index += 1;
        }
        if let Some(empty) = v.empty {
            body = body.child(div().py(px(20.)).text_color(rgb(self.p.quiet)).child(empty))
        }
        if v.offer(Target::ResetAll).is_some() {
            let label = if self.ui.armed {
                labels::confirm_reset(v.count)
            } else {
                labels::RESET_ALL.to_owned()
            };
            if self.ui.focus_due && v.focus == Target::ResetAll {
                self.ui.scroll.scroll_to_item(index)
            }
            body = body.child(
                line().flex_none().justify_end().child(
                    self.button(Target::ResetAll, cx)
                        .aria_label(label.clone())
                        .px(px(10.))
                        .text_color(rgb(self.p.danger))
                        .bg(rgb(self.p.hover))
                        .child(label),
                ),
            );
            index += 1;
        }
        for s in &v.sections {
            if v.selected == Destination::Changed || !v.query.trim().is_empty() {
                body = body.child(
                    div()
                        .flex_none()
                        .mt(px(12.))
                        .text_color(rgb(self.p.quiet))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(s.name),
                );
                index += 1;
            }
            for row in s.groups.iter().flat_map(|g| &g.rows) {
                if self.ui.focus_due && item(row, v.focus) {
                    self.ui.scroll.scroll_to_item(index)
                }
                body = body.child(self.row(row, w, cx));
                index += 1;
            }
        }
        body
    }

    fn card(&self, w: &Window, cx: &Context<SettingsPanel>, alpha: f32) -> Stateful<Div> {
        let fit = self.fit;
        let p = self.p;
        let mut main = div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(self.header(cx));
        let state = self.ui.state;
        if !state.pending
            && let Some(message) = state
                .failure
                .or_else(|| (state.access != Access::Editable).then_some(labels::READ_ONLY))
        {
            let revision = state.revision;
            main = main.child(
                line()
                    .flex_none()
                    .px(px(fit.pad))
                    .pb(px(8.))
                    .role(Role::Status)
                    .child(div().flex_1().min_w_0().child(message))
                    .when(state.failure.is_some() && self.view.popup.is_none(), |b| {
                        b.child(
                            line()
                                .id("settings-reload")
                                .track_focus(&self.ui.reload)
                                .role(Role::Button)
                                .aria_label(labels::RELOAD)
                                .cursor_pointer()
                                .border_2()
                                .rounded(px(7.))
                                .border_color(if self.ui.cue && self.ui.on_reload {
                                    rgb(p.focus).into()
                                } else {
                                    gpui::transparent_black()
                                })
                                .px(px(6.))
                                .h(px(32.))
                                .bg(rgb(p.hover))
                                .child(labels::RELOAD)
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if ui.state.revision == revision && ui.state.failure.is_some() {
                                        ui.begin_job(Event::Reload { revision }, cx)
                                    }
                                })),
                        )
                    }),
            );
        }
        main = main.child(self.body(w, cx));
        let inset = if self.ui.style.reduced_motion {
            0.
        } else {
            4. * (1. - alpha)
        };
        surfaces::paint(
            div().id("settings-card"),
            surfaces::recipe(p, SurfaceRole::Dialog),
        )
        .absolute()
        .left(px(fit.left + inset))
        .top(px(fit.top - 44. + inset))
        .w(px((fit.width - 2. * inset).max(0.)))
        .h(px((fit.height - 2. * inset).max(0.)))
        .flex()
        .overflow_hidden()
        .occlude()
        .role(Role::Dialog)
        .aria_label(labels::SETTINGS)
        .when(!fit.narrow(), |d| d.child(self.rail(w, cx)))
        .child(main)
        .when_some(
            self.ui.hint.filter(|_| self.view.popup.is_none()),
            |d, help| {
                d.child(
                    div()
                        .absolute()
                        .left(px(fit.rail + 8.))
                        .right(px(8.))
                        .bottom(px(8.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(rgb(p.ink))
                        .text_color(rgb(p.card))
                        .child(help),
                )
            },
        )
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = w.viewport_size();
        let fit = Layout::fit(size.width.into(), size.height.into());
        let folded = self.panel.present().needs_fold(|r| {
            let Control::Choice(opts) = &r.control else {
                return true;
            };
            let width = opts
                .iter()
                .map(|o| layout::measure(w, o.label) + 25.)
                .sum::<f32>()
                + 6.;
            width <= fit.room() * 0.62 && width + layout::measure(w, r.name) + 72. <= fit.room()
        });
        if self.layout != Some(fit) {
            self.layout = Some(fit);
            self.invalidate();
            self.panel.resized();
            if self.search.read(cx).focus().is_focused(w) {
                self.finder = true
            }
        }
        self.panel.set_layout(fit.narrow(), folded);
        let view = self.panel.present();
        if self.focus_due && self.closing.is_none() {
            let handle = if self.on_reload {
                self.reload.clone()
            } else {
                self.handle(view.focus, cx)
            };
            if !handle.is_focused(w) {
                if self.search.read(cx).focus().is_focused(w) {
                    self.search.update(cx, |field, cx| field.end_input(w, cx));
                }
                handle.focus(w, cx)
            }
        }
        let reduced = self.style.reduced_motion;
        let alpha = if let Some(start) = self.closing {
            let t = progress(start, if reduced { 60. } else { 130. }, w);
            if t >= 1. && !std::mem::replace(&mut self.dismissed, true) {
                cx.emit(Event::Dismiss)
            }
            1. - t
        } else {
            progress(self.opened, if reduced { 80. } else { 220. }, w)
        };
        let frame = Frame {
            ui: self,
            view,
            fit,
            p: self.style.palette,
        };
        let card = frame.card(w, cx, alpha);
        let list = frame.view.popup.map(|_| frame.list(w, cx));
        let fading = self
            .retired_list
            .as_ref()
            .and_then(|list| list.paint(w, self.style));
        let p = self.style.palette;
        self.focus_due = false;
        div()
            .id("settings-layer")
            .absolute()
            .top(px(44.))
            .bottom_0()
            .left_0()
            .right_0()
            .occlude()
            .opacity(alpha)
            .text_size(px(13.))
            .text_color(rgb(p.ink))
            .capture_any_mouse_down(cx.listener(|ui, _, _, cx| {
                ui.press = None;
                ui.drag_menu = false;
                if std::mem::take(&mut ui.cue) {
                    cx.notify()
                }
            }))
            .capture_key_down(cx.listener(Self::key))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(surfaces::color(p.theme.decision_scrim()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, _, w, cx| {
                            cx.stop_propagation();
                            ui.dismiss(w, cx)
                        }),
                    ),
            )
            .child(card)
            .children(fading)
            .children(list)
    }
}
