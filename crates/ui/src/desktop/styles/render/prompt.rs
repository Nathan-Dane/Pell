use super::*;
use crate::icon::{Icon, IconSize, icon};
use pell_views::table_style::Ink;

impl Builder<'_, '_> {
    fn field(&mut self, label: &'static str) -> AnyElement {
        let state = &self.host.tabs.styles;
        let field = state.field.as_ref().expect("active style field");
        if state.busy {
            return TextField::paint_only(field, self.p, self.cx)
                .when(kit::dark(self.p), |e| e.bg(rgb(kit::well(self.p))))
                .into_any_element();
        }
        self.stops.push(Stop {
            key: Key::Field,
            focus: field.read(self.cx).focus().clone(),
            row: None,
            motion: Default::default(),
        });
        TextField::element(field, "style-name", label, self.p, false, self.cx)
            .border_2()
            .when(kit::dark(self.p), |e| e.bg(rgb(kit::well(self.p))))
            .when(
                matches!(self.host.tabs.styles.question, Some(Question::Family(_))),
                |e| {
                    e.pl(px(30.)).child(
                        div()
                            .absolute()
                            .left(px(7.))
                            .top_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_color(rgb(self.p.quiet))
                            .child(icon(Icon::Search, IconSize::Small, self.p.quiet))
                            .when(field.read(self.cx).blank(), |e| e.child(l::SEARCH)),
                    )
                },
            )
            .focus(|s| s.border_color(rgb(self.p.focus)))
            .into_any_element()
    }
    pub(super) fn question(&mut self, panel: &Panel, q: &Question) -> Div {
        let p = self.p;
        let state = &self.host.tabs.styles;
        let (heading, answer, action, control) = match q {
            Question::Default => {
                let mut row = kit::choice(p)
                    .bg(rgb(if kit::dark(p) {
                        kit::preview_ground(p)
                    } else {
                        kit::secondary(p)
                    }))
                    .h(px(32.));
                for (i, name) in [l::files(panel.target.kind()), l::ALL.to_owned()]
                    .into_iter()
                    .enumerate()
                {
                    let selected = state.all == (i == 1);
                    row = row.child(
                        self.keyed(
                            Key::Choice(
                                Part::Styles,
                                None,
                                GroupId::DefaultFor,
                                OptionId::Value(i),
                            ),
                            l::CHOICE,
                            if selected {
                                Kind::Selected
                            } else {
                                Kind::Quiet
                            },
                            Action::Scope(i == 1),
                        )
                        .aria_label(name.clone())
                        .aria_toggled(toggled(selected))
                        .flex_1()
                        .min_h_0()
                        .h_full()
                        .gap(px(4.))
                        .text_color(rgb(if selected { kit::chosen(p) } else { p.ink }))
                        .child(art::symbol(
                            if i == 0 { Symbol::File } else { Symbol::Tables },
                            if selected { kit::chosen(p) } else { p.ink },
                            16.,
                        ))
                        .child(name),
                    );
                }
                (
                    l::DEFAULT_FOR,
                    l::DEFAULT,
                    Action::Apply(if state.all { Intent::All } else { Intent::Type }),
                    row.into_any_element(),
                )
            }
            Question::Name => (l::NEW, l::SAVE_STYLE, Action::Submit, self.field(l::NAME)),
            Question::Rename(_) => (l::RENAME, l::RENAME, Action::Submit, self.field(l::NAME)),
            _ => unreachable!(),
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .h(px(128.))
            .p(px(8.))
            .gap(px(8.))
            .rounded_bl(px(16.))
            .rounded_br(px(16.))
            .bg(rgb(kit::well(p)))
            .child(
                div()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .pl(px(4.))
                    .font_weight(FontWeight::SEMIBOLD)
                    // Keep the correction next to its field and clear of
                    // the dimmed panel without shifting the action buttons.
                    .child(match state.error {
                        Some(error) => style_error(error)
                            .text_color(rgb(p.ink))
                            .line_height(px(16.))
                            .into_any_element(),
                        None => div().child(heading).into_any_element(),
                    }),
            )
            .child(control)
            .child(
                div()
                    .flex()
                    .h(px(32.))
                    .gap(px(8.))
                    .child(
                        self.button(Command::Cancel, l::CANCEL, Kind::Quiet, Action::Cancel)
                            .bg(rgb(kit::secondary(p)))
                            .map(|e| kit::outlined(e, p))
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1(),
                    )
                    .child(
                        self.button(Command::Confirm, answer, Kind::Affirmative, action)
                            .flex_1(),
                    ),
            )
    }

    fn item(
        &mut self,
        command: Command,
        label: &'static str,
        glyph: Icon,
        action: Action,
    ) -> Stateful<Div> {
        let ink = if matches!(command, Command::Delete | Command::Discard) {
            self.p.danger
        } else {
            self.p.ink
        };
        self.keyed(Key::Menu(command), l::CHOICE, Kind::Quiet, action)
            .aria_label(label)
            .justify_start()
            .gap(px(8.))
            .text_color(rgb(ink))
            .h(px(32.))
            .child(if command == Command::Rename {
                art::symbol(Symbol::Naming, ink, 16.).into_any_element()
            } else {
                crate::icon::weighted_icon(glyph, IconSize::Small, 400., ink).into_any_element()
            })
            .child(label)
    }
    fn menu(&mut self, panel: &Panel, i: usize) -> Div {
        let mut menu = div().flex().flex_col();
        let Some(tile) = panel.tiles.get(i) else {
            return menu;
        };
        if let Some(r) = &tile.reference {
            menu =
                menu.child(self.item(Command::Edit, l::EDIT, Icon::Edit, Action::Edit(r.clone())));
            if let Reference::Custom(id) = r {
                menu = menu.child(self.item(
                    Command::Rename,
                    l::RENAME,
                    Icon::RenameColumn,
                    Action::Ask(Question::Rename(*id), tile.name.clone()),
                ));
            }
            menu = menu.child(self.item(
                Command::Duplicate,
                l::DUPLICATE,
                Icon::Copy,
                Action::Duplicate(r.clone(), tile.name.clone()),
            ));
            if let Reference::Custom(id) = r {
                menu = menu.child(
                    self.item(
                        Command::Delete,
                        l::DELETE,
                        Icon::TableDelete,
                        Action::Apply(Intent::Delete(*id)),
                    )
                    .mt(px(8.)),
                );
            }
        } else {
            menu = menu.child(self.item(
                Command::Edit,
                l::EDIT,
                Icon::Edit,
                Action::Part(self.host.tabs.styles.last_edit.unwrap_or(Part::Table)),
            ));
            if matches!(panel.base, Some(Reference::Custom(_))) {
                menu = menu.child(self.item(
                    Command::Save,
                    l::SAVE,
                    Icon::Save,
                    Action::Apply(Intent::Update),
                ));
            }
            menu = menu
                .child(self.item(
                    Command::New,
                    l::NEW,
                    Icon::SaveAs,
                    Action::Ask(Question::Name, l::MY_STYLE.into()),
                ))
                .child(self.item(
                    Command::Discard,
                    l::RESET,
                    Icon::Undo,
                    Action::Apply(Intent::Reset),
                ));
        }
        menu
    }
    fn colors(&mut self, panel: &Panel, role: Role) -> Div {
        let part = self.host.tabs.styles.part;
        let group = styles::groups(&panel.style, part)
            .into_iter()
            .find(|g| g.id == GroupId::Ink && g.role == Some(role))
            .expect("ink");
        let mut list = div().flex().flex_col();
        for row in group.options.chunks(4).enumerate() {
            let mut line = div().flex().h(px(32.));
            for (j, o) in row.1.iter().enumerate() {
                let i = row.0 * 4 + j;
                let mark = if let Some(&v) = Ink::ALL.get(i) {
                    layers::ink_dot(self.p, v).into_any_element()
                } else {
                    art::picture(GroupId::Link, 0, self.p.quiet, self.p.card).into_any_element()
                };
                let selected = o.selected && (o.id == OptionId::Link || !group.follows_parent());
                line = line.child(
                    self.keyed(
                        Key::Choice(part, Some(role), GroupId::Ink, o.id),
                        l::CHOICE,
                        Kind::Quiet,
                        Action::Adjust(Box::new(o.style.clone()), None, Some(role)),
                    )
                    .aria_label(l::choice(Some(role), l::INK.0, &o.label))
                    .aria_toggled(toggled(selected))
                    .when(selected, |e| e.border_color(rgb(self.p.accent)))
                    .px_0()
                    .size(px(32.))
                    .child(mark),
                );
            }
            list = list.child(line);
        }
        list
    }
    fn font_list(
        &mut self,
        panel: &Panel,
        role: Option<Role>,
        height: f32,
        window: &Window,
    ) -> Div {
        let state = &self.host.tabs.styles;
        let groups = styles::groups(&panel.style, state.part);
        let mut col = div().relative().flex().flex_col().gap(px(4.)).min_h_0();
        if let Some(g) = groups
            .iter()
            .find(|g| g.id == GroupId::Weight && g.role == role)
        {
            let mut weights = kit::choice(self.p).h(px(32.)).flex_none();
            for (i, opt) in g.options.iter().take(4).enumerate() {
                weights = weights.child(
                    self.keyed(
                        Key::Choice(state.part, role, GroupId::Weight, opt.id),
                        l::CHOICE,
                        if opt.selected {
                            Kind::Selected
                        } else {
                            Kind::Quiet
                        },
                        Action::Adjust(Box::new(opt.style.clone()), None, role),
                    )
                    .aria_label(opt.label.clone())
                    .aria_toggled(toggled(opt.selected))
                    .when(opt.selected, |e| e.text_color(rgb(kit::chosen(self.p))))
                    .min_h_0()
                    .px_0()
                    .flex_1()
                    .font_weight(FontWeight(f32::from(
                        pell_views::table_style::Weight::ALL[i].value(),
                    )))
                    .text_size(px(12.))
                    .child(opt.label.clone()),
                );
            }
            col = col.child(weights);
        }
        col = col.child(self.field(l::SEARCH));
        let query = state
            .field
            .as_ref()
            .expect("font search")
            .read(self.cx)
            .value()
            .trim()
            .to_lowercase();
        let mut list = div()
            .id("style-families")
            .overflow_y_scroll()
            .track_scroll(&state.popup_scroll)
            .min_h_0()
            .max_h(px((height - if role.is_some() { 80. } else { 44. }).max(1.)))
            .flex()
            .flex_col();
        let entries = styles::font_entries(&panel.style, state.part, role, &state.fonts, &query);
        let mut heading = false;
        for (i, entry) in entries.into_iter().enumerate() {
            let styles::FontEntry {
                name,
                family: font,
                selected,
                style,
            } = entry;
            if !heading && matches!(font, Some(Font::Family(_))) {
                heading = true;
                list = list.child(
                    div()
                        .flex_none()
                        .h(px(32.))
                        .flex()
                        .items_center()
                        .pl(px(8.))
                        .text_color(rgb(self.p.quiet))
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.))
                        .child(l::INSTALLED),
                );
            }
            let sample = font
                .as_ref()
                .map(|font| {
                    layers::sample(
                        self.window,
                        font,
                        None,
                        self.p,
                        &kit::Motion::default(),
                        true,
                        kit::ground(self.p),
                    )
                    .into_any_element()
                })
                .unwrap_or_else(|| {
                    art::picture(GroupId::Link, 0, self.p.quiet, self.p.card).into_any_element()
                });
            let item = self
                .keyed(
                    Key::FontEntry(role, font.clone()),
                    l::CHOICE,
                    Kind::Quiet,
                    Action::Adjust(Box::new(style), None, role),
                )
                .aria_label(name)
                .aria_toggled(toggled(selected))
                .justify_start()
                .h(px(32.))
                .min_h_0()
                .flex_none()
                .font_weight(FontWeight::NORMAL)
                .when(selected, |e| {
                    e.bg(rgb(kit::tab(self.p))).text_color(rgb(self.p.accent))
                })
                .child(sample)
                .when(selected, |e| {
                    e.child(icon(Icon::Check, IconSize::Small, self.p.accent))
                });
            if let Some(stop) = self.stops.last_mut() {
                let row = i + usize::from(heading);
                stop.row = Some(row);
                if selected && state.stops.is_empty() {
                    state.popup_scroll.scroll_to_item(row);
                }
            }
            list = list.child(item);
        }
        let scroll = state.popup_scroll.clone();
        let previous_height = scroll.bounds().size.height;
        let focused = self
            .stops
            .iter()
            .find(|s| s.focus.is_focused(window))
            .and_then(|s| s.row);
        let color = rgb(kit::ground(self.p));
        col.child(list).child(
            gpui::canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    let viewport = scroll.bounds();
                    // A growing window can still shorten the list when
                    // the opener moves or the available side changes.
                    if let Some(row) = styles::font_reveal(
                        previous_height.into(),
                        viewport.size.height.into(),
                        focused,
                    ) {
                        scroll.scroll_to_item(row);
                        window.request_animation_frame();
                    }
                    let offset = scroll.offset().y;
                    let focus = focused.and_then(|i| scroll.bounds_for_item(i));
                    let fade = px(22.).min(viewport.size.height / 2.);
                    for (top, more) in [
                        (true, -offset > px(2.)),
                        (false, scroll.max_offset().y + offset > px(2.)),
                    ] {
                        if !more {
                            continue;
                        }
                        let mut area = viewport;
                        area.size.height = fade;
                        if !top {
                            area.origin.y = viewport.bottom() - fade;
                        }
                        if focus.is_some_and(|b| {
                            b.bottom() + offset > area.top() && b.top() + offset < area.bottom()
                        }) {
                            continue;
                        }
                        window.paint_quad(gpui::fill(
                            area,
                            gpui::linear_gradient(
                                if top { 0. } else { 180. },
                                gpui::linear_color_stop(color.alpha(0.), 0.),
                                gpui::linear_color_stop(color, 1.),
                            ),
                        ));
                    }
                },
            )
            .absolute()
            .inset_0(),
        )
    }
    pub(super) fn popup(&mut self, panel: &Panel, q: &Question, window: &Window) -> Div {
        let state = &self.host.tabs.styles;
        let viewport = window.viewport_size();
        let narrow = viewport.width <= px(630.);
        let h = if narrow {
            px(styles::sheet_layout(viewport.height.into(), 1.).0)
        } else {
            viewport.height - px(14.) - super::super::stage::panel_top(self.host.caption)
        };
        let panel_top = viewport.height - h - px(if narrow { 8. } else { 14. });
        let anchor = state.anchor.as_ref().and_then(kit::Motion::bounds);
        let (width, height, content) = match q {
            Question::Family(role) => {
                let (above, below) = anchor.map_or((0., f32::from(h) - 8.), |b| {
                    (
                        f32::from(b.top() - panel_top) - 8.,
                        f32::from(panel_top + h - b.bottom()) - 8.,
                    )
                });
                let height =
                    styles::font_popup_height(above, below, role.is_some()).min(f32::from(h) - 8.);
                (280., height, self.font_list(panel, *role, height, window))
            }
            Question::Colours(role) => (
                136.,
                if matches!(role, Role::Header | Role::Row) {
                    72.
                } else {
                    104.
                },
                self.colors(panel, *role),
            ),
            Question::Inheritance => {
                let label = inheritance(panel.scope).unwrap_or(l::INHERIT);
                (
                    248.,
                    40.,
                    div().flex().flex_col().child(self.item(
                        Command::Inherit,
                        label,
                        Icon::Undo,
                        Action::Apply(Intent::Inherit),
                    )),
                )
            }
            Question::Options(index) => (
                172.,
                if panel
                    .tiles
                    .get(*index)
                    .is_some_and(|tile| matches!(tile.reference, Some(Reference::BuiltIn(_))))
                {
                    72.
                } else {
                    144.
                },
                self.menu(panel, *index),
            ),
            _ => unreachable!(),
        };
        let w = if narrow {
            viewport.width - px(16.)
        } else {
            px(352.)
        };
        let width = px(width).min(w - px(8.));
        let height = px(height).min(h - px(8.));
        let origin = gpui::point(
            viewport.width - w - px(if narrow { 8. } else { 14. }),
            panel_top,
        );
        let (x, y) = anchor.map_or((px(8.), px(108.)), |bounds| {
            let at = bounds.origin - origin;
            let x = if matches!(q, Question::Colours(_)) {
                at.x + bounds.size.width - width
            } else {
                at.x
            };
            let below = at.y + bounds.size.height + px(4.);
            (
                x,
                if below + height <= h {
                    below
                } else {
                    at.y - height - px(4.)
                },
            )
        });
        let card = kit::surface(self.p)
            .absolute()
            .occlude()
            .bg(rgb(kit::ground(self.p)))
            .p(px(kit::GROUP_PAD))
            .rounded(px(kit::GROUP))
            .w(width)
            .max_h(height)
            .left(x.min(w - width - px(4.)).max(px(4.)))
            .top(y.min(h - height - px(4.)).max(px(4.)))
            .child(content);
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_any_mouse_down(self.cx.listener(|host, _, window, cx| {
                        cx.stop_propagation();
                        host.style_action(Action::Cancel, window, cx);
                    })),
            )
            .child(card)
    }
}
