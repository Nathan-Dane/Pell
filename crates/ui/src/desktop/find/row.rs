//! The shared search face and desktop controls over the document plane.
use super::{Action, Direction, Host, TextField, labels};
use crate::{
    ButtonKind, Palette, button,
    field::search,
    icon::{IconSize, icon},
    modal,
};
use gpui::{
    Context, Div, Entity, FocusHandle, Role, Stateful, Window, accesskit, div, prelude::*, px, rgb,
};
use pell_design::placement::{
    browser::{self, Area, LocationRow},
    find::{self, Placement},
};
use pell_views::{
    presentation::{field, find::Hits},
    surface::Display,
    tool::Tool,
};

pub(super) struct Row {
    pub(super) field: Entity<TextField>,
    buttons: [FocusHandle; 3],
    pub(super) table_cover: Option<Area>,
    _focus: gpui::Subscription,
    _blur: gpui::Subscription,
}

impl Row {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Host>) -> Self {
        let model = field::Field::new("", field::MAX_BYTES).expect("empty query");
        let field = cx.new(|cx| search::input(model, window, cx));
        cx.subscribe_in(&field, window, Host::find_event).detach();
        let focus = field.read(cx).focus().clone();
        let claim = cx.on_focus(&focus, window, |host, window, cx| {
            if host.find_focused(window, cx) && !host.find_blocked() {
                host.claim_find_focus();
            }
        });
        let blur = cx.on_blur(&focus, window, |host, _, _| host.interrupt_find());
        Self {
            _focus: claim,
            _blur: blur,
            table_cover: None,
            field,
            buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        }
    }
}

pub(crate) struct Prepared {
    fit: Placement,
    status: Option<String>,
    can_step: bool,
}

const LINE: f32 = 16.;

// Document details owns usize::MAX. Menu rows count up from zero.
fn button_slot(index: usize) -> usize {
    usize::MAX - 1 - index
}

fn waiting_status(display: Option<Display>, ready: bool, index: &'static str) -> &'static str {
    match display {
        None | Some(Display::Bytes) => labels::UNAVAILABLE,
        Some(Display::Table) if !ready => index,
        Some(_) => labels::SEARCHING,
    }
}

fn status_node(message: Option<&str>) -> Stateful<Div> {
    div()
        .id("document-find-status")
        .role(Role::Status)
        .when_some(message, |node, text| {
            if cfg!(target_os = "macos") {
                node.aria_value(text.to_owned())
            } else {
                node.aria_label(text.to_owned())
            }
        })
        .a11y_synthetic_children(|b| polite(b.parent_node()))
}

fn polite(node: &mut accesskit::Node) {
    node.set_live(accesskit::Live::Polite);
}

fn width(window: &Window, text: &str) -> f32 {
    let run = window.text_style().to_run(text.len());
    window
        .text_system()
        .shape_line(text.to_owned().into(), px(search::TEXT_SIZE), &[run], None)
        .width
        .ceil()
        .into()
}

fn face<E: Styled>(element: E, area: Area, panel: Area) -> E {
    element
        .absolute()
        .left(px(area.left - panel.left))
        .top(px(area.top - panel.top))
        .w(px(area.width))
        .h(px(area.height))
}

pub(super) fn panel_top(panel: Area, hit: Option<Area>, height: f32) -> f32 {
    // When the document cannot scroll further (notably a pinned heading),
    // move the entire island below the match, including a wrapped status.
    if let Some(hit) = hit
        && hit.left < panel.right()
        && hit.right() > panel.left
        && hit.top < panel.bottom()
        && hit.bottom() > panel.top
    {
        return (hit.bottom() + pell_design::ISLAND_INSET)
            .min(height - panel.height)
            .max(panel.top);
    }
    panel.top
}

impl Host {
    pub(crate) fn find_button_focused(&self, window: &Window) -> bool {
        self.tabs
            .find
            .row
            .as_ref()
            .is_some_and(|row| row.buttons.iter().any(|button| button.is_focused(window)))
    }

    pub(super) fn find_placement(
        &self,
        status: Option<&str>,
        window: &Window,
    ) -> Option<Placement> {
        let size = window.viewport_size();
        let client = (size.width.as_f32(), size.height.as_f32());
        let search = browser::place(client, 0., browser::DEFAULT_WIDTH)
            .contents(LocationRow::Hidden, false)
            .search;
        let input = find::Input {
            client,
            pane: self.document_pane(window),
            header_bottom: self.chrome(window).depth.as_f32(),
            query_min: 140.,
            query_preferred: search.field.width,
            query_height: search.field.height,
            status_width: status.map(|s| width(window, s) + 2.),
        };
        find::place(input, |available| {
            let Some(text) = status else { return 0. };
            let run = window.text_style().to_run(text.len());
            window
                .text_system()
                .shape_text(
                    text.to_owned().into(),
                    px(search::TEXT_SIZE),
                    &[run],
                    Some(px(available)),
                    None,
                )
                .expect("shape Find status")
                .iter()
                .map(|line| line.size(px(LINE)).height.as_f32())
                .sum()
        })
    }

    pub(crate) fn prepare_find(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Prepared> {
        self.editor.find = None;
        self.editor.find_cover = None;
        self.editor.find_hit = None;
        self.tabs.find.row.as_mut()?.table_cover = None;
        let episode = self.tabs.find.episode.as_ref()?;
        if self.find_blocked() {
            return None;
        }
        let mut selected = false;
        let mut can_step = false;
        let status = if episode.find.query().is_empty() {
            None
        } else if let Some((reply, live)) = episode.validated(&self.sessions) {
            let current = reply.current(&live.position).ok().flatten();
            selected = current.is_some();
            can_step = match reply.hits() {
                Hits::Text(ranges) => !ranges.is_empty(),
                Hits::Cells(cells) => !cells.is_empty(),
            };
            Some(labels::status(reply.hits(), current, reply.hidden_rows()))
        } else {
            let display = self
                .sessions
                .active()
                .zip(self.sessions.active_id())
                .and_then(|(screen, open)| labels::target(screen, open))
                .map(|key| key.display);
            Some(
                waiting_status(display, episode.observed.is_some(), self.rebuild.label())
                    .to_owned(),
            )
        };
        let Some(fit) = self.find_placement(status.as_deref(), window) else {
            let owner = self.tabs.find.row.as_ref()?.field.entity_id();
            cx.defer_in(window, move |host, window, cx| {
                if !host.find_blocked()
                    && host
                        .tabs
                        .find
                        .row
                        .as_ref()
                        .is_some_and(|r| r.field.entity_id() == owner)
                    && host.find_placement(status.as_deref(), window).is_none()
                {
                    host.file_failure = Some(labels::TOO_SMALL);
                    let restore = host.find_focused(window, cx) || host.find_button_focused(window);
                    host.dismiss_find(restore, window, cx);
                }
            });
            return None;
        };
        if !self.find_composing(cx) {
            let cover = selected.then_some(fit.reveal_exclusion);
            if self.table_surface().is_some() {
                self.tabs.find.row.as_mut()?.table_cover = cover;
            } else {
                self.editor.find = Some(Host::find_paint);
                self.editor.find_cover = cover;
            }
        }
        Some(Prepared {
            fit,
            status,
            can_step,
        })
    }

    pub(crate) fn find_row(
        &self,
        prepared: Option<Prepared>,
        p: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let Prepared {
            fit,
            status,
            can_step,
        } = prepared?;
        let row = self.tabs.find.row.as_ref()?;
        let panel = fit.reveal_exclusion;
        let hit = self
            .editor
            .find_hit
            .or_else(|| row.table_cover.and_then(|_| self.grid_find_hit(window)));
        let top = panel_top(panel, hit, window.viewport_size().height.as_f32());
        let search = search::Search {
            id: "document-find",
            label: labels::QUERY,
            hint: Tool::Find.label(),
            fit: search::Fit::standard(),
        };
        // A direct press must settle a draft before the query can acquire
        // focus. Blurring the grid during submission cancels its checked edit.
        let live = !self.find_cell_active() && !self.source_marked();
        let query = search.face(&row.field, live, p, cx).when(!live, |query| {
            query.on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|host, _, window, cx| {
                    window.prevent_default();
                    host.open_find(window, cx);
                    cx.stop_propagation();
                }),
            )
        });
        let mut island = self
            .local
            .layer
            .shell(p)
            .absolute()
            .left(px(panel.left))
            .top(px(top))
            .w(px(panel.width))
            .h(px(panel.height))
            .block_mouse_except_scroll()
            .child(face(query, fit.query, panel));
        let message = status_node(status.as_deref())
            .text_size(px(search::TEXT_SIZE))
            .line_height(px(LINE))
            .text_color(rgb(p.quiet));
        island = island.child(match (fit.status, status) {
            (Some(area), Some(text)) => {
                face(message, area, panel).child(gpui::Text::new_inaccessible(text.into()))
            }
            _ => message.absolute().w(px(0.)).h(px(0.)),
        });
        let actions = [
            (
                fit.previous,
                Tool::PreviousMatch,
                Action::Step(Direction::Previous),
            ),
            (fit.next, Tool::NextMatch, Action::Step(Direction::Next)),
            (fit.close, Tool::CloseFind, Action::Close),
        ];
        for (i, (area, tool, action)) in actions.into_iter().enumerate() {
            let enabled = can_step || action == Action::Close;
            let kind = if enabled {
                ButtonKind::Quiet
            } else {
                ButtonKind::Disabled
            };
            let control = button(self.tab_navigation, cx, p, ("find", i), tool.label(), kind)
                .px_0()
                .child(icon(
                    tool.icon(),
                    IconSize::Medium,
                    if enabled { p.ink } else { p.quiet },
                ));
            let control = face(control, area, panel);
            if !enabled {
                island = island.child(control);
                continue;
            }
            let owner = row.field.entity_id();
            let epoch = self.tabs.epoch();
            let activate = move |host: &mut Host, window: &mut Window, cx: &mut Context<Host>| {
                if host.tabs.epoch() != epoch
                    || host
                        .tabs
                        .find
                        .row
                        .as_ref()
                        .is_none_or(|r| r.field.entity_id() != owner)
                    || host.find_blocked()
                    || !window.is_window_active()
                    || host.find_composing(cx)
                {
                    return;
                }
                match action {
                    Action::Step(direction) => host.step_find(direction, window, cx),
                    Action::Close => host.close_find(window, cx),
                    Action::Open => unreachable!(),
                }
            };
            let host = cx.weak_entity();
            let control = control.on_a11y_action(accesskit::Action::Click, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| activate(host, window, cx));
            });
            island = island.child(self.guarded_toggle(
                control,
                modal::Target::Desktop(epoch, button_slot(i)),
                &row.buttons[i],
                cx,
                move |host, _, window, cx| activate(host, window, cx),
            ));
        }
        Some(island)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Element;

    #[test]
    fn one_polite_status_survives_empty_and_changed_counts() {
        let render = |text: Option<&str>| {
            let face = status_node(text);
            assert_eq!(face.a11y_role(), Some(Role::Status));
            let mut node = accesskit::Node::new(Role::Status);
            face.write_a11y_info(&mut node);
            polite(&mut node);
            assert_eq!(node.live(), Some(accesskit::Live::Polite));
            let mac = cfg!(target_os = "macos");
            assert_eq!(node.value(), text.filter(|_| mac));
            assert_eq!(node.label(), text.filter(|_| !mac));
            (Element::id(&face).expect("status"), node)
        };
        let empty = render(None);
        let first = render(Some("1 of 2"));
        assert_eq!(empty.0, first.0);
        assert_eq!(first, render(Some("1 of 2")));
        assert_ne!(first.1, render(Some("2 of 2")).1);
    }

    #[test]
    fn unavailable_index_does_not_announce_an_active_scan() {
        use pell_views::commands::{LOADING, UNAVAILABLE};
        let table = Some(Display::Table);
        assert_eq!(waiting_status(table, false, LOADING), LOADING);
        assert_eq!(waiting_status(table, false, UNAVAILABLE), UNAVAILABLE);
        assert_eq!(waiting_status(table, true, UNAVAILABLE), labels::SEARCHING);
        assert_eq!(waiting_status(None, false, LOADING), labels::UNAVAILABLE);
    }

    #[test]
    fn find_buttons_avoid_the_document_details_press() {
        let slots = [0, 1, 2].map(button_slot);
        assert!(!slots.contains(&usize::MAX));
        assert!(slots[0] > slots[1] && slots[1] > slots[2]);
    }
}
