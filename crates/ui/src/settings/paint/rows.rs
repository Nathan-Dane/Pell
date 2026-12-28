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
                    .bg(rgb(p.paper))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgb(self.edge()))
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
                                        .rounded(px(6.))
                                        .bg(rgb(p.selected)),
                                )
                                .text_color(rgb(p.accent))
                        })
                        .when(
                            !c.selected && c.select.is_some() && self.view.popup.is_none(),
                            |b| b.hover(|b| b.bg(rgb(p.hover))),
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
        if let Some(help) = row.unavailable.or(row.help) {
            name = name.child(
                icon::lead(Icon::Info, self.p.quiet)
                    .id("settings-info")
                    .when(!self.ui.style.touch && !item(row, self.view.focus), |i| {
                        i.opacity(0.).group_hover("settings-row", |i| i.opacity(1.))
                    })
                    .on_hover(cx.listener(move |ui, over: &bool, _, cx| {
                        if *over {
                            ui.hint = Some(help)
                        } else if ui.hint == Some(help) {
                            ui.hint = None
                        }
                        cx.notify()
                    })),
            );
        }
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
        line()
            .id(gpui::SharedString::from(format!(
                "settings-row-{:?}",
                row.id
            )))
            .group("settings-row")
            .flex_none()
            .min_h(px(if self.ui.style.touch {
                56.
            } else if self.fit.narrow() {
                42.
            } else {
                52.
            }))
            .py(px(6.))
            .justify_between()
            .border_b_1()
            .border_color(rgb(self.edge()))
            .child(name)
            .child(self.control(row, w, cx))
    }

    pub(super) fn preview(&self, w: &Window, height: f32) -> Stateful<Div> {
        let s = self.ui.state.values;
        let p = self.p;
        let solid = s.transparency.solid(
            self.ui.style.reduced_transparency || !cfg!(target_os = "macos"),
            self.ui.style.increased_contrast
                || s.contrast == pell_views::preferences::ContrastChoice::AlwaysOn,
        );
        let t = self
            .ui
            .previous
            .filter(|(_, old)| {
                old.folders_first != s.folders_first && !self.ui.style.reduced_motion
            })
            .map_or(1., |(start, _)| progress(start, 240., w));
        let y = if s.folders_first { 1. - t } else { t };
        let files = div()
            .relative()
            .flex_none()
            .w(px(if self.fit.room() < 320. { 82. } else { 106. }))
            .h_full()
            .bg(rgb(if solid { p.paper } else { p.selected }))
            .child(
                line()
                    .absolute()
                    .left(px(6.))
                    .top(px(12. + 24. * y))
                    .child(icon::lead(Icon::Folder, p.accent))
                    .child(labels::PREVIEW_FOLDER),
            )
            .child(
                div()
                    .absolute()
                    .left(px(8.))
                    .top(px(36. - 24. * y))
                    .child(labels::PREVIEW_FILE),
            );
        use pell_views::preferences::{LineSpacing, StatusCounts};
        let leading = match s.line_spacing {
            LineSpacing::Compact => 3.,
            LineSpacing::Standard => 6.,
            LineSpacing::Relaxed => 9.,
        };
        let counts = match s.status_counts {
            StatusCounts::Hidden => None,
            StatusCounts::Words => Some(labels::PREVIEW_WORDS),
            StatusCounts::WordsAndCharacters => Some(labels::PREVIEW_COUNTS),
        };
        let paper = div()
            .flex_1()
            .min_w_0()
            .px(px(12.))
            .flex()
            .flex_col()
            .gap(px(leading))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(labels::PREVIEW_TEXT),
            )
            .child(div().rounded_full().h(px(3.)).bg(rgb(p.line)))
            .child(
                div()
                    .rounded_full()
                    .w(gpui::relative(0.7))
                    .h(px(3.))
                    .bg(rgb(p.line)),
            )
            .when_some(counts, |d, c| {
                d.child(div().truncate().text_color(rgb(p.quiet)).child(c))
            });
        line()
            .id("settings-preview")
            .flex_none()
            .role(Role::Group)
            .aria_label(labels::PREVIEW)
            .overflow_hidden()
            .h(px(height))
            .mb(px(10.))
            .text_size(px(11.))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(self.edge()))
            .bg(rgb(p.card))
            .child(files)
            .child(paper)
    }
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
