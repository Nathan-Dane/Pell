use super::*;
use pell_views::preferences::{Action, Choice};

const WELL_INSET: f32 = 2.;
const OPTION_BORDER: f32 = 2.;

/// Everything a person should know about a row that they cannot change, or
/// about options in it that are not available here.
pub(super) fn explanations(row: &Row) -> Vec<&'static str> {
    if let Some(reason) = row.unavailable {
        return vec![reason];
    }
    let mut lines: Vec<_> = row.help.into_iter().collect();
    if let Control::Choice(options) | Control::Menu(options) = &row.control {
        for reason in options.iter().filter_map(|o| o.unavailable) {
            if !lines.contains(&reason) {
                lines.push(reason)
            }
        }
    }
    lines
}

/// An unavailable row may still declare its actions. None of them applies.
pub(super) fn can_step(row: &Row, action: &Option<Action>) -> bool {
    row.unavailable.is_none() && action.is_some()
}

impl Scene<'_> {
    /// The rounded well shared by inline options and steppers.
    fn well(&self, id: &'static str) -> Stateful<Div> {
        let p = self.palette();
        line()
            .id(id)
            .relative()
            .gap_0()
            .bg(rgb(p.hover))
            .rounded(px(9.))
            .when(self.high_contrast(), |b| {
                b.border_1().border_color(rgb(p.ink))
            })
            .p(px(WELL_INSET))
    }

    fn switch(&self, row: &Row, on: bool) -> Stateful<Div> {
        let p = self.palette();
        let target = Target::Control(row.id);
        let settled = if on { 1. } else { 0. };
        let position = self.motion.switch(row.id).unwrap_or(settled);
        let track = div()
            .relative()
            .w(px(36.))
            .h(px(21.))
            .rounded_full()
            .bg(rgb(if on { p.accent_solid } else { p.quiet }))
            .child(
                div()
                    .absolute()
                    .left(px(3. + 15. * position))
                    .top(px(3.))
                    .size(px(15.))
                    .rounded_full()
                    .bg(rgb(if on { p.on_accent_solid } else { p.card })),
            );
        self.ports.mount(
            target,
            accessibility::toggled(self.face(target), self.view, Role::Switch, on)
                .when_some(row.unavailable.or(row.help), |b, h| b.aria_description(h))
                .child(track),
        )
    }

    fn menu_button(&self, row: &Row, options: &[Choice]) -> Div {
        let help = row.unavailable.or(row.help);
        let width = options
            .iter()
            .map(|c| self.widths.of(c.label))
            .fold(0., f32::max)
            + 46.;
        let room = self.fit.room()
            - 88.
            - if row.reset.is_some() { 36. } else { 0. }
            - if explanations(row).is_empty() {
                0.
            } else {
                24.
            };
        self.dropdown(
            Target::Control(row.id),
            options.iter().find(|c| c.selected).map_or("", |c| c.label),
            width.min(room.max(85.)),
            help,
        )
    }

    fn segments(&self, row: &Row, options: &[Choice]) -> Stateful<Div> {
        let p = self.palette();
        let covered = self.view.popup.is_some();
        // One fill below every option, so labels stay readable as it passes.
        let fill = self.motion.segment(row.id).map(|[left, width]| {
            let edge = px(WELL_INSET + OPTION_BORDER);
            div()
                .absolute()
                .left(px(left) + edge)
                .w(px(width - 2. * OPTION_BORDER))
                .top(edge)
                .bottom(edge)
                .rounded(px(7.))
                .bg(rgb(if self.high_contrast() {
                    p.selected
                } else {
                    p.card
                }))
                .shadow_sm()
        });
        self.well("settings-options")
            .when(!covered, |g| g.role(Role::RadioGroup).aria_label(row.name))
            .children(fill)
            .children(options.iter().map(|c| {
                let target = Target::Choice(row.id, c.id);
                let help = c.unavailable.or(row.unavailable).or(row.help);
                let face = accessibility::toggled(
                    self.face(target),
                    self.view,
                    Role::RadioButton,
                    c.selected,
                )
                .when_some(help, |b, h| b.aria_description(h))
                .min_h(px(if self.style.touch { 40. } else { 26. }))
                .px(px(10.))
                .when(c.unavailable.is_some(), |b| b.text_color(rgb(p.disabled)))
                .when(c.selected, |b| b.text_color(rgb(p.accent)))
                .when(!c.selected && c.select.is_some() && !covered, |b| {
                    b.hover(|b| b.bg(rgb(p.pressed)))
                })
                .child(c.label);
                self.ports.mount(target, face)
            }))
    }

    fn step(&self, target: Target, icon: Icon, enabled: bool) -> Stateful<Div> {
        let p = self.palette();
        let ink = if enabled { p.quiet } else { p.disabled };
        self.ports.mount(
            target,
            self.face(target)
                .w(px(if self.style.touch { 40. } else { 30. }))
                .min_h(px(if self.style.touch { 40. } else { 26. }))
                .flex_none()
                .when(enabled && self.view.popup.is_none(), |b| {
                    b.hover(|b| b.bg(rgb(p.pressed)))
                })
                .child(icon::lead(icon, ink)),
        )
    }

    fn stepper(
        &self,
        row: &Row,
        value: String,
        decrease: &Option<Action>,
        increase: &Option<Action>,
    ) -> Stateful<Div> {
        self.well("settings-stepper")
            .when(self.view.popup.is_none(), |g| {
                accessibility::stepper(g, row, &value)
            })
            .child(self.step(
                Target::Decrease(row.id),
                Icon::Minus,
                can_step(row, decrease),
            ))
            .child(
                line()
                    .justify_center()
                    .min_w(px(44.))
                    .px(px(4.))
                    .child(gpui::Text::new_inaccessible(value.into())),
            )
            .child(self.step(
                Target::Increase(row.id),
                Icon::Plus,
                can_step(row, increase),
            ))
    }

    /// The visible name. Controls repeat it in their own names, so only plain
    /// text needs it read on its own.
    fn name(&self, row: &Row) -> Stateful<Div> {
        let base = div().id("settings-name").min_w_0();
        if matches!(row.control, Control::Description { action: None, .. }) {
            self.ports
                .text(accessibility::text(base, self.view, row.name))
        } else {
            base.child(row.name)
        }
    }

    /// An action shows its text as a button. Plain text is only read.
    fn description(
        &self,
        row: &Row,
        text: &'static str,
        action: &Option<Action>,
    ) -> gpui::AnyElement {
        let p = self.palette();
        let width = px(self.fit.room() * 0.62);
        if action.is_none() {
            let base = div()
                .id("settings-text")
                .max_w(width)
                .text_color(rgb(p.quiet))
                .when_some(row.unavailable.or(row.help), |b, h| b.aria_description(h));
            return self
                .ports
                .text(accessibility::text(base, self.view, text))
                .into_any_element();
        }
        let target = Target::Control(row.id);
        let face = self
            .face(target)
            .when_some(row.unavailable.or(row.help), |b, h| b.aria_description(h))
            .max_w(width)
            .px(px(8.))
            .bg(rgb(p.hover))
            .when(self.view.popup.is_none(), |b| {
                b.hover(|b| b.bg(rgb(p.pressed)))
            })
            .child(div().min_w_0().child(text.to_owned()));
        self.ports.mount(target, face).into_any_element()
    }

    fn control(&self, row: &Row) -> Stateful<Div> {
        let wrap = div()
            .id("settings-control")
            .flex_none()
            .when(row.unavailable.is_some(), |d| {
                d.text_color(rgb(self.palette().disabled))
            });
        match &row.control {
            Control::Switch { on, .. } => wrap.child(self.switch(row, *on)),
            Control::Choice(options) | Control::Menu(options) => {
                if self.view.is_menu(row) {
                    wrap.child(self.menu_button(row, options))
                } else {
                    wrap.child(self.segments(row, options))
                }
            }
            Control::Stepper {
                value,
                unit,
                decrease,
                increase,
            } => wrap.child(self.stepper(
                row,
                labels::stepper_value(*value, unit),
                decrease,
                increase,
            )),
            Control::Description { text, action } => {
                wrap.child(self.description(row, text, action))
            }
        }
    }

    pub(super) fn row(&self, row: &Row) -> Stateful<Div> {
        let p = self.palette();
        let touch = self.style.touch;
        let mut name = line().flex_1().child(self.name(row));
        if let Some(t) = self.motion.departing(row.id) {
            name = name.child(reset_turn(t, self.style.reduced_motion, p.quiet));
        } else if row.reset.is_some() {
            name = name.child(self.icon(Target::Reset(row.id), Icon::Reset))
        }
        let help = explanations(row);
        if !help.is_empty() {
            let shown = self.hint == Some(row.id) && self.view.popup.is_none();
            let icon = icon::lead(Icon::Info, p.quiet)
                .id("settings-info")
                .relative()
                .when(shown, |i| i.child(hint(p, help, self.fit)))
                .when(!touch && row_of(self.view.focus) != Some(row.id), |i| {
                    i.opacity(0.).group_hover("settings-row", |i| i.opacity(1.))
                });
            name = name.child(self.ports.explain(row.id, icon));
        }
        line()
            .id(gpui::SharedString::from(format!(
                "settings-row-{:?}",
                row.id
            )))
            .group("settings-row")
            .flex_none()
            .min_h(px(if touch { 56. } else { 44. }))
            .py(px(3.))
            .justify_between()
            .child(name)
            .child(self.control(row))
    }
}

// Defer outside the scroller's clip, but keep the anchor local to the icon
// so it follows reflow and GPUI can flip the gap above a low row.
fn hint(p: Palette, help: Vec<&'static str>, fit: Layout) -> Div {
    let side = px(icon::LEAD);
    let bounds = gpui::Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(side, side));
    let face = surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Menu))
        .w(px(fit.width.min(270.)))
        .p(px(10.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(p.ink))
        .children(
            help.into_iter()
                .map(|line| div().child(gpui::Text::new_inaccessible(line.into()))),
        );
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
