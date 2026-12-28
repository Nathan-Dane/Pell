use super::*;
use pell_design::appearance::BorderPolicy;
use pell_views::{
    presentation::styles::Group,
    table_style::{Ground, Header, Ink, Places, Text, Theme},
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
pub(super) fn sample(
    font: &Font,
    text: Option<&Text>,
    p: Palette,
    motion: &kit::Motion,
    reduced: bool,
) -> Div {
    let name = font_name(font);
    let name = if let Some(t) = text {
        t.case.display(&name).into_owned()
    } else {
        name
    };
    let family = match font {
        Font::Sans => None,
        Font::Serif if cfg!(target_os = "macos") => Some(".AppleSystemUIFontSerif"),
        Font::Serif => Some("Georgia"),
        Font::Mono => None,
        Font::Rounded if cfg!(target_os = "macos") => Some(".AppleSystemUIFontRounded"),
        Font::Rounded => Some("Arial Rounded MT Bold"),
        Font::Family(n) => Some(n.as_str()),
    };
    div()
        .min_w_0()
        .flex_1()
        .truncate()
        .when(matches!(font, Font::Mono), |e| {
            e.font_family(crate::content::line::TextRole::Mono.run(0, 0).font.family)
        })
        .when_some(family, |e, f| e.font_family(f.to_owned()))
        .when_some(text, |e, t| {
            let theme = Theme {
                dark: kit::dark(p),
                contrast: p.theme.borders == BorderPolicy::HighContrast,
            };
            motion
                .sample(
                    e,
                    t.weight.value() as f32,
                    theme.ink(t.ink, Ground::Plain).rgb,
                    reduced,
                )
                .text_size(px(t.size as f32))
                .when(t.italic, |e| e.italic())
                .when(t.underline, |e| e.underline())
        })
        .child(name)
}
fn chain(p: Palette) -> impl IntoElement {
    art::picture(l::LINK, 0, p.quiet, p.card)
}
fn linked_opacity(p: Palette) -> f32 {
    if p.theme.borders == BorderPolicy::HighContrast {
        0.6
    } else {
        0.42
    }
}
fn faded(e: Stateful<Div>, yes: bool, p: Palette) -> Stateful<Div> {
    e.when(yes, |e| e.opacity(linked_opacity(p)))
}
fn group<'a>(groups: &'a [Group], role: Role, label: &str) -> &'a Group {
    groups
        .iter()
        .find(|g| g.role == Some(role) && g.label == label)
        .expect("text set")
}
fn picture(p: Palette, style: &Style, label: &'static str, i: usize, ink: u32) -> AnyElement {
    let shade = if label == l::LINE_SHADE.0 {
        Some([0xcbd4e4, 0x8da1bf][i])
    } else if label == l::FILL_SHADE.0 {
        Some([0xf1f3f8, 0xe6ebf3][i])
    } else if i > 0 && label == l::HEAD_FILL.0 {
        Some([0xe6ebf3, 0xcbd4e4, 0x41536d][i - 1])
    } else if i > 0 && label == l::ACCENT.0 {
        Some(if i == 1 {
            0xf1f3f8
        } else {
            match style.header {
                Header::Deep => 0xcbd4e4,
                Header::Solid => 0x41536d,
                _ => 0xe6ebf3,
            }
        })
    } else {
        None
    };
    if let Some(shade) = shade {
        let color = if kit::dark(p) {
            match shade {
                0xcbd4e4 => 0x596a83,
                0x8da1bf => 0x8197b9,
                0x41536d => 0x243650,
                0xf1f3f8 => 0x384355,
                _ => 0x48576c,
            }
        } else {
            shade
        };
        return dot(color, 22., p).into_any_element();
    }
    if label == l::MARKS.0 && i == 0 {
        return div()
            .font_weight(FontWeight::SEMIBOLD)
            .child("12")
            .into_any_element();
    }
    art::picture(label, i, ink, kit::raised(p)).into_any_element()
}
impl Builder<'_, '_> {
    fn set(
        &mut self,
        panel: &Panel,
        label: &'static str,
        value: String,
        control: impl IntoElement,
    ) {
        let part = self.host.tabs.styles.part;
        let p = self.p;
        let title = if label == l::HEAD_FILL.0 || label == l::FILL.0 {
            l::ACCENT.0
        } else if label == l::FILL_SHADE.0 {
            l::SHADE
        } else {
            label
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
            .filter(|(label, _)| *label == g.label)
            .and_then(|(_, i)| g.options.get(i))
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
        let label = g.label;
        let quiet = g.inactive();
        let mut well = kit::choice(p)
            .h(px(if g.role.is_some() { 32. } else { 40. }))
            .flex_1();
        let inherited = g.follows_parent();
        for (i, opt) in g.options.iter().enumerate() {
            let link = opt.label == l::LINK;
            if label == l::ALIGN.0 && i == 3 && !link && g.role != Some(Role::Header) {
                continue;
            }
            if link && label == l::SIZE {
                continue;
            }
            let step = g.step.filter(|_| i != 1);
            let selected = opt.selected && !inherited && label != l::SIZE;
            let ink = if selected {
                kit::chosen(p)
            } else if label == l::SIZE && i != 1 {
                kit::blue(p)
            } else if g.role.is_some() && label != l::ALIGN.0 {
                p.ink
            } else {
                kit::picture_ink(p)
            };
            let mut face = self
                .keyed(
                    Key::Choice(part, g.role, label, i),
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
                .aria_label(l::choice(g.role, label, &opt.label))
                .aria_toggled(toggled(opt.selected && (!inherited || link)))
                .when(selected && self.reduced, |e| e.bg(rgb(kit::raised(p))));
            if link {
                face = face.child(chain(p));
            } else if label == l::STYLE {
                face = face.child(
                    div()
                        .when(i == 0, |e| e.font_weight(FontWeight::BOLD))
                        .when(i == 1, |e| e.italic())
                        .when(i == 2, |e| e.underline())
                        .child(["B", "I", "U"][i]),
                );
            } else if label == l::CASE.0 {
                face = face.child(["Tt", "TT", "tt"][i]);
            } else if label == l::SIZE {
                if i == 1 {
                    let motion = self.motion(Key::Choice(part, g.role, label, i));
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
                face =
                    face.child(picture(p, &opt.style, label, i, ink))
                        .on_hover(self.cx.listener(move |host, on: &bool, _, cx| {
                            let hover = &mut host.tabs.styles.hover;
                            if *on {
                                *hover = Some((label, i));
                            } else if *hover == Some((label, i)) {
                                *hover = None;
                            }
                            cx.notify();
                        }));
            }
            well = well.child(faded(
                face,
                (inherited && !link && !(label == l::SIZE && i == 1)) || quiet,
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
            .bg(rgb(if open { kit::raised(p) } else { kit::well(p) }))
            .map(|e| kit::outlined(e, p))
            .when(inherit, |e| e.child(chain(p)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .when(inherit, |e| {
                        e.opacity(linked_opacity(p))
                            .group_hover("font", |s| s.opacity(1.))
                    })
                    .when_some(font, |e, f| {
                        e.child(sample(
                            f,
                            text.as_ref(),
                            p,
                            &self.motion(Key::Family(role)),
                            self.reduced,
                        ))
                    })
                    .when(font.is_none(), |e| e.child(div().flex_1().child(l::MIXED)))
                    .items_center()
                    .child(art::picture(l::FONT, 0, p.quiet, p.card)),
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
                    Key::Choice(Part::Rows, Some(Role::Number), l::PLACES.0, i),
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
                    let motion =
                        self.motion(Key::Choice(Part::Rows, Some(Role::Number), l::PLACES.0, i));
                    e.overflow_hidden()
                        .text_color(rgb(self.p.ink))
                        .child(motion.roll(value, s.places as u8, self.reduced))
                }),
            );
        }
        bar
    }
    fn text_set(&mut self, panel: &Panel, groups: &[Group], role: Role, facts: Facts) {
        let p = self.p;
        let s = &panel.style;
        let text = styles::resolved(s, role);
        let g = |label| group(groups, role, label);
        let font = self.family(s, Some(role), g(l::FONT).follows_parent());
        let size = self.bar(g(l::SIZE));
        let colour = self
            .keyed(
                Key::Choice(self.host.tabs.styles.part, Some(role), l::INK.0, 0),
                l::CHOICE,
                Kind::Quiet,
                Action::Ask(Question::Colours(role), String::new()),
            )
            .aria_label(l::choice(Some(role), l::INK.0, l::INK.1[text.ink as usize]))
            .size(px(32.))
            .px_0()
            .bg(rgb(kit::well(p)))
            .map(|e| kit::outlined(e, p))
            .when(g(l::INK.0).follows_parent(), |e| e.child(chain(p)))
            .when(!g(l::INK.0).follows_parent(), |e| {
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
        let style = self.bar(g(l::STYLE));
        let middle = if role == Role::Number {
            self.places(s, facts.decimals.unwrap_or_default())
        } else {
            self.bar(g(l::CASE.0))
        };
        let second = row()
            .child(short(style))
            .child(short(middle))
            .child(self.bar(g(l::ALIGN.0)));
        let mut block = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(first)
            .child(second);
        if role == Role::Number {
            block = block.child(row().child(self.bar(g(l::MARKS.0))));
        }
        self.set(
            panel,
            if role == Role::Number {
                l::NUMBERS
            } else {
                l::TEXT
            },
            if role == Role::Number && facts.decimals.is_none() {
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
                .keyed(
                    Key::Button(l::PREVIEW),
                    l::CHOICE,
                    Kind::Quiet,
                    Action::Preview(!on),
                )
                .aria_label(l::PREVIEW)
                .aria_toggled(toggled(on))
                .px(px(4.))
                .gap(px(4.))
                .h(px(32.))
                .flex_none()
                .child(art::picture(l::PREVIEW, 0, p.quiet, p.card))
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
            self.push(switch.mt(px(7.)));
        }
        let groups = styles::groups(&panel.style, part);
        for g in &groups {
            if let Some(role) = g.role {
                if g.label == l::FONT {
                    self.text_set(panel, &groups, role, facts);
                }
                continue;
            }
            if g.label == l::FONT {
                let font = self.family(&panel.style, None, false);
                self.set(panel, l::FONT, String::new(), div().flex().child(font));
                let mut row = kit::choice(p).h(px(40.));
                for (i, label) in [l::NORMAL, l::COMPACT].into_iter().enumerate() {
                    let selected = facts.compact == (i == 1);
                    row = row.child(
                        self.keyed(
                            Key::Choice(part, None, l::SPACE, i),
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
                                *hover = Some((l::SPACE, i));
                            } else if *hover == Some((l::SPACE, i)) {
                                *hover = None;
                            }
                            cx.notify();
                        }))
                        .aria_toggled(toggled(selected))
                        .flex_1()
                        .min_w_0()
                        .px_0()
                        .child(art::picture(
                            l::SPACE,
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
                    l::SPACE,
                    match self.host.tabs.styles.hover {
                        Some((l::SPACE, 0)) => l::NORMAL,
                        Some((l::SPACE, 1)) => l::COMPACT,
                        _ if facts.compact => l::COMPACT,
                        _ => l::NORMAL,
                    }
                    .into(),
                    row,
                );
            } else {
                let bar = self.bar(g).flex_none();
                self.set(panel, g.label, self.hover_value(g), bar);
            }
        }
    }
}
