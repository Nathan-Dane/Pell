use super::*;
use gpui::{FontWeight, Toggled};
use pell_design::appearance::{BorderPolicy, SurfaceRole};

struct Frame<'a> {
    ui: &'a SettingsPanel,
    view: Presentation<'a>,
    fit: Layout,
    visual: motion::Visual,
    p: Palette,
}

fn settings_scrim(p: Palette) -> gpui::Hsla {
    let mut scrim = p.theme.decision_scrim();
    // The decision tint is brighter than dark window paper in green and blue.
    if p.theme.scheme == crate::ColorScheme::Dark {
        scrim.rgb = 0;
    }
    scrim.alpha = 0.30;
    surfaces::color(scrim)
}

fn rail_fill(p: Palette) -> gpui::Rgba {
    rgb(p.card).blend(rgb(p.accent).opacity(0.14))
}

fn category_icon(dest: Destination, index: usize) -> Icon {
    match dest {
        Destination::Changed => Icon::Reset,
        Destination::Category(_) => match index {
            0 => Icon::Light,
            1 => Icon::TextDetails,
            _ => Icon::Folder,
        },
    }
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
mod accessibility;
mod menu;
mod preview;
mod rows;
pub(super) use menu::{ListFrame, RetiredList, jump, trigger};
fn progress(start: Instant, ms: f32, w: &Window) -> f32 {
    let t = (start.elapsed().as_secs_f32() * 1000. / ms).min(1.);
    if t < 1. {
        w.request_animation_frame()
    }
    1. - (1. - t).powi(3)
}

impl Frame<'_> {
    fn high_contrast(&self) -> bool {
        self.p.theme.borders == BorderPolicy::HighContrast
    }
    fn search_face<E: Styled>(&self, field: E) -> E {
        let field = field.pl(px(29.)).bg(rgb(self.p.hover));
        if self.high_contrast() {
            field
        } else {
            field.shadow(Vec::new())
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
            return accessibility::passive(base, &self.view, t);
        };
        let label = self
            .view
            .label(t)
            .expect("offered control has a label")
            .to_owned();
        let press = offer.clone();
        let trigger = trigger(&self.view, t);
        let fit = self.fit;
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
                cx.listener(move |ui, e: &gpui::MouseDownEvent, w, cx| {
                    w.prevent_default();
                    if fit != Layout::current(w) {
                        ui.pointer.clear();
                        return;
                    }
                    ui.cue = false;
                    if trigger {
                        if ui.panel.present().popup.is_some() {
                            return;
                        }
                        ui.send(&press, Input::Activate, w, cx);
                        if ui.panel.present().popup == Some(t) {
                            ui.pointer =
                                interaction::Pointer::opening(e.position, fit, ui.style.touch);
                        }
                    } else {
                        ui.pointer = interaction::Pointer::Press(press.clone());
                    }
                }),
            )
            .on_click(cx.listener(move |ui, e: &gpui::ClickEvent, w, cx| {
                cx.stop_propagation();
                if fit != Layout::current(w) {
                    ui.pointer.clear();
                    return;
                }
                let original = if matches!(e, gpui::ClickEvent::Mouse(_)) {
                    ui.pointer.click(t)
                } else if e.is_keyboard() && (!h.is_focused(w) || ui.panel.present().focus != t) {
                    ui.native_focus(w, cx);
                    None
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
    fn search(&self, cx: &Context<SettingsPanel>) -> Div {
        let v = &self.view;
        let mut bar = line().gap(px(2.));
        let field = &self.ui.search;
        let input = if v.popup.is_none() {
            let offer = v.offer(Target::Search).expect("search in active panel");
            self.search_face(TextField::element(
                field,
                "settings-search",
                labels::SEARCH,
                self.p,
                self.ui.cue,
                cx,
            ))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _, w, cx| {
                    ui.cue = false;
                    ui.send(&offer, Input::Focus, w, cx)
                }),
            )
            .into_any_element()
        } else {
            self.search_face(TextField::paint_only(field, self.p, cx))
                .into_any_element()
        };
        let blank = field.read(cx).blank();
        bar = bar.child(
            div()
                .relative()
                .min_w_0()
                .flex_1()
                .child(input)
                .child(
                    icon::lead(Icon::Search, self.p.quiet)
                        .absolute()
                        .left(px(8.))
                        .top(px((pell_design::CONTROL_HEIGHT - icon::LEAD) / 2.)),
                )
                .when(blank, |b| {
                    b.child(
                        div()
                            .absolute()
                            .left(px(31.))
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

        bar
    }
    fn header(&self, cx: &Context<SettingsPanel>) -> Div {
        let v = &self.view;
        let mut bar = line()
            .flex_none()
            .h(px(if v.narrow { 52. } else { 58. }))
            .pl(px(if v.narrow {
                self.fit.pad - 9.
            } else {
                self.fit.pad
            }))
            .pr(px(12.));
        if v.narrow && self.ui.finder {
            bar = bar
                .child(self.dropdown(Target::Selector, "", 36., cx))
                .child(self.search(cx).flex_1());
        } else if v.narrow {
            let actions = if v.offer(Target::ResetAll).is_some() {
                206.
            } else {
                112.
            };
            bar = bar
                .child(self.dropdown(
                    Target::Selector,
                    accessibility::compact(v.selected, v.title),
                    (self.fit.width - actions).clamp(60., 210.),
                    cx,
                ))
                .child(div().flex_1());
        } else {
            bar = bar.child(
                div()
                    .id("settings-page-heading")
                    .role(Role::Heading)
                    .aria_label(v.title)
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(22.))
                    .child(gpui::Text::new_inaccessible(
                        accessibility::compact(v.selected, v.title).into(),
                    )),
            );
        }
        if v.offer(Target::ResetAll).is_some() {
            let label = if self.ui.armed {
                labels::confirm_reset(v.count)
            } else {
                labels::RESET_ALL.to_owned()
            };
            bar = bar.child(
                self.button(Target::ResetAll, cx)
                    .aria_label(label.clone())
                    .flex_none()
                    .px(px(6.))
                    .text_color(rgb(self.p.danger))
                    .bg(rgb(self.p.hover))
                    .child(label),
            );
        }
        if v.narrow && !self.ui.finder {
            bar = bar.child(self.icon(Target::Search, Icon::Search, cx))
        }
        bar.child(self.icon(Target::Close, Icon::Close, cx))
    }
    fn rail(&self, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let rail = div()
            .id("settings-rail")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.fit.rail))
            .ml(px(self.fit.inset()))
            .my(px(self.fit.inset()))
            .rounded(px(12.))
            .bg(rgb(self.p.card))
            .shadow_sm()
            .when(self.high_contrast(), |b| {
                b.border_1().border_color(rgb(self.p.ink))
            })
            .p(px(8.))
            .gap(px(1.))
            .child(self.search(cx).flex_none().mb(px(6.)));
        let mut categories = div()
            .id("settings-categories")
            .track_scroll(&self.ui.rail_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(1.));
        let row_height = if self.ui.style.touch { 44. } else { 32. };
        let scroll = self.ui.rail_scroll.clone();
        let visual = self.visual;
        let selected = rail_fill(self.p);
        let edge = self.high_contrast().then(|| rgb(self.p.ink));
        // A single backdrop paints before every label and never enters the
        // scroller's item list or the focus order.
        let backdrop = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let bottom = f32::from(bounds.size.height) - row_height;
                let y = visual.top(row_height + 1., scroll.offset().y.into(), bottom);
                if visual.visibility > 0. && y > -row_height && y <= bottom + 0.5 {
                    let mut rect = bounds;
                    rect.origin.y += px(y);
                    rect.size.height = px(row_height);
                    window.paint_quad(
                        gpui::fill(rect, selected.opacity(visual.visibility)).corner_radii(px(7.)),
                    );
                    if let Some(edge) = edge {
                        window.paint_quad(
                            gpui::outline(
                                rect,
                                edge.opacity(visual.visibility),
                                Default::default(),
                            )
                            .corner_radii(px(7.))
                            .border_widths(px(1.)),
                        );
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        let mut pinned = None;
        for (i, n) in self.view.navigation.iter().enumerate() {
            let changed = n.destination == Destination::Changed;
            if !changed && self.ui.focus_due && self.view.focus == Target::Page(n.destination) {
                self.ui.rail_scroll.scroll_to_item(i)
            }
            let active = self.view.selected == n.destination && self.view.query.trim().is_empty();
            let button = self
                .button(Target::Page(n.destination), cx)
                .flex_none()
                .px(px(7.))
                .h(px(row_height))
                .aria_selected(active)
                .when(active, |b| b.text_color(rgb(self.p.accent)))
                .when(!active, |b| {
                    b.hover(|b| b.bg(rgb(self.p.hover).opacity(0.55)))
                })
                .child(icon::lead(
                    category_icon(n.destination, i),
                    if active { self.p.accent } else { self.p.quiet },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(accessibility::compact(n.destination, n.name)),
                )
                .when(n.changed > 0, |b| b.child(n.changed.to_string()));
            if changed {
                pinned = Some(button);
            } else {
                categories = categories.child(button);
            }
        }
        rail.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .overflow_hidden()
                .child(backdrop)
                .child(categories)
                .children(pinned),
        )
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
        body = body
            .opacity(self.visual.opacity)
            .relative()
            .top(px(self.visual.lift));
        let mut index = 0;
        if let Some(height) = self.fit.preview_height(v) {
            body = body.child(self.preview(w, height));
            index += 1;
        }
        if let Some(empty) = v.empty {
            body = body.child(div().py(px(20.)).text_color(rgb(self.p.quiet)).child(empty))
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
                accessibility::status(message)
                    .flex_none()
                    .px(px(fit.pad))
                    .pb(px(8.))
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
        let mut face = surfaces::recipe(p, SurfaceRole::Dialog);
        face.geometry.radius = 20.;
        surfaces::paint(div().id("settings-card"), face)
            .absolute()
            .left(px(fit.left + inset))
            .top(px(fit.top - 44. + inset))
            .w(px((fit.width - 2. * inset).max(0.)))
            .h(px((fit.height - 2. * inset).max(0.)))
            .flex()
            .overflow_hidden()
            .occlude()
            .capture_any_mouse_down(cx.listener(SettingsPanel::down))
            .role(Role::Dialog)
            .aria_label(labels::SETTINGS)
            // The popup is a sibling, so hide the entire painted card beneath it.
            .when(self.view.popup.is_some(), |card| {
                card.a11y_synthetic_children(|b| b.parent_node().set_hidden())
            })
            .when(!fit.narrow(), |d| d.child(self.rail(cx)))
            .child(main)
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = Layout::current(w);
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
            if self.cue && !self.on_reload && view.popup.is_none() {
                self.hint = view
                    .sections
                    .iter()
                    .flat_map(|s| &s.groups)
                    .flat_map(|g| &g.rows)
                    .find(|r| item(r, view.focus))
                    .and_then(|r| r.unavailable.or(r.help).map(|_| r.id));
            }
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
        let page = if !view.query.trim().is_empty() {
            motion::Page::Search
        } else if view.selected == Destination::Changed {
            motion::Page::Changed
        } else {
            motion::Page::Category(
                view.navigation
                    .iter()
                    .position(|n| n.destination == view.selected)
                    .unwrap_or_default(),
            )
        };
        let now = Instant::now();
        let (visual, running) = self
            .page
            .get_or_insert_with(|| motion::Motion::new(page, now))
            .frame(page, now, reduced);
        if running {
            w.request_animation_frame();
        }
        let frame = Frame {
            visual,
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
        self.watch_handles(w, cx);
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
            .capture_any_mouse_down(cx.listener(Self::down))
            .capture_any_mouse_up(cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .capture_key_down(cx.listener(Self::key))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(settings_scrim(p))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, _, w, cx| {
                            cx.stop_propagation();
                            ui.dismiss(w, cx)
                        }),
                    ),
            )
            // Only paint over the caption. The modal hitbox starts below it.
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top(px(-44.))
                    .h(px(44.))
                    .bg(settings_scrim(p)),
            )
            .child(card)
            .children(fading)
            .children(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rail_highlight_separates_from_both_card_colors() {
        for scheme in [crate::ColorScheme::Light, crate::ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let card = rgb(p.card);
            let highlight = rail_fill(p);
            let luma = |c: gpui::Rgba| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
            assert!((luma(card) - luma(highlight)).abs() > 0.075);
        }
    }
    #[test]
    fn settings_dim_more_than_a_standard_decision() {
        for scheme in [crate::ColorScheme::Light, crate::ColorScheme::Dark] {
            let p = Palette::for_scheme(scheme);
            let window = rgb(p.theme.surface(SurfaceRole::Window).fill.rgb);
            let decision = window.blend(surfaces::color(p.theme.decision_scrim()).to_rgb());
            let settings = window.blend(settings_scrim(p).to_rgb());
            for base in [window, decision] {
                assert!(
                    settings.r < base.r && settings.g < base.g && settings.b < base.b,
                    "{scheme:?} Settings {settings:?} should darken every channel of {base:?}"
                );
            }
        }
    }
}
