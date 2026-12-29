use super::*;
impl Frame<'_> {
    fn control(&self, row: &Row, w: &Window, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let p = self.p;
        let target = Target::Control(row.id);
        let help = row.unavailable.or(row.help);
        let wrap = div()
            .id("settings-control")
            .flex_none()
            .when(row.unavailable.is_some(), |d| d.text_color(rgb(p.disabled)));
        match &row.control {
            Control::Switch { on, .. } => {
                let t = self
                    .ui
                    .previous
                    .filter(|(_, s)| s.folders_first != *on && !self.ui.style.reduced_motion)
                    .map_or(1., |(s, _)| progress(s, 190., w));
                let position = if *on { t } else { 1. - t };
                wrap.child(
                    accessibility::toggled(self.button(target, cx), &self.view, Role::Switch, *on)
                        .when_some(help, |b, h| b.aria_description(h))
                        .child(
                            div()
                                .relative()
                                .w(px(36.))
                                .h(px(21.))
                                .rounded_full()
                                .bg(rgb(if *on { p.accent } else { p.quiet }))
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(3. + 15. * position))
                                        .top(px(3.))
                                        .size(px(15.))
                                        .rounded_full()
                                        .bg(rgb(if *on { p.on_accent } else { p.card })),
                                ),
                        ),
                )
            }
            Control::Choice(opts) | Control::Menu(opts) if self.view.is_menu(row) => {
                let width = opts
                    .iter()
                    .map(|c| layout::measure(w, c.label))
                    .fold(0., f32::max)
                    + 46.;
                let label = opts.iter().find(|c| c.selected).map_or("", |c| c.label);
                wrap.child(
                    self.dropdown(
                        target,
                        label,
                        width.min(
                            (self.fit.room()
                                - 88.
                                - if row.reset.is_some() { 36. } else { 0. }
                                - if help.is_some() { 24. } else { 0. })
                            .max(85.),
                        ),
                        cx,
                    ),
                )
            }
            Control::Choice(opts) => {
                let mut group = line()
                    .id("settings-options")
                    .gap_0()
                    .when(self.view.popup.is_none(), |g| {
                        g.role(Role::RadioGroup).aria_label(row.name)
                    })
                    .bg(rgb(p.hover))
                    .rounded(px(9.))
                    .when(self.high_contrast(), |b| {
                        b.border_1().border_color(rgb(p.ink))
                    })
                    .p(px(2.));
                let travel = self
                    .ui
                    .previous
                    .filter(|_| !self.ui.style.reduced_motion)
                    .and_then(|(start, old)| {
                        let t = progress(start, 190., w);
                        if t >= 1. {
                            return None;
                        }
                        let catalog = Catalog::with_contrast(
                            old,
                            Access::ReadOnly,
                            self.ui.style.increased_contrast,
                        );
                        let old_row = catalog
                            .pages()
                            .iter()
                            .flat_map(|p| &p.groups)
                            .flat_map(|g| &g.rows)
                            .find(|r| r.id == row.id)?;
                        let Control::Choice(old_opts) = &old_row.control else {
                            return None;
                        };
                        let old_id = old_opts.iter().find(|c| c.selected)?.id;
                        let mut x = 0.;
                        let mut from = 0.;
                        let mut to = 0.;
                        for option in opts {
                            if option.id == old_id {
                                from = x
                            }
                            if option.selected {
                                to = x
                            }
                            x += layout::measure(w, option.label) + 24.;
                        }
                        Some((from - to) * (1. - t))
                    })
                    .unwrap_or(0.);
                for c in opts {
                    group = group.child(
                        accessibility::toggled(
                            self.button(Target::Choice(row.id, c.id), cx),
                            &self.view,
                            Role::RadioButton,
                            c.selected,
                        )
                        .when_some(help, |b, h| b.aria_description(h))
                        .min_h(px(if self.ui.style.touch { 40. } else { 26. }))
                        .px(px(10.))
                        .when(c.selected, |b| {
                            b.relative()
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(travel))
                                        .top_0()
                                        .bottom_0()
                                        .w_full()
                                        .rounded(px(7.))
                                        .bg(rgb(if self.high_contrast() {
                                            p.selected
                                        } else {
                                            p.card
                                        }))
                                        .shadow_sm(),
                                )
                                .text_color(rgb(p.accent))
                        })
                        .when(
                            !c.selected && c.select.is_some() && self.view.popup.is_none(),
                            |b| b.hover(|b| b.bg(rgb(p.pressed))),
                        )
                        .child(c.label),
                    );
                }
                wrap.child(group)
            }
            _ => wrap,
        }
    }

    pub(super) fn row(&self, row: &Row, w: &Window, cx: &Context<SettingsPanel>) -> Stateful<Div> {
        let mut name = line().flex_1().child(div().min_w_0().child(row.name));
        let reduced = self.ui.style.reduced_motion;
        let turn = self
            .ui
            .resetting
            .filter(|(_, id)| *id == row.id)
            .map(|(start, _)| progress(start, if reduced { 60. } else { 240. }, w));
        if let Some(t) = turn
            && t < 1.
        {
            name = name.child(reset_turn(t, reduced, self.p.quiet));
        } else if row.reset.is_some() {
            name = name.child(self.icon(Target::Reset(row.id), Icon::Reset, cx))
        }
        if let Some(help) = row.unavailable.or(row.help) {
            let id = row.id;
            name = name.child(
                icon::lead(Icon::Info, self.p.quiet)
                    .id("settings-info")
                    .relative()
                    .when(self.ui.hint == Some(id) && self.view.popup.is_none(), |i| {
                        i.child(hint(self.p, help, self.fit))
                    })
                    .when(!self.ui.style.touch && !item(row, self.view.focus), |i| {
                        i.opacity(0.).group_hover("settings-row", |i| i.opacity(1.))
                    })
                    .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                        if *over {
                            ui.hint = Some(id)
                        } else if ui.hint == Some(id) {
                            ui.hint = None
                        }
                        cx.notify()
                    })),
            );
        }
        line()
            .id(gpui::SharedString::from(format!(
                "settings-row-{:?}",
                row.id
            )))
            .group("settings-row")
            .flex_none()
            .min_h(px(if self.ui.style.touch { 56. } else { 44. }))
            .py(px(3.))
            .justify_between()
            .child(name)
            .child(self.control(row, w, cx))
    }
}

// Defer outside the scroller's clip, but keep the anchor local to the icon
// so it follows reflow and GPUI can flip the gap above a low row.
fn hint(p: Palette, help: &'static str, fit: Layout) -> Div {
    let side = px(icon::LEAD);
    let bounds = gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(side, side));
    let face = surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Menu))
        .w(px(fit.width.min(270.)))
        .p(px(10.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(p.ink))
        .child(gpui::Text::new_inaccessible(help.into()));
    div().absolute().inset_0().child(gpui::deferred(
        gpui::anchored()
            .position_mode(gpui::AnchoredPositionMode::Local)
            .attach(bounds, gpui::Anchor::BottomLeft)
            .offset(gpui::point(px(0.), px(6.)))
            .snap_to_window_with_margin(gpui::Edges {
                top: px(fit.clearance),
                left: px(8.),
                right: px(8.),
                bottom: px(8.),
            })
            .child(face),
    ))
}

// A departing reset has no input or accessibility action. Rotate its open
// strokes around the center rather than filling the gap with a surface color.
fn reset_turn(t: f32, reduced: bool, ink: u32) -> Div {
    let angle = if reduced {
        0.
    } else {
        t * std::f32::consts::TAU
    };
    line().justify_center().size(px(30.)).opacity(1. - t).child(
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut path = gpui::PathBuilder::stroke(px(1.4));
                let (s, c) = angle.sin_cos();
                let at = |x: f32, y: f32| {
                    bounds.center() + gpui::point(px(c * x - s * y), px(s * x + c * y))
                };
                path.move_to(at(-5.3, -2.9));
                path.arc_to(
                    gpui::point(px(6.), px(6.)),
                    px(0.),
                    true,
                    true,
                    at(-6., 0.5),
                );
                path.move_to(at(-5.5, -6.2));
                path.line_to(at(-5.5, -2.7));
                path.line_to(at(-2., -2.7));
                window.paint_path(path.build().expect("open reset stroke"), rgb(ink));
            },
        )
        .size(px(16.)),
    )
}
