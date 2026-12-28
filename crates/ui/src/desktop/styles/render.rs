use super::*;
use crate::{ButtonKind as Kind, controls::panel as kit};
use gpui::{AnyElement, FontWeight, KeyDownEvent, Role as Native, Toggled, div, px, rgb};
use pell_views::{presentation::styles::Level, table_style::Toggle};

#[derive(PartialEq, Eq)]
enum Key {
    Button(&'static str),
    Tile(Option<Reference>, bool),
    Choice(Part, Option<Role>, &'static str, usize),
    Family(Option<Role>),
    Field,
}

impl Key {
    fn text_role(&self) -> Option<Role> {
        match self {
            Self::Choice(_, role, _, _) | Self::Family(role) => *role,
            _ => None,
        }
    }
}

pub(super) struct Stop {
    key: Key,
    pub(super) focus: FocusHandle,
    row: Option<usize>,
    motion: kit::Motion,
}

struct Builder<'a, 'b> {
    host: &'a Host,
    cx: &'a Context<'b, Host>,
    p: Palette,
    rows: Vec<AnyElement>,
    stops: Vec<Stop>,
    reduced: bool,
}

impl Host {
    pub(super) fn render_styles(
        &mut self,
        p: Palette,
        facts: Facts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut b = Builder {
            host: self,
            cx,
            p,
            rows: Vec::new(),
            stops: Vec::new(),
            reduced: cx.reduce_motion() || pell_platform::reduced_motion(),
        };
        let state = &self.tabs.styles;
        let width = (window.viewport_size().width - px(16.))
            .min(px(332.))
            .max(px(1.));
        if !state.open {
            let entry = b.button(l::STYLES, Kind::Normal, Action::Open);
            let entry = kit::surface(p)
                .absolute()
                .top(px(56.))
                .right(px(8.))
                .max_w(width)
                .p(px(4.))
                .child(entry)
                .when_some(state.error, |e, error| {
                    e.child(div().text_size(px(12.)).child(error))
                })
                .into_any_element();
            self.tabs.styles.stops = b.stops;
            return entry;
        }
        let focus = state.focus.clone().expect("panel focus");
        let failure = state.error.map(|error| {
            kit::row()
                .child(
                    div()
                        .id("style-error")
                        .role(Native::Alert)
                        .aria_label(error)
                        .a11y_synthetic_children(|b| {
                            b.parent_node().set_live(gpui::accesskit::Live::Assertive);
                        })
                        .w_full()
                        .text_color(rgb(p.danger))
                        .child(error),
                )
                .child(b.button(l::RETRY, Kind::Quiet, Action::Reload))
        });
        if let Some(panel) = state.panel.as_deref() {
            if let Some(ask) = &state.question {
                b.question(panel, ask);
            } else {
                b.header(panel);
                match state.part {
                    Part::Styles => b.tiles(panel),
                    part => b.layers(panel, part, facts),
                }
                b.footer(panel);
            }
        } else if state.busy {
            b.push(div().child(l::LOADING));
        }
        if state.question.is_none() {
            b.command(l::DONE, Action::Close);
        }
        let body = kit::surface(p)
            .absolute()
            .right(px(8.))
            .top(px(56.))
            .bottom(px(8.))
            .w(width)
            .id("style-panel")
            .occlude()
            .track_focus(&focus)
            .role(Native::Group)
            .aria_label(l::TITLE)
            .children(failure)
            .when(state.busy && state.panel.is_some(), |e| {
                e.child(
                    div()
                        .id("style-saving")
                        .role(Native::Status)
                        .aria_label(l::BUSY)
                        .text_size(px(12.))
                        .child(l::BUSY),
                )
            })
            .on_key_down(cx.listener(Host::style_key))
            .child(
                div()
                    .id("style-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(8.))
                    .overflow_y_scroll()
                    .track_scroll(&state.scroll)
                    .children(b.rows),
            );
        let stops = b.stops;
        // Transfer focus before GPUI retires a removed or disabled control.
        // Leave focus outside the panel alone, including during delayed writes.
        if let Some(old) = state
            .stops
            .iter()
            .find(|stop| stop.focus.is_focused(window))
            && !stops.iter().any(|stop| stop.focus == old.focus)
        {
            window.focus(&focus, cx);
        }
        let focused = stops.iter().find(|stop| stop.focus.is_focused(window));
        // A new alert shrinks the viewport. Inserting or removing a row
        // above a retained control moves it even when its handle survives.
        if let Some(stop) = focused {
            let previous = state.stops.iter().find(|old| old.focus == stop.focus);
            let alert_added = state.error.is_some()
                && !state
                    .stops
                    .iter()
                    .any(|old| old.key == Key::Button(l::RETRY));
            if let Some(row) = reveal_row(previous.and_then(|old| old.row), stop.row, alert_added) {
                state.scroll.scroll_to_item(row);
            }
        }
        self.tabs
            .styles
            .text
            .visit(focused.and_then(|stop| stop.key.text_role()));
        self.tabs.styles.stops = stops;
        body.into_any_element()
    }

    fn style_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let s = &mut self.tabs.styles;
        let active = s
            .stops
            .iter()
            .position(|stop| stop.focus.is_focused(window));
        s.text
            .visit(active.and_then(|i| s.stops[i].key.text_role()));
        let key = &event.keystroke;
        let m = key.modifiers;
        let field = s
            .field
            .as_ref()
            .is_some_and(|f| f.read(cx).focus().is_focused(window));
        if key.key == "tab" && m.control {
            return;
        }
        if field && key.key == "tab" && s.field.as_ref().is_some_and(|f| f.read(cx).composing()) {
            // Keep the event available to the input method, never traverse the shell.
            cx.stop_propagation();
            return;
        }
        let primary = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if key.key == "z" && primary {
            cx.stop_propagation();
            window.prevent_default();
            if !field && !m.shift && s.question.is_none() {
                self.style_action(Action::Apply(Intent::Undo), window, cx);
            }
            return;
        }
        if field && key.key != "tab" {
            return;
        }
        let action = match key.key.as_str() {
            "escape" => {
                if s.question.is_some() {
                    Action::Cancel
                } else {
                    Action::Close
                }
            }
            "b" | "i" | "u" if primary && s.question.is_none() => {
                let Some(role) = s.text.target(s.part) else {
                    return;
                };
                let Some(panel) = s.panel.as_ref() else {
                    return;
                };
                let mut style = panel.style.clone();
                styles::toggle(
                    &mut style,
                    role,
                    match key.key.as_str() {
                        "b" => Toggle::Bold,
                        "i" => Toggle::Italic,
                        _ => Toggle::Underline,
                    },
                );
                Action::Adjust(Box::new(style), None, Some(role))
            }
            "tab" | "left" | "right" | "up" | "down"
                if !primary && !m.alt && !s.stops.is_empty() =>
            {
                let back = m.shift || matches!(key.key.as_str(), "up" | "left");
                let n = s.stops.len();
                let at = match (active, back) {
                    (Some(i), true) => (i + n - 1) % n,
                    (Some(i), false) => (i + 1) % n,
                    (None, true) => n - 1,
                    _ => 0,
                };
                let stop = &s.stops[at];
                self.tab_navigation = true;
                window.focus(&stop.focus, cx);
                s.text.visit(stop.key.text_role());
                if let Some(row) = stop.row {
                    s.scroll.scroll_to_item(row);
                }
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => return,
        };
        window.prevent_default();
        cx.stop_propagation();
        self.style_action(action, window, cx);
    }
}

impl Builder<'_, '_> {
    fn push(&mut self, element: impl IntoElement) {
        self.rows.push(element.into_any_element());
    }
    fn button(&mut self, label: &'static str, kind: Kind, action: Action) -> Stateful<Div> {
        let key = match &action {
            Action::Ask(Question::Family(role), _) => Key::Family(*role),
            _ => Key::Button(label),
        };
        self.keyed(key, label, kind, action)
    }
    fn keyed(
        &mut self,
        key: Key,
        label: &'static str,
        kind: Kind,
        action: Action,
    ) -> Stateful<Div> {
        let state = &self.host.tabs.styles;
        let epoch = state.epoch;
        let old = state.stops.iter().find(|stop| stop.key == key);
        let focus = old
            .map(|stop| stop.focus.clone())
            .unwrap_or_else(|| self.cx.focus_handle().tab_stop(true));
        let motion = old.map(|stop| stop.motion.clone()).unwrap_or_default();
        let face = kit::action(self.host, self.cx, self.p, &focus, label, kind);
        if kind == Kind::Disabled {
            return if label == l::CHOICE {
                face
            } else {
                face.child(label)
            };
        }
        let previous = if let Key::Choice(part, role, group, _) = &key {
            state.stops.iter().find_map(|stop| match &stop.key {
                Key::Choice(p, r, g, _) if (p, r, g) == (part, role, group) => {
                    stop.motion.selected_bounds()
                }
                _ => None,
            })
        } else {
            None
        };
        let face = motion.decorate(
            face,
            &focus,
            self.p,
            kind == Kind::Selected,
            previous,
            self.reduced,
        );
        self.stops.push(Stop {
            key,
            focus: focus.clone(),
            row: (!matches!(action, Action::Reload)).then_some(self.rows.len()),
            motion,
        });
        if state.busy
            && matches!(
                action,
                Action::Apply(_)
                    | Action::Compact(_)
                    | Action::Submit
                    | Action::Adjust(..)
                    | Action::Edit(_)
                    | Action::Ask(..)
                    | Action::Page(_)
            )
        {
            let face = face
                .track_focus(&focus)
                .aria_description(l::BUSY)
                .a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
            return if label == l::CHOICE || label == l::OPTIONS {
                face
            } else {
                face.child(label)
            };
        }
        let face =
            face.track_focus(&focus)
                .on_click(self.cx.listener(move |host, _, window, cx| {
                    if host.tabs.styles.epoch == epoch {
                        host.style_action(action.clone(), window, cx);
                    }
                }));
        if label == l::CHOICE || label == l::OPTIONS {
            face
        } else {
            face.child(label)
        }
    }
    fn command(&mut self, label: &'static str, action: Action) {
        let kind = if label == l::DONE || label == l::APPLY {
            Kind::Affirmative
        } else if label == l::DELETE {
            Kind::Destructive
        } else {
            Kind::Quiet
        };
        let button = self.button(label, kind, action);
        self.push(button.flex_none());
    }
    fn heading(&mut self, name: impl Into<String>) {
        let name = name.into();
        self.push(
            div()
                .id(("style-label", self.rows.len()))
                .role(Native::Heading)
                .aria_label(name.clone())
                .flex_none()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        );
    }
    fn header(&mut self, panel: &Panel) {
        let title = if panel.edited {
            l::edited(&panel.name)
        } else {
            panel.name.clone()
        };
        let undo = self.button(
            l::UNDO,
            if panel.can_undo {
                Kind::Quiet
            } else {
                Kind::Disabled
            },
            Action::Apply(Intent::Undo),
        );
        self.push(
            kit::row()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(undo),
        );
        let scope = match panel.scope {
            Level::File => l::FILE,
            Level::Type => panel.target.kind(),
            Level::All => l::ALL,
            Level::Plain => l::INHERITED,
        };
        self.push(
            div()
                .text_size(px(12.))
                .line_height(px(16.))
                .text_color(rgb(self.p.quiet))
                .child(scope),
        );
        if panel.edited {
            self.command(l::RESET, Action::Apply(Intent::Reset));
        }
        let mut tabs = kit::row()
            .id("style-parts")
            .role(Native::TabList)
            .aria_label(l::PARTS);
        for (part, label) in Part::ALL {
            let active = self.host.tabs.styles.part == part;
            tabs = tabs.child(
                self.button(label, Kind::Quiet, Action::Part(part))
                    .role(Native::Tab)
                    .aria_selected(active)
                    .when(active, |e| {
                        e.font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(self.p.accent))
                            .underline()
                    }),
            );
        }
        self.push(tabs);
    }
    fn tiles(&mut self, panel: &Panel) {
        let page = self.host.tabs.styles.page;
        if page > 0 || panel.more {
            let mut row = kit::row();
            if page > 0 {
                row = row.child(self.button(l::PREVIOUS, Kind::Quiet, Action::Page(page - 1)));
            }
            if panel.more {
                row = row.child(self.button(l::NEXT, Kind::Quiet, Action::Page(page + 1)));
            }
            self.push(row);
        }
        let mut start = 0;
        while start < panel.tiles.len() {
            let group = panel.tiles[start].group;
            self.heading(group);
            let count = panel.tiles[start..]
                .iter()
                .take_while(|t| t.group == group)
                .count();
            for (row_index, tiles) in panel.tiles[start..start + count].chunks(3).enumerate() {
                let mut row = div().flex().gap(px(4.)).flex_none();
                for (column, tile) in tiles.iter().enumerate() {
                    let index = start + row_index * 3 + column;
                    let pick = tile
                        .reference
                        .clone()
                        .map_or(Action::Part(Part::Table), |r| {
                            Action::Apply(Intent::Pick(r))
                        });
                    let face = self
                        .keyed(
                            Key::Tile(tile.reference.clone(), false),
                            l::CHOICE,
                            if tile.selected {
                                Kind::Selected
                            } else {
                                Kind::Quiet
                            },
                            pick,
                        )
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .px(px(2.))
                        .aria_label(tile.name.clone())
                        .aria_toggled(toggled(tile.selected))
                        .child(kit::preview::table(&tile.style, self.p))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .child(tile.name.clone()),
                        );
                    let menu = self
                        .keyed(
                            Key::Tile(tile.reference.clone(), true),
                            l::OPTIONS,
                            Kind::Normal,
                            Action::Ask(Question::Options(index), String::new()),
                        )
                        .aria_label(l::options(&tile.name))
                        .absolute()
                        .right_0()
                        .top_0()
                        .child("…")
                        .when(!tile.selected, |e| {
                            e.opacity(0.)
                                .group_hover("style-tile", |s| s.opacity(1.))
                                .focus(|s| s.opacity(1.))
                        });
                    row = row.child(
                        div()
                            .group("style-tile")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(face)
                            .child(menu),
                    );
                }
                for _ in tiles.len()..3 {
                    row = row.child(div().flex_1());
                }
                self.push(row);
            }
            start += count;
        }
    }
    fn switch(&mut self, label: &'static str, on: bool, action: Action) {
        let face = self
            .button(label, if on { Kind::Selected } else { Kind::Quiet }, action)
            .aria_toggled(toggled(on));
        self.push(face.flex_none());
    }
    fn layers(&mut self, panel: &Panel, part: Part, facts: Facts) {
        self.push(
            div()
                .flex_none()
                .child(kit::preview::table(&panel.style, self.p)),
        );
        match part {
            Part::Table => {
                let mut row = kit::choice(self.p).child(l::SPACE);
                for (value, label) in [(false, l::NORMAL), (true, l::COMPACT)] {
                    row = row.child(
                        self.button(
                            label,
                            if value == facts.compact {
                                Kind::Selected
                            } else {
                                Kind::Quiet
                            },
                            Action::Compact(value),
                        )
                        .aria_toggled(toggled(value == facts.compact)),
                    );
                }
                self.push(row);
            }
            Part::Header if !facts.header => self.push(div().child(l::NO_HEADER)),
            Part::Pinned if facts.pins == 0 && facts.columns > 1 => self.switch(
                l::PREVIEW,
                self.host.tabs.styles.preview,
                Action::Preview(!self.host.tabs.styles.preview),
            ),
            Part::Pinned if facts.pins == 0 => self.push(div().child(l::NO_PINS)),
            Part::Total => {
                self.switch(l::TOTAL_ROW, facts.total, Action::Total(!facts.total));
                if !facts.total {
                    self.push(div().child(l::NO_TOTAL));
                }
            }
            _ => {}
        }
        for group in styles::groups(&panel.style, part) {
            let mut row = kit::choice(self.p);
            let label = group.label;
            for (index, option) in group.options.into_iter().enumerate() {
                let selected = option.selected;
                let kind = if !option.enabled {
                    Kind::Disabled
                } else if selected {
                    Kind::Selected
                } else {
                    Kind::Quiet
                };
                let name = l::choice(group.role, label, &option.label);
                let mut text = option.label;
                if group.step.is_some() && text == l::LESS {
                    text = "−".into();
                }
                if group.step.is_some() && text == l::MORE {
                    text = "+".into();
                }
                let step = group
                    .step
                    .filter(|step| !matches!(step, Step::Size(_)) || matches!(index, 0 | 2));
                let action = Action::Adjust(Box::new(option.style), step, group.role);
                let face = self
                    .keyed(
                        Key::Choice(part, group.role, label, index),
                        l::CHOICE,
                        kind,
                        action,
                    )
                    .aria_label(name)
                    .aria_toggled(toggled(selected))
                    .child(text);
                row = row.child(face);
            }
            if label == l::FONT {
                row = row.child(
                    self.button(
                        l::CUSTOM_FONT,
                        Kind::Quiet,
                        Action::Ask(Question::Family(group.role), String::new()),
                    )
                    .aria_label(l::choice(group.role, label, l::CUSTOM_FONT)),
                );
            }
            let block = div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().text_size(px(12.)).line_height(px(16.)).child(label))
                .child(row);
            self.push(block);
        }
    }
    fn footer(&mut self, panel: &Panel) {
        let mut row = kit::row();
        if panel.edited && matches!(panel.base, Some(Reference::Custom(_))) {
            row = row.child(
                self.button(l::SAVE, Kind::Quiet, Action::Apply(Intent::Update))
                    .aria_label(l::UPDATE),
            );
        }
        row = row
            .child(self.button(
                l::NEW,
                if panel.edited {
                    Kind::Quiet
                } else {
                    Kind::Disabled
                },
                Action::Ask(Question::Name, l::MY_STYLE.into()),
            ))
            .child(self.button(
                l::DEFAULT,
                Kind::Quiet,
                Action::Ask(Question::Default, String::new()),
            ));
        self.push(row);
        let reset = match panel.scope {
            Level::File => l::INHERIT,
            Level::Type => l::CLEAR_TYPE,
            Level::All => l::CLEAR_ALL,
            Level::Plain => return,
        };
        self.command(reset, Action::Apply(Intent::Inherit));
    }
    fn question(&mut self, panel: &Panel, q: &Question) {
        match q {
            Question::Default => {
                self.heading(l::DEFAULT_FOR);
                self.command(panel.target.kind(), Action::Apply(Intent::Type));
                self.command(l::ALL, Action::Apply(Intent::All));
            }
            Question::Options(index) => {
                let Some(tile) = panel.tiles.get(*index) else {
                    return;
                };
                self.heading(tile.name.clone());
                self.push(
                    div()
                        .flex_none()
                        .child(kit::preview::table(&tile.style, self.p)),
                );
                if let Some(r) = &tile.reference {
                    self.command(l::EDIT, Action::Edit(r.clone()));
                    if let Reference::Custom(id) = r {
                        self.command(
                            l::RENAME,
                            Action::Ask(Question::Rename(*id), tile.name.clone()),
                        );
                    }
                    self.command(
                        l::DUPLICATE,
                        Action::Ask(Question::Duplicate(r.clone()), l::duplicate(&tile.name)),
                    );
                    if let Reference::Custom(id) = r {
                        self.command(l::DELETE, Action::Apply(Intent::Delete(*id)));
                    }
                } else {
                    self.command(l::EDIT, Action::Part(Part::Table));
                    self.command(l::RESET, Action::Apply(Intent::Reset));
                    self.footer(panel);
                }
            }
            _ => {
                let family = matches!(q, Question::Family(_));
                self.heading(match q {
                    Question::Rename(_) => l::RENAME,
                    Question::Duplicate(_) => l::DUPLICATE,
                    Question::Family(_) => l::CUSTOM_FONT,
                    _ => l::NEW,
                });
                if let Some(field) = &self.host.tabs.styles.field {
                    if self.host.tabs.styles.busy {
                        self.push(TextField::paint_only(field, self.p, self.cx));
                    } else {
                        self.stops.push(Stop {
                            key: Key::Field,
                            focus: field.read(self.cx).focus().clone(),
                            row: Some(self.rows.len()),
                            motion: Default::default(),
                        });
                        self.push(TextField::element(
                            field,
                            "style-name",
                            if family { l::CUSTOM_FONT } else { l::NAME },
                            self.p,
                            self.host.tab_navigation,
                            self.cx,
                        ));
                    }
                }
                self.command(l::APPLY, Action::Submit);
            }
        }
        self.command(l::CANCEL, Action::Cancel);
    }
}
fn toggled(value: bool) -> Toggled {
    if value { Toggled::True } else { Toggled::False }
}

fn reveal_row(previous: Option<usize>, current: Option<usize>, alert_added: bool) -> Option<usize> {
    current.filter(|row| alert_added || previous.is_some_and(|old| old != *row))
}

#[cfg(test)]
mod tests {
    use super::reveal_row;

    #[test]
    fn retained_focus_reveals_once_on_insert_removal_or_alert() {
        assert_eq!(reveal_row(Some(8), Some(9), false), Some(9));
        assert_eq!(reveal_row(Some(9), Some(9), false), None);
        assert_eq!(reveal_row(Some(9), Some(8), false), Some(8));
        assert_eq!(reveal_row(Some(8), Some(8), true), Some(8));
        assert_eq!(reveal_row(None, None, true), None);
    }
}
