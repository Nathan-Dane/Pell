use super::*;
use styles::{GroupId, OptionId};
mod layers;
mod prompt;
use crate::{ButtonKind as Kind, controls::panel as kit};
use gpui::{AnyElement, FontWeight, KeyDownEvent, Role as Native, Toggled, div, px, rgb};
use kit::art::{self, Symbol};
use pell_views::{presentation::styles::Level, table_style::Toggle};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Command {
    Retry,
    Inherit,
    Done,
    Previous,
    Next,
    Save,
    New,
    Default,
    Cancel,
    Confirm,
    Edit,
    Rename,
    Duplicate,
    Delete,
    Discard,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Key {
    Button(Command),
    Menu(Command),
    Title,
    Discard,
    Undo,
    Preview,
    Tile(TileId, bool),
    Choice(Part, Option<Role>, GroupId, OptionId),
    FontEntry(Option<Role>, Option<Font>),
    Tab(Part),
    Family(Option<Role>),
    Reset(Part, GroupId),
    Field,
}

impl Key {
    fn radius(&self) -> f32 {
        match self {
            Self::Choice(_, _, label, _) if *label != GroupId::Ink => kit::INNER,
            Self::Tile(_, true) => kit::CONTROL - kit::GROUP_PAD,
            _ => kit::CONTROL,
        }
    }

    fn options_key(&self) -> Option<Self> {
        match self {
            Self::Tile(reference, _) => Some(Self::Tile(reference.clone(), true)),
            _ => None,
        }
    }

    fn text_role(&self) -> Option<Role> {
        match self {
            Self::Choice(_, role, _, _) | Self::Family(role) | Self::FontEntry(role, _) => *role,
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

fn retiring_menu_focus(active: bool, focused: Option<&Key>) -> bool {
    active && matches!(focused, Some(Key::Menu(_)))
}

impl State {
    pub(super) fn menu_owns_focus(&self, window: &Window) -> bool {
        let focused = self.stops.iter().find(|stop| stop.focus.is_focused(window));
        retiring_menu_focus(window.is_window_active(), focused.map(|stop| &stop.key))
    }
}

fn describe_error(node: &mut gpui::accesskit::Node, error: &'static str) {
    // The macOS adapter announces the live value, not the label.
    node.set_value(error);
    node.set_live(gpui::accesskit::Live::Assertive);
}

fn describe_update(node: &mut gpui::accesskit::Node) {
    node.set_busy();
    node.set_description(l::UPDATING);
}

fn style_error(error: &'static str) -> Stateful<Div> {
    div()
        .id("style-error")
        .role(Native::Alert)
        .aria_label(error)
        .a11y_synthetic_children(move |b| describe_error(b.parent_node(), error))
        .w_full()
        .child(error)
}

struct Builder<'a, 'b> {
    now: std::time::Instant,
    window: &'a Window,
    host: &'a Host,
    cx: &'a Context<'b, Host>,
    p: Palette,
    rows: Vec<AnyElement>,
    stops: Vec<Stop>,
    passive: bool,
    touch: bool,
    fixed: bool,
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
            now: std::time::Instant::now(),
            window,
            host: self,
            cx,
            p,
            rows: Vec::new(),
            stops: Vec::new(),
            passive: false,
            touch: pell_platform::primary_pointer(window) == pell_platform::PrimaryPointer::Coarse,
            fixed: true,
            reduced: cx.reduce_motion() || pell_platform::reduced_motion(),
        };
        let state = &self.tabs.styles;
        let narrow = window.viewport_size().width <= px(630.);
        let focus = state.focus.clone().expect("panel focus");
        let question = state.question.as_ref();
        let bottom = matches!(
            question,
            Some(Question::Name | Question::Rename(_) | Question::Default)
        );
        let failure = state.error.filter(|_| !bottom).map(|error| {
            kit::row()
                .px(px(12.))
                .child(style_error(l::error(error)).text_color(rgb(p.danger)))
                .when(error.reload_available(question.is_some()), |e| {
                    e.child(b.button(Command::Retry, l::RETRY, Kind::Quiet, Action::Reload))
                })
        });
        b.passive = question.is_some();
        let top = state.panel.as_deref().map(|panel| b.header(panel, facts));
        b.fixed = false;
        if let Some(panel) = state.panel.as_deref() {
            match state.part {
                Part::Styles => b.tiles(panel, window),
                part => b.layers(panel, part, facts),
            }
        }
        b.fixed = true;
        let mut footer = (!bottom).then(|| b.footer(state.panel.as_deref(), narrow));
        b.passive = false;
        let mut popup = None;
        if let (Some(panel), Some(q)) = (state.panel.as_deref(), question) {
            if bottom {
                footer = Some(b.question(panel, q));
            } else {
                popup = Some(b.popup(panel, q, window));
            }
        }

        let body = div()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(rgb(p.ink))
            .size_full()
            .rounded(px(16.))
            .overflow_hidden()
            .id("style-panel")
            .occlude()
            .track_focus(&focus)
            .role(Native::Group)
            .aria_label(l::TITLE)
            .children(top)
            .children(failure)
            .when(state.busy, |e| {
                e.a11y_synthetic_children(|b| describe_update(b.parent_node()))
            })
            .capture_any_mouse_up(cx.listener(|host, _, _, _| host.tabs.styles.repeat = None))
            .on_mouse_up_out(
                gpui::MouseButton::Left,
                cx.listener(|host, _, _, _| host.tabs.styles.repeat = None),
            )
            .on_key_down(cx.listener(Host::style_key))
            .child(
                div()
                    .id("style-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(if state.part == Part::Styles { 0. } else { 16. }))
                    .p(px(8.))
                    .overflow_y_scroll()
                    .track_scroll(&state.scroll)
                    .children(b.rows),
            )
            .when(bottom, |e| {
                e.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(16.))
                        .bg(gpui::rgba((kit::ground(p) << 8) | 163))
                        .occlude()
                        .on_any_mouse_down(cx.listener(|host, _, window, cx| {
                            cx.stop_propagation();
                            host.style_action(Action::Cancel, window, cx);
                        })),
                )
            })
            .children(footer.map(|el| el.relative().occlude()))
            .children(popup);
        let stops = b.stops;
        let ready = state.panel.is_some();
        if ready
            && (state.restore.is_some()
                || state.initial
                || state.jump.is_some()
                || state.done_focus
                || state.copied.is_some())
        {
            let target = stops.iter().find(|stop| {
                if let Some(key) = &state.restore {
                    return &stop.key == key;
                }
                if state.done_focus {
                    return stop.key == Key::Button(Command::Done);
                }
                if let Some(role) = state.jump {
                    return stop.key.text_role() == Some(role);
                }
                if state.part == Part::Styles {
                    if let Key::Tile(reference, false) = &stop.key {
                        return state.panel.as_ref().is_some_and(|panel| {
                            panel.tiles.iter().any(|tile| {
                                let wanted = state
                                    .copied
                                    .as_ref()
                                    .map_or(tile.selected, |id| id == &tile.id);
                                wanted && &tile.id == reference
                            })
                        });
                    }
                    return false;
                }
                Part::ALL
                    .iter()
                    .any(|(part, _)| *part == state.part && stop.key == Key::Tab(*part))
            });
            if let Some(stop) = target {
                window.focus(&stop.focus, cx);
                if let Some(row) = stop.row {
                    state.scroll.scroll_to_item(row);
                }
            }
        }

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
        let viewport = window.viewport_size();
        let shrank = viewport_shrank(state.viewport, viewport);
        let focused = stops.iter().find(|stop| stop.focus.is_focused(window));
        // A new alert shrinks the viewport. Inserting or removing a row
        // above a retained control moves it even when its handle survives.
        if shrank
            && matches!(state.question, Some(Question::Family(_)))
            && let Some(row) = focused.and_then(|stop| stop.row)
        {
            state.popup_scroll.scroll_to_item(row);
        }
        if let Some(stop) = focused
            && state.question.is_none()
        {
            let previous = state.stops.iter().find(|old| old.focus == stop.focus);
            let alert_added = state.error.is_some_and(|e| e.reload_available(false))
                && !state
                    .stops
                    .iter()
                    .any(|old| old.key == Key::Button(Command::Retry));
            if let Some(row) = reveal_row(
                previous.and_then(|old| old.row),
                stop.row,
                alert_added || shrank,
            ) {
                state.scroll.scroll_to_item(row);
            }
        }
        self.tabs
            .styles
            .text
            .visit(focused.and_then(|stop| stop.key.text_role()));
        if ready {
            self.tabs.styles.restore = None;
            self.tabs.styles.initial = false;
            self.tabs.styles.done_focus = false;
            self.tabs.styles.copied = None;
            self.tabs.styles.jump = None;
        }
        self.tabs.styles.viewport = Some(viewport);
        self.tabs.styles.stops = stops;
        self.local
            .layer
            .floating_shell(p, pell_design::appearance::SurfaceRole::Popup, 16.)
            .relative()
            .size_full()
            .child(body)
            .into_any_element()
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
        if !primary
            && !m.alt
            && !m.shift
            && let Some(Key::Choice(_, Some(role), label, OptionId::Value(1))) =
                active.map(|i| &s.stops[i].key)
            && (*label == GroupId::Size || *label == GroupId::Places)
            && let Some(panel) = &s.panel
        {
            let role = *role;
            let delta = match key.key.as_str() {
                "up" | "right" => Some(1),
                "down" | "left" => Some(-1),
                "home" => Some(i8::MIN),
                "end" => Some(i8::MAX),
                "delete" | "backspace" => Some(0),
                _ => None,
            };
            if let Some(delta) = delta {
                window.prevent_default();
                cx.stop_propagation();
                let (next, step) = if *label == GroupId::Size {
                    (
                        styles::size_step(&panel.style, role, delta),
                        Step::Size(role),
                    )
                } else {
                    (
                        styles::decimal_step(&panel.style, s.decimals, delta),
                        Step::Places,
                    )
                };
                if !s.busy
                    && let Some(next) = next
                {
                    self.style_action(
                        Action::Adjust(Box::new(next), (delta != 0).then_some(step), Some(role)),
                        window,
                        cx,
                    );
                }
                return;
            }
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
                    if s.question.is_some() {
                        s.popup_scroll.scroll_to_item(row);
                    } else {
                        s.scroll.scroll_to_item(row);
                    }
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
    fn button(
        &mut self,
        command: Command,
        label: &'static str,
        kind: Kind,
        action: Action,
    ) -> Stateful<Div> {
        self.keyed(Key::Button(command), label, kind, action)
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
        let custom = !matches!(key, Key::Button(_));
        let old = state.stops.iter().find(|stop| stop.key == key);
        let focus = old
            .map(|stop| stop.focus.clone())
            .unwrap_or_else(|| self.cx.focus_handle().tab_stop(true));
        let motion = old
            .map(|stop| stop.motion.clone())
            .unwrap_or_default()
            .at(self.now);
        let tint = match &action {
            Action::Part(part) if *part == state.part => Some(kit::tab(self.p)),
            _ if kind == Kind::Selected => Some(kit::raised(self.p)),
            _ => None,
        };
        let radius = key.radius();
        let face =
            kit::action(self.host, self.cx, self.p, &focus, label, kind, tint).rounded(px(radius));
        let face = face
            .when(kind == Kind::Selected, |e| kit::indicator(e, self.p))
            .when(kind == Kind::Disabled, |e| {
                e.text_color(rgb(self.p.ink)).opacity(
                    if self.p.theme.borders == pell_design::appearance::BorderPolicy::HighContrast {
                        0.6
                    } else {
                        0.42
                    },
                )
            });
        if self.passive {
            let face = super::super::passive_face(face);
            let face = if state.opener.as_ref() == Some(&key)
                && matches!(state.question, Some(Question::Family(_)))
                && let Some(anchor) = &state.anchor
            {
                face.child(anchor.track_anchor())
            } else {
                face
            };
            return if custom { face } else { face.child(label) };
        }
        if kind == Kind::Disabled {
            return if custom { face } else { face.child(label) };
        }
        let previous = if let Key::Choice(part, role, group, _) = &key {
            state.stops.iter().find_map(|stop| match &stop.key {
                Key::Choice(p, r, g, _) if (p, r, g) == (part, role, group) => {
                    stop.motion.selected_bounds().filter(|from| {
                        motion
                            .bounds()
                            .is_none_or(|old| old.origin.y == from.origin.y)
                    })
                }
                _ => None,
            })
        } else {
            None
        };
        let face = motion.decorate(
            face,
            self.p,
            kind == Kind::Selected,
            radius,
            previous,
            self.reduced,
        );
        let face = face.when(kind == Kind::Selected && self.host.tab_navigation, |e| {
            e.child(crate::surfaces::focus_cue(
                &focus,
                radius,
                self.p.theme.focus_ring().stroke,
            ))
        });
        let anchor = motion.clone();
        let origin = key.clone();
        self.stops.push(Stop {
            key,
            focus: focus.clone(),
            row: (!self.fixed).then_some(self.rows.len()),
            motion,
        });
        if state.busy
            && !(state.picks.is_some()
                && matches!(action, Action::Apply(Intent::Pick(_)) | Action::Edit(_)))
            && matches!(
                action,
                Action::Apply(_)
                    | Action::Compact(_)
                    | Action::Submit
                    | Action::Adjust(..)
                    | Action::Edit(_)
                    | Action::Ask(..)
                    | Action::Page(_)
                    | Action::Scope(_)
                    | Action::Tile(_)
            )
        {
            let face = face
                .track_focus(&focus)
                .a11y_synthetic_children(|builder| builder.parent_node().set_disabled());
            return if custom { face } else { face.child(label) };
        }
        // The two buttons occlude their parent independently. Route both
        // secondary presses through the ellipsis for placement and focus.
        let face = face.when_some(origin.options_key(), |e, options| {
            e.on_any_mouse_down(self.cx.listener(move |host, event, window, cx| {
                if !crate::content::table::secondary_press(event) {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                let state = &mut host.tabs.styles;
                if state.epoch != epoch || state.busy || state.question.is_some() {
                    return;
                }
                let Some(stop) = state.stops.iter().find(|stop| stop.key == options) else {
                    return;
                };
                let Key::Tile(id, _) = &options else { return };
                state.opener = Some(options.clone());
                state.anchor = Some(stop.motion.clone());
                host.style_action(
                    Action::Ask(Question::Options(id.clone()), String::new()),
                    window,
                    cx,
                );
            }))
        });
        let hold = match origin {
            Key::Choice(_, Some(role), GroupId::Size, OptionId::Value(i @ (0 | 2))) => {
                Some((role, if i == 0 { -1 } else { 1 }))
            }
            _ => None,
        };
        let face = face.when_some(hold, |e, (role, delta)| {
            e.on_mouse_down(
                gpui::MouseButton::Left,
                self.cx
                    .listener(move |host, _, window, cx| host.hold_size(role, delta, window, cx)),
            )
        });
        let face = face.track_focus(&focus).on_click(self.cx.listener(
            move |host, event: &gpui::ClickEvent, window, cx| {
                if origin.options_key().is_some()
                    && let gpui::ClickEvent::Mouse(click) = event
                    && crate::content::table::secondary_press(&click.down)
                {
                    return;
                }
                if hold.is_some()
                    && matches!(event, gpui::ClickEvent::Mouse(_))
                    && std::mem::take(&mut host.tabs.styles.repeated)
                {
                    return;
                }
                if host.tabs.styles.epoch == epoch {
                    if matches!(action, Action::Ask(..)) && host.tabs.styles.question.is_none() {
                        host.tabs.styles.opener = Some(origin.clone());
                        host.tabs.styles.anchor = Some(anchor.clone());
                    }
                    if event.click_count() == 2
                        && let Action::Apply(Intent::Pick(r)) = &action
                    {
                        host.style_action(Action::Edit(r.clone()), window, cx);
                        return;
                    }
                    host.style_action(action.clone(), window, cx);
                }
            },
        ));
        if custom { face } else { face.child(label) }
    }
    fn header(&mut self, panel: &Panel, facts: Facts) -> Div {
        let p = self.p;
        let name = div()
            .truncate()
            .min_w_0()
            .font_weight(FontWeight::SEMIBOLD)
            .child(panel.name.clone());
        let title_name = if let Some(label) = inheritance(panel.scope) {
            self.keyed(
                Key::Title,
                l::CHOICE,
                Kind::Quiet,
                Action::Ask(Question::Inheritance, String::new()),
            )
            .aria_label(l::options(&panel.name))
            .aria_description(label)
            .mx(px(-2.))
            .min_w_0()
            .px_0()
            .child(name)
            .into_any_element()
        } else {
            name.into_any_element()
        };
        let mut title = div()
            .flex()
            .items_center()
            .h(px(44.))
            .pl(px(4.))
            .child(title_name);
        if panel.edited {
            title = title
                .child(div().text_color(rgb(p.quiet)).child(l::EDIT_SUFFIX))
                .child(
                    self.keyed(
                        Key::Discard,
                        l::CHOICE,
                        Kind::Quiet,
                        Action::Apply(Intent::Reset),
                    )
                    .aria_label(l::RESET)
                    .size(px(32.))
                    .px_0()
                    .child(art::symbol(Symbol::Reset, kit::blue(p), 14.)),
                );
        }
        title = title.child(div().flex_1()).child(
            self.keyed(
                Key::Undo,
                l::CHOICE,
                if panel.can_undo {
                    Kind::Quiet
                } else {
                    Kind::Disabled
                },
                Action::Apply(Intent::Undo),
            )
            .aria_label(l::UNDO)
            .size(px(32.))
            .px_0()
            .child(art::symbol(
                Symbol::Undo,
                if panel.can_undo { p.ink } else { p.disabled },
                16.,
            )),
        );
        let mut tabs = div()
            .id("style-parts")
            .role(Native::TabList)
            .aria_label(l::PARTS)
            .flex()
            .gap(px(1.))
            .h(px(52.));
        for (part, label) in Part::ALL {
            let active = self.host.tabs.styles.part == part;
            let missing = match part {
                Part::Header => !facts.header,
                Part::Pinned => facts.pins == 0,
                Part::Total => !facts.total,
                _ => false,
            };
            let ink = if active { p.accent } else { p.quiet };
            tabs = tabs.child(
                self.keyed(Key::Tab(part), l::CHOICE, Kind::Quiet, Action::Part(part))
                    .aria_label(label)
                    .role(Native::Tab)
                    .aria_selected(active)
                    .flex_1()
                    .min_w_0()
                    .h(px(52.))
                    .px_0()
                    .flex_col()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .line_height(px(14.))
                    .text_color(rgb(ink))
                    .when(active, |e| e.bg(rgb(kit::tab(p))))
                    .when(missing && !active, |e| e.opacity(0.5))
                    .when(
                        panel.edited && styles::changed(&panel.style, &panel.original, part),
                        |e| {
                            e.child(
                                div()
                                    .absolute()
                                    .top(px(4.))
                                    .right(px(4.))
                                    .size(px(5.))
                                    .rounded(px(3.))
                                    .bg(rgb(p.accent)),
                            )
                        },
                    )
                    .child(art::map(part, ink, kit::contrast(p)))
                    .child(label),
            );
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .pt(px(8.))
            .px(px(8.))
            .child(title)
            .child(tabs)
    }
    fn tiles(&mut self, panel: &Panel, window: &Window) {
        let page = self.host.tabs.styles.page;
        if page > 0 || panel.more {
            let mut row = kit::row();
            if page > 0 {
                row = row.child(self.button(
                    Command::Previous,
                    l::PREVIOUS,
                    Kind::Quiet,
                    Action::Page(page - 1),
                ));
            }
            if panel.more {
                row = row.child(self.button(
                    Command::Next,
                    l::NEXT,
                    Kind::Quiet,
                    Action::Page(page + 1),
                ));
            }
            self.push(row);
        }
        let mut start = 0;
        while start < panel.tiles.len() {
            let group = panel.tiles[start].group;
            let ground = kit::well(self.p);
            let count = panel.tiles[start..]
                .iter()
                .take_while(|t| t.group == group)
                .count();
            for (row_index, tiles) in panel.tiles[start..start + count].chunks(3).enumerate() {
                let mut row = div().flex().gap(px(kit::INSET)).flex_none().h(px(85.));
                for tile in tiles {
                    let pick = tile.id.reference().cloned().map_or(
                        Action::Part(self.host.tabs.styles.last_edit.unwrap_or(Part::Table)),
                        |r| Action::Apply(Intent::Pick(r)),
                    );
                    let face = self
                        .keyed(
                            Key::Tile(tile.id.clone(), false),
                            l::CHOICE,
                            if tile.selected {
                                Kind::Selected
                            } else {
                                Kind::Quiet
                            },
                            pick,
                        )
                        .flex_col()
                        .justify_start()
                        .gap(px(4.))
                        .h(px(85.))
                        .font_weight(FontWeight::NORMAL)
                        .when(tile.selected, |e| e.text_color(rgb(kit::chosen(self.p))))
                        .w_full()
                        .min_w_0()
                        .px_0()
                        .aria_label(tile.name.clone())
                        .aria_toggled(toggled(tile.selected))
                        .child(
                            div()
                                .rounded(px(kit::INNER))
                                .bg(rgb(kit::preview_ground(self.p)))
                                .w_full()
                                .h(px(60.))
                                .child(kit::preview::table(&tile.style, self.p)),
                        )
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .child(tile.name.clone()),
                        );
                    // Each button blocks the ancestor hitbox. Listen on both
                    // siblings and ignore a late leave from the other sibling.
                    let cx = self.cx;
                    let epoch = self.host.tabs.styles.epoch;
                    let hover = |menu: bool| {
                        let id = tile.id.clone();
                        cx.listener(move |host, on: &bool, _, cx| {
                            let slot = &mut host.tabs.styles.tile_hover;
                            if host.tabs.styles.epoch != epoch {
                                return;
                            }
                            let before = slot.clone();
                            update_tile_hover(slot, (id.clone(), menu), *on);
                            if *slot != before {
                                cx.notify();
                            }
                        })
                    };
                    let face = face.when(!self.passive, |e| e.on_hover(hover(false)));
                    let state = &self.host.tabs.styles;
                    let focused = self.host.tab_navigation && state.stops.iter().any(|stop| {
                        let same =
                            matches!(&stop.key, Key::Tile(reference, _) if reference == &tile.id);
                        same && stop.focus.is_focused(window)
                    });
                    let show_options = self.touch && tile.selected
                        || focused
                        || state
                            .tile_hover
                            .as_ref()
                            .is_some_and(|(id, _)| id == &tile.id)
                        || matches!(&state.question, Some(Question::Options(id)) if id == &tile.id);
                    let menu = self
                        .keyed(
                            Key::Tile(tile.id.clone(), true),
                            l::OPTIONS,
                            Kind::Quiet,
                            Action::Ask(Question::Options(tile.id.clone()), String::new()),
                        )
                        .aria_label(l::options(&tile.name))
                        .absolute()
                        .right(px(kit::GROUP_PAD))
                        .top(px(kit::GROUP_PAD))
                        .size(px(24.))
                        .min_h_0()
                        .min_w_0()
                        .px_0()
                        .bg(rgb(kit::ground(self.p)))
                        .child(crate::icon::icon(
                            crate::icon::Icon::More,
                            crate::icon::IconSize::Small,
                            self.p.ink,
                        ))
                        .when(!self.passive, |e| e.on_hover(hover(true)))
                        .when(!show_options, |e| e.opacity(0.));
                    row = row.child(div().relative().flex_1().min_w_0().child(face).child(menu));
                }
                for _ in tiles.len()..3 {
                    row = row.child(div().flex_1());
                }
                // Keep one continuous well but scroll by physical row. A
                // user's saved group can be taller than the entire viewport.
                let first = row_index == 0;
                let last = (row_index + 1) * 3 >= count;
                let strip = div()
                    .flex()
                    .flex_col()
                    .bg(rgb(ground))
                    .relative()
                    .when(kit::contrast(self.p), |e| {
                        e.child(kit::strip_outline(self.p, first, last))
                    })
                    .px(px(kit::GROUP_PAD))
                    .pt(px(if first { kit::GROUP_PAD } else { kit::INSET }))
                    .when(first, |e| {
                        e.rounded_tl(px(kit::GROUP)).rounded_tr(px(kit::GROUP))
                    })
                    .when(last, |e| {
                        e.rounded_bl(px(kit::GROUP))
                            .rounded_br(px(kit::GROUP))
                            .pb(px(kit::GROUP_PAD))
                    })
                    .child(row);
                let mut block = div().flex_none().flex().flex_col();
                if first {
                    block = block
                        .when(!self.rows.is_empty(), |e| e.mt(px(16.)))
                        .gap(px(4.))
                        .child(
                            div()
                                .h(px(24.))
                                .flex()
                                .items_center()
                                .pl(px(4.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(l::tile_group(group)),
                        );
                }
                self.push(block.child(strip));
            }
            start += count;
        }
    }
    fn footer(&mut self, panel: Option<&Panel>, narrow: bool) -> Div {
        let p = self.p;
        let edited = panel.is_some_and(|p| p.edited);
        let own = edited && panel.is_some_and(|p| matches!(p.base, Some(Reference::Custom(_))));
        let can_default = panel.is_some_and(|p| !matches!(p.scope, Level::All | Level::Plain));
        let mut row = div().flex().gap(px(8.)).h(px(32.));
        let secondary = |button: Stateful<Div>| {
            button
                .flex_1()
                .min_w_0()
                .px_0()
                .h(px(32.))
                .bg(rgb(kit::secondary(p)))
                .map(|e| kit::outlined(e, p))
                .font_weight(FontWeight::SEMIBOLD)
        };
        if own {
            row = row.child(
                secondary(self.button(
                    Command::Save,
                    l::SAVE,
                    Kind::InlineAffirmative,
                    Action::Apply(Intent::Update),
                ))
                .aria_label(l::UPDATE),
            );
        }
        row = row
            .child(secondary(self.button(
                Command::New,
                if own || narrow { l::NEW_SHORT } else { l::NEW },
                if edited {
                    Kind::InlineAffirmative
                } else {
                    Kind::Disabled
                },
                Action::Ask(Question::Name, l::MY_STYLE.into()),
            )))
            .child(secondary(self.button(
                Command::Default,
                l::DEFAULT,
                if can_default {
                    Kind::InlineAffirmative
                } else {
                    Kind::Disabled
                },
                Action::Ask(Question::Default, String::new()),
            )));
        let done = self
            .button(Command::Done, l::DONE, Kind::Affirmative, Action::Close)
            .h(px(32.))
            .font_weight(FontWeight::SEMIBOLD);
        let base = div()
            .flex()
            .flex_col()
            .flex_none()
            .p(px(8.))
            .gap(px(8.))
            .rounded_bl(px(16.))
            .rounded_br(px(16.))
            .bg(rgb(kit::well(p)));
        if narrow {
            base.child(row.child(done.flex_1().min_w_0().px_0()))
        } else {
            base.child(row).child(done.w_full())
        }
    }
}
fn inheritance(level: Level) -> Option<&'static str> {
    match level {
        Level::File => Some(l::INHERIT),
        Level::Type => Some(l::CLEAR_TYPE),
        Level::All => Some(l::CLEAR_ALL),
        Level::Plain => None,
    }
}

fn toggled(value: bool) -> Toggled {
    if value { Toggled::True } else { Toggled::False }
}

fn update_tile_hover(slot: &mut Option<(TileId, bool)>, target: (TileId, bool), entered: bool) {
    if entered {
        *slot = Some(target);
    } else if *slot == Some(target) {
        *slot = None;
    }
}

fn viewport_shrank(
    old: Option<gpui::Size<gpui::Pixels>>,
    current: gpui::Size<gpui::Pixels>,
) -> bool {
    old.is_some_and(|old| current.height < old.height || current.width < old.width)
}

fn reveal_row(previous: Option<usize>, current: Option<usize>, alert_added: bool) -> Option<usize> {
    current.filter(|row| alert_added || previous.is_some_and(|old| old != *row))
}

#[cfg(test)]
mod tests {
    use super::{TileId, reveal_row, update_tile_hover, viewport_shrank};
    use gpui::{px, size};

    #[test]
    fn updates_are_quiet_but_failures_have_an_announcement_value() {
        use gpui::accesskit::{Live, Node, Role};
        let mut group = Node::new(Role::Group);
        super::describe_update(&mut group);
        assert!(group.is_busy());
        assert_eq!(group.description(), Some(super::l::UPDATING));
        assert_eq!(group.live(), None);
        let mut alert = Node::new(Role::Alert);
        super::describe_error(&mut alert, super::l::FAIL);
        assert_eq!(alert.value(), Some(super::l::FAIL));
        assert_eq!(alert.live(), Some(Live::Assertive));
    }

    #[test]
    fn font_keys_survive_filtering_and_distinguish_installed_names() {
        use super::{Font, Key, Role};
        let key = |font| Key::FontEntry(Some(Role::Row), Some(font));
        assert!(key(Font::Serif) != key(Font::Family("Serif".into())));
        assert!(key(Font::Family("A".into())) != key(Font::Family("B".into())));
    }

    #[test]
    fn nested_faces_share_their_parent_corner_centers() {
        use super::{GroupId, Key, OptionId, Part, kit};
        let tile = Key::Tile(TileId::Edited, false).radius();
        assert_eq!(kit::GROUP, kit::GROUP_PAD + tile);
        assert_eq!(tile, crate::controls::BUTTON_BORDER + kit::INNER);
        assert_eq!(
            tile,
            kit::GROUP_PAD + Key::Tile(TileId::Edited, true).radius()
        );
        for label in [
            GroupId::DefaultFor,
            GroupId::Style,
            GroupId::Space,
            GroupId::Weight,
        ] {
            let face = Key::Choice(Part::Table, None, label, OptionId::Value(0)).radius();
            assert_eq!(kit::CONTROL, kit::INSET + face);
        }
    }

    #[test]
    fn both_tile_buttons_target_the_same_options_anchor() {
        use super::Key;
        for menu in [false, true] {
            assert!(
                Key::Tile(TileId::Edited, menu).options_key()
                    == Some(Key::Tile(TileId::Edited, true))
            );
        }
        assert!(Key::Field.options_key().is_none());
    }

    #[test]
    fn retiring_discard_returns_only_live_menu_focus() {
        use super::{Command, Key, retiring_menu_focus};
        let discard = Key::Menu(Command::Discard);
        assert!(retiring_menu_focus(true, Some(&discard)));
        assert!(!retiring_menu_focus(false, Some(&discard)));
        assert!(!retiring_menu_focus(true, None));
        assert!(!retiring_menu_focus(
            true,
            Some(&Key::Button(Command::Done))
        ));
        assert!(!retiring_menu_focus(
            true,
            Some(&Key::Tile(TileId::Edited, true))
        ));
    }

    #[test]
    fn tile_hover_survives_crossing_onto_options() {
        let mut slot = None;
        update_tile_hover(&mut slot, (TileId::Edited, false), true);
        assert!(slot == Some((TileId::Edited, false)));
        update_tile_hover(&mut slot, (TileId::Edited, true), true);
        update_tile_hover(&mut slot, (TileId::Edited, false), false);
        assert!(slot == Some((TileId::Edited, true)));
        update_tile_hover(&mut slot, (TileId::Edited, true), false);
        assert!(slot.is_none());
    }
    #[test]
    fn unchanged_row_is_revealed_only_on_shrink() {
        let large = size(px(740.), px(800.));
        let short = size(px(740.), px(660.));
        let small = size(px(430.), px(660.));
        for (old, new, expected) in [
            (large, short, Some(8)),
            (short, small, Some(8)),
            (small, small, None),
            (small, large, None),
        ] {
            assert_eq!(
                reveal_row(Some(8), Some(8), viewport_shrank(Some(old), new)),
                expected
            );
        }
    }

    #[test]
    fn retained_focus_reveals_once_on_insert_removal_or_alert() {
        assert_eq!(reveal_row(Some(8), Some(9), false), Some(9));
        assert_eq!(reveal_row(Some(9), Some(9), false), None);
        assert_eq!(reveal_row(Some(9), Some(8), false), Some(8));
        assert_eq!(reveal_row(Some(8), Some(8), true), Some(8));
        assert_eq!(reveal_row(None, None, true), None);
    }
}
