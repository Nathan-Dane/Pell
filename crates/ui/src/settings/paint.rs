use super::*;
use gpui::{FontWeight, Toggled};
use pell_design::appearance::{BorderPolicy, SurfaceRole};

mod accessibility;
mod menu;
mod preview;
mod rows;
mod scene;
#[cfg(test)]
mod tests;
pub(super) use menu::{ListFrame, RetiredList, jump, trigger};
use scene::{Ports, Scene};

fn rail_fill(p: Palette) -> gpui::Rgba {
    rgb(p.card).blend(rgb(p.accent).opacity(0.14))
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

/// Rows in display order, across pages and groups.
pub(super) fn visible_rows<'a>(view: &Presentation<'a>) -> impl Iterator<Item = &'a Row> {
    view.sections
        .iter()
        .flat_map(|s| &s.groups)
        .flat_map(|g| &g.rows)
        .copied()
}

pub(super) fn row_of(target: Target) -> Option<RowId> {
    match target {
        Target::Choice(id, _)
        | Target::Control(id)
        | Target::Decrease(id)
        | Target::Increase(id)
        | Target::Reset(id) => Some(id),
        Target::Search
        | Target::Clear
        | Target::Selector
        | Target::Page(_)
        | Target::ResetAll
        | Target::Close
        | Target::Reload => None,
    }
}

/// Connects the painted controls of one frame to the panel. Every callback
/// keeps the offer and layout it was painted with.
struct Live<'a> {
    ui: &'a SettingsPanel,
    view: &'a Presentation<'a>,
    fit: Layout,
    cx: &'a Context<'a, SettingsPanel>,
}

impl Ports for Live<'_> {
    fn mount(&self, t: Target, face: Stateful<Div>) -> Stateful<Div> {
        let Some(offer) = self.view.offer(t) else {
            return face;
        };
        let cx = self.cx;
        let fit = self.fit;
        let h = self.ui.handle(t, cx);
        let press = offer.clone();
        let click = offer.clone();
        let trigger = trigger(self.view, t);
        let face = face
            .track_focus(&h)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &gpui::MouseDownEvent, w, cx| {
                    w.prevent_default();
                    if fit != shell::layout(w, ui.style.caption) {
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
                if fit != shell::layout(w, ui.style.caption) {
                    ui.pointer.clear();
                    return;
                }
                let original = if matches!(e, gpui::ClickEvent::Mouse(_)) {
                    ui.pointer.click(t)
                } else if e.is_keyboard() && (!h.is_focused(w) || ui.panel.present().focus != t) {
                    ui.native_focus(w, cx);
                    None
                } else {
                    Some(click.clone())
                };
                if let Some(o) = original {
                    ui.send(&o, Input::Activate, w, cx)
                }
            }));
        if trigger {
            menu::disclosure(face, offer, false, fit, cx)
        } else if self.view.popup.is_some() {
            // Only list entries have offers while a list is open.
            face.on_mouse_up(
                MouseButton::Left,
                cx.listener(move |ui, e: &gpui::MouseUpEvent, w, cx| {
                    if ui
                        .pointer
                        .take_drag(e.position, shell::layout(w, ui.style.caption))
                    {
                        ui.send(&offer, Input::Activate, w, cx)
                    }
                }),
            )
        } else {
            face
        }
    }

    fn explain(&self, id: RowId, icon: Stateful<Div>) -> Stateful<Div> {
        icon.on_hover(self.cx.listener(move |ui, over: &bool, _, cx| {
            if *over {
                ui.hint = Some(id)
            } else if ui.hint == Some(id) {
                ui.hint = None
            }
            cx.notify()
        }))
    }
}

struct Frame<'a> {
    scene: Scene<'a>,
    live: &'a Live<'a>,
    visual: motion::Visual,
}

impl Frame<'_> {
    fn search_face<E: Styled>(&self, field: E) -> E {
        let field = field.pl(px(29.)).bg(rgb(self.scene.palette().hover));
        if self.scene.high_contrast() {
            field
        } else {
            field.shadow(Vec::new())
        }
    }
    fn search(&self) -> Div {
        let (v, ui, cx) = (self.scene.view, self.live.ui, self.live.cx);
        let p = self.scene.palette();
        let mut bar = line().gap(px(2.));
        let field = &ui.search;
        let input = if v.popup.is_none() {
            let offer = v.offer(Target::Search).expect("search in active panel");
            self.search_face(TextField::element(
                field,
                "settings-search",
                labels::SEARCH,
                p,
                ui.cue,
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
            self.search_face(TextField::paint_only(field, p, cx))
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
                    icon::lead(Icon::Search, p.quiet)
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
                            .text_color(rgb(p.quiet))
                            .child(gpui::Text::new_inaccessible(labels::SEARCH.into())),
                    )
                }),
        );
        if !v.query.is_empty() {
            bar = bar.child(self.scene.icon(Target::Clear, Icon::Close))
        }
        bar
    }
    fn header(&self) -> Div {
        let (v, ui, fit) = (self.scene.view, self.live.ui, self.scene.fit);
        let p = self.scene.palette();
        let mut bar = line()
            .flex_none()
            .h(px(if v.narrow { 52. } else { 58. }))
            .pl(px(if v.narrow { fit.pad - 9. } else { fit.pad }))
            .pr(px(12.));
        if v.narrow && ui.finder {
            bar = bar
                .child(
                    self.scene
                        .dropdown(Target::Selector, "", 36., Some(v.title)),
                )
                .child(self.search().flex_1());
        } else if v.narrow {
            let actions = if v.offer(Target::ResetAll).is_some() {
                206.
            } else {
                112.
            };
            bar = bar
                .child(self.scene.dropdown(
                    Target::Selector,
                    accessibility::title(v),
                    (fit.width - actions).clamp(60., 210.),
                    Some(v.title),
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
                    .child(gpui::Text::new_inaccessible(accessibility::title(v).into())),
            );
        }
        if v.offer(Target::ResetAll).is_some() {
            let label = if ui.armed {
                labels::confirm_reset(v.count)
            } else {
                labels::RESET_ALL.to_owned()
            };
            bar = bar.child(
                self.live.mount(
                    Target::ResetAll,
                    self.scene
                        .face(Target::ResetAll)
                        .aria_label(label.clone())
                        .flex_none()
                        .px(px(6.))
                        .text_color(rgb(p.danger))
                        .bg(rgb(p.hover))
                        .child(label),
                ),
            );
        }
        if v.narrow && !ui.finder {
            bar = bar.child(self.scene.icon(Target::Search, Icon::Search))
        }
        bar.child(self.scene.icon(Target::Close, Icon::Close))
    }
    fn rail(&self, shell: shell::Shell) -> Stateful<Div> {
        let (v, ui) = (self.scene.view, self.live.ui);
        let p = self.scene.palette();
        let rail = shell.rail().child(self.search().flex_none().mb(px(6.)));
        let mut categories = div()
            .id("settings-categories")
            .track_scroll(&ui.rail_scroll)
            .overflow_y_scroll()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(1.));
        let row_height = if ui.style.touch { 44. } else { 30. };
        let scroll = ui.rail_scroll.clone();
        let visual = self.visual;
        let selected = rail_fill(p);
        let edge = self.scene.high_contrast().then(|| rgb(p.ink));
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
        for (i, n) in v.navigation.iter().enumerate() {
            let changed = n.destination == Destination::Changed;
            if !changed && ui.focus_due && v.focus == Target::Page(n.destination) {
                ui.rail_scroll.scroll_to_item(i)
            }
            let active = v.selected == n.destination && v.query.trim().is_empty();
            let target = Target::Page(n.destination);
            let face = self
                .scene
                .face(target)
                .flex_none()
                .px(px(7.))
                .h(px(row_height))
                .aria_selected(active)
                .when(active, |b| b.text_color(rgb(p.accent)))
                .when(!active, |b| b.hover(|b| b.bg(rgb(p.hover).opacity(0.55))))
                .child(icon::lead(
                    menu::page_icon(n.icon),
                    if active { p.accent } else { p.quiet },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(accessibility::compact(n.destination, n.name)),
                )
                .when(n.changed > 0, |b| b.child(n.changed.to_string()));
            let button = self.live.mount(target, face);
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
    fn body(&self, w: &Window) -> Stateful<Div> {
        let (scene, ui) = (&self.scene, self.live.ui);
        let blocks = scene::blocks(scene.view, scene.fit);
        if ui.focus_due
            && let Some(i) = scene::focused(&blocks, scene.view.focus)
        {
            ui.scroll.scroll_to_item(i)
        }
        div()
            .id("settings-body")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .track_scroll(&ui.scroll)
            .px(px(scene.fit.pad))
            .pb(px(14.))
            .opacity(self.visual.opacity)
            .relative()
            .top(px(self.visual.lift))
            .children(
                blocks
                    .into_iter()
                    .map(|block| scene.block(block, |kind, height| scene.example(kind, height, w))),
            )
    }

    /// Reload stays outside the announced message.
    fn status(&self) -> Option<Div> {
        let state = self.live.ui.state;
        if state.pending {
            return None;
        }
        let message = match state.issue {
            Some(issue) => issue.message(),
            None if state.access != Access::Editable => labels::READ_ONLY,
            None => return None,
        };
        let p = self.scene.palette();
        let reload = state.issue.map(|_| {
            self.live.mount(
                Target::Reload,
                self.scene
                    .face(Target::Reload)
                    .flex_none()
                    .px(px(6.))
                    .h(px(32.))
                    .bg(rgb(p.hover))
                    .child(labels::RELOAD),
            )
        });
        Some(
            line()
                .flex_none()
                .px(px(self.scene.fit.pad))
                .pb(px(8.))
                .child(accessibility::status(message).flex_1())
                .children(reload),
        )
    }

    fn card(&self, w: &Window, shell: shell::Shell) -> Stateful<Div> {
        let main = shell
            .main()
            .child(self.header())
            .children(self.status())
            .child(self.body(w));
        shell
            .card_over(
                self.live.ui.layer.clone(),
                labels::SETTINGS,
                self.scene.view.popup.is_some(),
                (!self.scene.fit.narrow()).then(|| self.rail(shell)),
                main,
            )
            .capture_any_mouse_down(self.live.cx.listener(SettingsPanel::down))
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let clock = motion::Clock::new(Instant::now(), self.style.reduced_motion);
        let fit = shell::layout(w, self.style.caption);
        if self.layout != Some(fit) {
            self.layout = Some(fit);
            self.anchors.borrow_mut().clear();
            self.invalidate();
            self.retired_list = None;
            self.panel.resized();
            if self.search.read(cx).focus().is_focused(w) {
                self.finder = true
            }
        }
        let view = self.panel.present();
        let widths =
            layout::Widths::measure(visible_rows(&view), |label| layout::shape(w, label, 13.));
        let folded = view.needs_fold(|row| widths.inline(row, fit.room()));
        // Folding never changes the visible rows, so project again only when
        // the layout itself did.
        let view = if (view.narrow, view.folded) == (fit.narrow(), folded) {
            view
        } else {
            drop(view);
            self.panel.set_layout(fit.narrow(), folded);
            self.panel.present()
        };
        if self.focus_due && !self.closing {
            if self.cue && view.popup.is_none() {
                self.hint = row_of(view.focus).filter(|id| {
                    visible_rows(&view)
                        .any(|row| row.id == *id && !rows::explanations(row).is_empty())
                });
            }
            let handle = self.handle(view.focus, cx);
            if !handle.is_focused(w) {
                if self.search.read(cx).focus().is_focused(w) {
                    self.search.update(cx, |field, cx| field.end_input(w, cx));
                }
                handle.focus(w, cx)
            }
        }

        // Sample all movement for this frame before painting any of it.
        let presence = self
            .presence
            .get_or_insert_with(|| motion::Transition::new([0.], [1.], clock.fade(220., 80.)));
        if self.closing {
            presence.retarget([0.], clock.fade(130., 60.));
        }
        let [alpha] = presence.frame(&clock);
        if self.closing && !presence.moving() && !std::mem::replace(&mut self.dismissed, true) {
            cx.emit(Event::Dismiss)
        }
        let page = if !view.query.trim().is_empty() {
            motion::Page::Search
        } else {
            match view.selected {
                Destination::Changed => motion::Page::Changed,
                Destination::Category(id) => motion::Page::Category(
                    id,
                    view.navigation
                        .iter()
                        .position(|n| n.destination == view.selected)
                        .unwrap_or_default(),
                ),
            }
        };
        let visual = self
            .page
            .get_or_insert_with(|| motion::Motion::new(page, clock.now))
            .frame(page, &clock);
        self.rows.advance(&view, &widths, &clock);
        let grouped = self.files.advance(
            self.state.values.folders_first,
            view.preview.is_some(),
            &clock,
        );
        self.list_frame = view.popup.map(|owner| {
            let [opacity] = self
                .list
                .get_or_insert_with(|| motion::Transition::new([0.], [1.], clock.fade(150., 80.)))
                .frame(&clock);
            let anchor = self
                .anchors
                .borrow()
                .iter()
                .find(|(t, _)| *t == owner)
                .map(|(_, bounds)| *bounds);
            let (touch, count) = (self.style.touch, menu::entries(&view).len());
            let bounds = layout::menu(fit, anchor, count, touch);
            ListFrame::opening(bounds, opacity, touch, clock.reduced)
        });
        if self.list_frame.is_none() {
            self.list = None;
        }
        if self
            .retired_list
            .as_mut()
            .is_some_and(|list| !list.advance(&clock))
        {
            self.retired_list = None;
        }
        if clock.needs_frame() {
            w.request_animation_frame()
        }

        let live = Live {
            ui: self,
            view: &view,
            fit,
            cx,
        };
        let frame = Frame {
            scene: Scene {
                view: &view,
                fit,
                style: self.style,
                values: self.state.values,
                cue: self.cue,
                hint: self.hint,
                widths: &widths,
                motion: &self.rows,
                grouped,
                anchors: &self.anchors,
                ports: &live,
            },
            live: &live,
            visual,
        };
        let shell = shell::Shell {
            fit,
            palette: self.style.palette,
            alpha,
            reduced_motion: clock.reduced,
        };
        let covered = view.popup.is_some();
        let card = frame.card(w, shell);
        let list = self.list_frame.map(|shown| frame.list(shown));
        let fading = self
            .retired_list
            .as_ref()
            .map(|list| list.paint(self.style, fit.clearance));

        self.watch_handles(w, cx);
        self.focus_due = false;
        shell
            .layer(
                cx,
                move |ui| {
                    (ui.layout == Some(fit) && !ui.closing && !covered).then_some(&mut ui.backdrop)
                },
                |ui, w, cx| {
                    if ui.panel.present().popup.is_none() {
                        ui.dismiss(w, cx)
                    }
                },
            )
            .capture_any_mouse_down(cx.listener(Self::down))
            .capture_any_mouse_up(cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .capture_key_down(cx.listener(Self::key))
            .child(card)
            .children(fading)
            .children(list)
    }
}
