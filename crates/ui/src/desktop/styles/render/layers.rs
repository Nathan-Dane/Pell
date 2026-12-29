use super::*;
use pell_design::appearance::BorderPolicy;
use pell_views::{
    presentation::styles::Group,
    table_style::{Ground, Ink, Places, Text, Theme},
};

fn dot(ink: u32, size: f32, p: Palette) -> Div {
    div()
        .size(px(size))
        .rounded(px(size / 2.))
        .bg(rgb(ink))
        .border_1()
        .border_color(gpui::rgba(
            (p.quiet << 8) | if kit::contrast(p) { 205 } else { 62 },
        ))
}
pub(super) fn ink_dot(p: Palette, ink: Ink) -> Div {
    let theme = Theme {
        dark: kit::dark(p),
        contrast: p.theme.borders == BorderPolicy::HighContrast,
    };
    dot(theme.ink(ink, Ground::Plain).rgb, 18., p)
}
pub(super) fn font_name(font: &Font) -> String {
    match font {
        Font::Family(s) => s.clone(),
        Font::Sans => l::FONTS.1[0].into(),
        Font::Serif => l::FONTS.1[1].into(),
        Font::Mono => l::FONTS.1[2].into(),
        Font::Rounded => l::FONTS.1[3].into(),
    }
}
pub(super) fn sample(window: &Window, font: &Font, text: Option<&Text>) -> Div {
    let name = font_name(font);
    let name = if let Some(t) = text {
        t.case.display(&name).into_owned()
    } else {
        name
    };
    let mut spec = text.cloned().unwrap_or_else(|| Style::default().row);
    spec.font = font.clone();
    let native = crate::content::table::resolved_font(&window.text_style().font(), &spec, window);
    div()
        .min_w_0()
        .flex_1()
        .truncate()
        .font_family(native.family)
        .font_features(native.features)
        .when_some(text, |e, t| {
            e.text_size(px(t.size as f32))
                .when(t.italic, |e| e.italic())
                .when(t.underline, |e| e.underline())
        })
        .child(name)
}
fn chain(p: Palette) -> impl IntoElement {
    art::picture(GroupId::Link, 0, p.quiet, p.card)
}
fn faded(e: Stateful<Div>, yes: bool, p: Palette) -> Stateful<Div> {
    e.when(yes, |e| e.opacity(kit::linked_opacity(p)))
}
fn picture(p: Palette, style: &Style, label: GroupId, i: usize, ink: u32) -> AnyElement {
    let theme = Theme {
        dark: kit::dark(p),
        contrast: kit::contrast(p),
    };
    if let Some(color) = styles::shade_sample(theme, style.header, label, i) {
        return dot(color, 22., p).into_any_element();
    }
    if label == GroupId::Marks && i == 0 {
        return div()
            .font_weight(FontWeight::SEMIBOLD)
            .child("12")
            .into_any_element();
    }
    art::picture(label, i, ink, kit::raised(p)).into_any_element()
}
impl Builder<'_, '_> {
    fn set(&mut self, panel: &Panel, label: GroupId, value: String, control: impl IntoElement) {
        let part = self.host.tabs.styles.part;
        let p = self.p;
        let title = if label == GroupId::HeadFill || label == GroupId::Fill {
            GroupId::Accent.label()
        } else if label == GroupId::FillShade {
            l::SHADE
        } else {
            label.label()
        };
        let mut line = div()
            .flex()
            .items_center()
            .h(px(24.))
            .px(px(4.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title));
        if panel.edited
            && let Some(reset) = styles::reset_set(&panel.style, &panel.original, part, label)
        {
            line = line.child(
                self.keyed(
                    Key::Reset(part, label),
                    l::CHOICE,
                    Kind::Quiet,
                    Action::Adjust(Box::new(reset), None, None),
                )
                .size(px(24.))
                .min_h_0()
                .min_w_0()
                .px_0()
                .aria_label(l::reset_set(title))
                .child(art::symbol(Symbol::Reset, kit::blue(p), 14.)),
            );
        }
        line = line.child(div().flex_1()).child(
            div()
                .text_size(px(12.))
                .text_color(rgb(p.quiet))
                .child(value),
        );
        self.push(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(line)
                .child(control),
        );
    }
    fn hover_value(&self, g: &Group) -> String {
        self.host
            .tabs
            .styles
            .hover
            .filter(|(label, _)| *label == g.id)
            .and_then(|(_, i)| g.options.iter().find(|o| o.id == i))
            .or_else(|| g.options.iter().find(|o| o.selected))
            .map(|o| o.label.clone())
            .unwrap_or_default()
    }
    // Resolve motion by semantic identity even as neighbouring buttons
    // become unavailable, or passive while a question is open.
    fn motion(&self, key: Key) -> kit::Motion {
        self.stops
            .iter()
            .rev()
            .find(|s| s.key == key)
            .map(|s| s.motion.clone())
            .unwrap_or_default()
    }
    fn bar(&mut self, g: &Group) -> Div {
        let p = self.p;
        let part = self.host.tabs.styles.part;
        let label = g.id;
        let quiet = g.inactive();
        let mut well = kit::choice(p)
            .h(px(if g.role.is_some() { 32. } else { 40. }))
            .flex_1();
        let inherited = g.follows_parent();
        for opt in &g.options {
            let id = opt.id;
            let i = match id {
                OptionId::Link | OptionId::RowsLine(_) => 0,
                OptionId::Value(i) => i,
            };
            let link = opt.id == OptionId::Link;
            if link && label == GroupId::Size {
                continue;
            }
            let step = g.step.filter(|_| i != 1);
            let selected = opt.selected && !inherited && label != GroupId::Size;
            let ink = if selected {
                kit::chosen(p)
            } else if label == GroupId::Size && i != 1 {
                kit::blue(p)
            } else if g.role.is_some() && label != GroupId::Align {
                p.ink
            } else {
                kit::picture_ink(p)
            };
            let mut face = self
                .keyed(
                    Key::Choice(part, g.role, label, opt.id),
                    l::CHOICE,
                    if !opt.enabled {
                        Kind::Disabled
                    } else if selected {
                        Kind::Selected
                    } else {
                        Kind::Quiet
                    },
                    Action::Adjust(Box::new(opt.style.clone()), step, g.role),
                )
                .min_w_0()
                .min_h_0()
                .px_0()
                .flex_1()
                .h_full()
                .text_color(rgb(ink))
                .aria_label(l::choice(g.role, label.label(), &opt.label))
                .aria_toggled(toggled(opt.selected && (!inherited || link)))
                .when(selected && self.reduced, |e| e.bg(rgb(kit::raised(p))));
            if link {
                face = face.child(chain(p));
            } else if matches!(label, GroupId::Style | GroupId::Case) {
                let text = if label == GroupId::Style {
                    div()
                        .when(i == 0, |e| e.font_weight(FontWeight::BOLD))
                        .when(i == 1, |e| e.italic())
                        .when(i == 2, |e| e.underline())
                        .child(["B", "I", "U"][i])
                } else {
                    div().child(["Tt", "TT", "tt"][i])
                };
                face = face.group("linked-option").child(text.when(inherited, |e| {
                    e.group_hover("linked-option", |s| s.text_color(rgb(ink)))
                }));
            } else if label == GroupId::Size {
                if i == 1 {
                    let motion = self.motion(Key::Choice(part, g.role, label, opt.id));
                    // The center action relinks an override, so its target
                    // can differ from the size currently on screen.
                    let shown = &self
                        .host
                        .tabs
                        .styles
                        .panel
                        .as_ref()
                        .expect("active panel")
                        .style;
                    let size = styles::resolved(shown, g.role.expect("size role")).size;
                    let value = motion.roll(opt.label.clone(), size, self.reduced);
                    face = if inherited {
                        face.child(chain(p))
                    } else {
                        face.overflow_hidden().child(value)
                    };
                } else {
                    face = face.child(art::symbol(
                        if i == 0 { Symbol::Minus } else { Symbol::Plus },
                        ink,
                        16.,
                    ));
                }
            } else {
                face = face
                    .child(match id {
                        OptionId::RowsLine(rows) => {
                            art::row_art(rows, ink, kit::raised(p)).into_any_element()
                        }
                        _ => picture(p, &opt.style, label, i, ink),
                    })
                    .on_hover(self.cx.listener(move |host, on: &bool, _, cx| {
                        let hover = &mut host.tabs.styles.hover;
                        if *on {
                            *hover = Some((label, id));
                        } else if *hover == Some((label, id)) {
                            *hover = None;
                        }
                        cx.notify();
                    }));
            }
            let linked_text = inherited && !link && matches!(label, GroupId::Style | GroupId::Case);
            if linked_text {
                face = face
                    .text_color(rgb(kit::linked_ink(p, ink, kit::well(p))))
                    .focus_visible(|s| s.opacity(1.).text_color(rgb(ink)));
            }
            well = well.child(faded(
                face,
                (inherited && !linked_text && !link && !(label == GroupId::Size && i == 1))
                    || quiet,
                p,
            ));
        }
        well
    }
    fn family(&mut self, s: &Style, role: Option<Role>, inherit: bool) -> Stateful<Div> {
        let p = self.p;
        let text = role.map(|r| styles::resolved(s, r));
        let font = text.as_ref().map(|t| &t.font).or_else(|| s.common_font());
        let open = matches!(self.host.tabs.styles.question, Some(Question::Family(active)) if active == role);
        let background = if open { kit::raised(p) } else { kit::well(p) };
        let value = font.map_or_else(|| l::MIXED.to_owned(), font_name);
        let face = self
            .keyed(
                Key::Family(role),
                l::CHOICE,
                Kind::Quiet,
                Action::Ask(Question::Family(role), String::new()),
            )
            .aria_label(l::choice(role, l::FONT, &value))
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .gap_0()
            .pl(px(if inherit { 3. } else { 10. }))
            .pr(px(1.))
            .bg(rgb(background))
            .map(|e| kit::outlined(e, p))
            .when(inherit, |e| e.child(chain(p)));
        let dim = inherit
            && !self
                .stops
                .iter()
                .any(|stop| stop.key == Key::Family(role) && stop.focus.is_focused(self.window));
        let face = face.child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .when_some(font, |e, f| {
                    let label = sample(self.window, f, text.as_ref());
                    let label = if let Some(t) = &text {
                        let theme = Theme {
                            dark: kit::dark(p),
                            contrast: kit::contrast(p),
                        };
                        let (weight, ink) = self.motion(Key::Family(role)).sample_ink(
                            t.weight.value() as f32,
                            theme.ink(t.ink, Ground::Plain).rgb,
                            background,
                            self.reduced,
                        );
                        label
                            .font_weight(FontWeight(weight))
                            .text_color(rgb(ink))
                            .when(dim, |e| {
                                e.text_color(rgb(kit::linked_ink(p, ink, background)))
                                    .group_hover("font", |s| s.text_color(rgb(ink)))
                            })
                    } else {
                        label
                    };
                    e.child(label)
                })
                .when(font.is_none(), |e| e.child(div().flex_1().child(l::MIXED)))
                .items_center()
                .child(
                    div()
                        .when(dim, |e| {
                            e.opacity(kit::linked_opacity(p))
                                .group_hover("font", |s| s.opacity(1.))
                        })
                        .child(art::picture(GroupId::Font, 0, p.quiet, p.card)),
                ),
        );
        face.group("font")
    }
    fn places(&mut self, s: &Style, n: u8) -> Div {
        let mut bar = kit::choice(self.p).h(px(32.)).flex_1();
        for (i, (d, name)) in [(-1, l::FEWER), (0, l::AS_WRITTEN), (1, l::MORE_PLACES)]
            .into_iter()
            .enumerate()
        {
            let next = styles::decimal_step(s, n, d);
            let value = if d == 0 {
                match s.places {
                    Places::Auto => "0.x".to_owned(),
                    Places::Zero => "0".to_owned(),
                    other => format!("0.{}", "0".repeat(other as usize - 1)),
                }
            } else if d < 0 {
                "−".into()
            } else {
                "+".into()
            };
            bar = bar.child(
                self.keyed(
                    Key::Choice(
                        Part::Rows,
                        Some(Role::Number),
                        GroupId::Places,
                        OptionId::Value(i),
                    ),
                    l::CHOICE,
                    if next.is_some() || d == 0 {
                        Kind::Quiet
                    } else {
                        Kind::Disabled
                    },
                    Action::Adjust(
                        Box::new(next.unwrap_or_else(|| s.clone())),
                        (d != 0).then_some(Step::Places),
                        Some(Role::Number),
                    ),
                )
                .aria_label(l::choice(Some(Role::Number), name, &value))
                .min_w_0()
                .min_h_0()
                .px_0()
                .h_full()
                .when(d == 0, |e| {
                    e.flex_1()
                        .text_size(px(if value.len() > 4 { 11. } else { 13. }))
                })
                .when(d != 0, |e| {
                    e.w(px(24.)).child(art::symbol(
                        if d < 0 { Symbol::Minus } else { Symbol::Plus },
                        kit::blue(self.p),
                        16.,
                    ))
                })
                .when(d == 0, |e| {
                    let motion = self.motion(Key::Choice(
                        Part::Rows,
                        Some(Role::Number),
                        GroupId::Places,
                        OptionId::Value(i),
                    ));
                    e.overflow_hidden()
                        .text_color(rgb(self.p.ink))
                        .child(motion.roll(value, s.places as u8, self.reduced))
                }),
            );
        }
        bar
    }
    fn text_set(&mut self, panel: &Panel, block: &styles::TextBlock, facts: Facts) {
        let role = block.role;
        let reset = block.reset_target();
        let numbers = block.numbers.as_ref();
        let p = self.p;
        let s = &panel.style;
        let text = styles::resolved(s, role);

        let font = self.family(s, Some(role), block.font.follows_parent());
        let size = self.bar(&block.size);
        let colour = self
            .keyed(
                Key::Choice(
                    self.host.tabs.styles.part,
                    Some(role),
                    GroupId::Ink,
                    OptionId::Value(0),
                ),
                l::CHOICE,
                Kind::Quiet,
                Action::Ask(Question::Colours(role), String::new()),
            )
            .aria_label(l::choice(Some(role), l::INK.0, l::INK.1[text.ink as usize]))
            .size(px(32.))
            .px_0()
            .bg(rgb(kit::well(p)))
            .map(|e| kit::outlined(e, p))
            .when(block.ink.follows_parent(), |e| e.child(chain(p)))
            .when(!block.ink.follows_parent(), |e| {
                e.child(ink_dot(p, text.ink))
            });
        let row = || div().flex().gap(px(4.)).h(px(32.));
        let short = |control: Div| {
            div()
                .w(gpui::relative(0.289))
                .min_w_0()
                .flex()
                .child(control)
        };
        let first = row().child(font).child(short(size)).child(colour);
        let style = self.bar(&block.switches);
        let middle = if numbers.is_some() {
            self.places(s, facts.decimals.unwrap_or_default())
        } else {
            self.bar(&block.case)
        };
        let second = row()
            .child(short(style))
            .child(short(middle))
            .child(self.bar(&block.align));
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(first)
            .child(second);
        if let Some(n) = numbers {
            block = block.child(row().child(self.bar(&n.marks)));
        }
        self.set(
            panel,
            reset,
            if numbers.is_some() && facts.decimals.is_none() {
                l::NO_NUMBERS.into()
            } else {
                String::new()
            },
            block,
        );
    }
    pub(super) fn layers(&mut self, panel: &Panel, part: Part, facts: Facts) {
        let p = self.p;
        let note = match part {
            Part::Header if !facts.header => Some(l::NO_HEADER),
            Part::Total if !facts.total => Some(l::NO_TOTAL),
            Part::Pinned if facts.pins == 0 && facts.columns <= 1 => Some(l::NO_PINS),
            _ => None,
        };
        if let Some(note) = note {
            self.push(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(p.quiet))
                    .child(note),
            );
        }
        if part == Part::Pinned && facts.pins == 0 && facts.columns > 1 {
            let on = self.host.tabs.styles.preview;
            let switch = self
                .keyed(Key::Preview, l::CHOICE, Kind::Quiet, Action::Preview(!on))
                .aria_label(l::PREVIEW)
                .aria_toggled(toggled(on))
                .px(px(4.))
                .gap(px(4.))
                .h(px(32.))
                .flex_none()
                .child(art::picture(GroupId::Preview, 0, p.quiet, p.card))
                .child(l::PREVIEW)
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .w(px(34.))
                        .h(px(20.))
                        .rounded(px(10.))
                        .p(px(2.))
                        .bg(rgb(if on { p.accent } else { p.disabled }))
                        .when(on, |e| e.justify_end())
                        .child(div().size(px(16.)).rounded(px(8.)).bg(rgb(0xffffff))),
                );
            // Four points from the top of the scroll area and twelve
            // before Fill, within the standard eight and sixteen insets.
            self.push(switch.my(px(-4.)));
        }
        for block in styles::blocks(&panel.style, part) {
            match block {
                styles::Block::Text(text) => self.text_set(panel, &text, facts),
                styles::Block::Family(_) => {
                    let font = self.family(&panel.style, None, false);
                    self.set(
                        panel,
                        GroupId::Font,
                        String::new(),
                        div().flex().child(font),
                    );
                }
                styles::Block::Spacing => {
                    let mut row = kit::choice(p).h(px(40.));
                    for (i, label) in [l::NORMAL, l::COMPACT].into_iter().enumerate() {
                        let selected = facts.compact == (i == 1);
                        row = row.child(
                            self.keyed(
                                Key::Choice(part, None, GroupId::Space, OptionId::Value(i)),
                                l::CHOICE,
                                if selected {
                                    Kind::Selected
                                } else {
                                    Kind::Quiet
                                },
                                Action::Compact(i == 1),
                            )
                            .aria_label(label)
                            .on_hover(self.cx.listener(move |host, on: &bool, _, cx| {
                                let hover = &mut host.tabs.styles.hover;
                                if *on {
                                    *hover = Some((GroupId::Space, OptionId::Value(i)));
                                } else if *hover == Some((GroupId::Space, OptionId::Value(i))) {
                                    *hover = None;
                                }
                                cx.notify();
                            }))
                            .aria_toggled(toggled(selected))
                            .flex_1()
                            .min_w_0()
                            .px_0()
                            .child(art::picture(
                                GroupId::Space,
                                i,
                                if selected {
                                    kit::chosen(p)
                                } else {
                                    kit::picture_ink(p)
                                },
                                p.card,
                            )),
                        );
                    }
                    self.set(
                        panel,
                        GroupId::Space,
                        match self.host.tabs.styles.hover {
                            Some((GroupId::Space, OptionId::Value(0))) => l::NORMAL,
                            Some((GroupId::Space, OptionId::Value(1))) => l::COMPACT,
                            _ if facts.compact => l::COMPACT,
                            _ => l::NORMAL,
                        }
                        .into(),
                        row,
                    );
                }
                styles::Block::Choice(g) => {
                    let bar = self.bar(&g).flex_none();
                    self.set(panel, g.id, self.hover_value(&g), bar);
                }
            }
        }
    }
}
