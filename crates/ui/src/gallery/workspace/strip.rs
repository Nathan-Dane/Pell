use super::{Action, Key, Press, Scene, Workspace};
use crate::gallery::patterns::reveal_control;
use crate::{Palette, controls, island, surfaces};
use gpui::{
    Context, Div, FontWeight, KeyDownEvent, Pixels, Render, Role, Size, Stateful, Window, div,
    prelude::*, px, rgb,
};
use pell_design::{CONTROL_HEIGHT, LABEL_SIZE, appearance::SurfaceRole, placement::tabs};
use pell_views::presentation::gallery_documents::{
    self as docs, Decision, DocumentId, Placement, Row, View,
};
use std::cell::Cell;

const GAP: f32 = 4.;
const MIN_LABEL: f32 = 52.;
const MAX_LABEL: f32 = 160.;
const LABEL_INSETS: f32 = 2. * (controls::BUTTON_PADDING + 2.);
// Room for the modified dot and its separation from the label.
const MODIFIED_WIDTH: f32 = 14.;
const OVERFLOW_HEADER_GAP: f32 = 2.;

fn overflow_rows_height(card: Pixels, inset: f32) -> Pixels {
    (card - px(2. * inset + CONTROL_HEIGHT + OVERFLOW_HEADER_GAP)).max(px(0.))
}

pub(super) struct Strip {
    pub(super) fit: tabs::Fit,
    widths: Vec<f32>,
    inset: f32,
    active: usize,
}

impl Strip {
    pub(super) fn measure(view: &View<'_>, p: Palette, room: Pixels, window: &Window) -> Self {
        let inset = crate::surfaces::recipe(p, SurfaceRole::Island)
            .geometry
            .inset;
        let active = view
            .rows()
            .iter()
            .position(|row| Some(row.id) == view.active())
            .unwrap_or(view.rows().len());
        let widths = view
            .rows()
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let label = row.title;
                let mut run = window.text_style().to_run(label.len());
                run.font.weight = FontWeight::NORMAL;
                let width = window
                    .text_system()
                    .shape_line(label.into(), px(LABEL_SIZE), &[run], None)
                    .width
                    .ceil();
                let modified = if row.modified { MODIFIED_WIDTH } else { 0. };
                let label = (f32::from(width) + LABEL_INSETS + modified).max(MIN_LABEL);
                if index == active {
                    label + CONTROL_HEIGHT
                } else {
                    label
                }
            })
            .collect::<Vec<_>>();
        let fit = tabs::fit(
            &widths,
            active,
            MIN_LABEL + CONTROL_HEIGHT,
            f32::from(room) - 2. * inset,
            GAP,
            CONTROL_HEIGHT + GAP,
        );
        Self {
            fit,
            widths,
            inset,
            active,
        }
    }

    pub(super) fn height(&self) -> Pixels {
        if self.fit == tabs::Fit::Hidden {
            px(0.)
        } else {
            px(CONTROL_HEIGHT + 2. * self.inset)
        }
    }

    pub(super) fn contains(&self, rows: &[Row], id: DocumentId) -> bool {
        matches!(&self.fit, tabs::Fit::Visible { tabs, .. } if rows[tabs.clone()].iter().any(|row| row.id == id))
    }

    pub(super) fn overflow(&self) -> bool {
        matches!(
            self.fit,
            tabs::Fit::OverflowOnly | tabs::Fit::Visible { overflow: true, .. }
        )
    }

    fn tab_width(&self, index: usize, active_width: f32) -> f32 {
        if index == self.active {
            active_width
        } else {
            self.widths[index]
        }
    }

    fn width(&self) -> Pixels {
        let inner = match &self.fit {
            tabs::Fit::Hidden => return px(0.),
            tabs::Fit::OverflowOnly => CONTROL_HEIGHT,
            tabs::Fit::Visible {
                tabs,
                active_width,
                overflow,
            } => {
                let tabs_width = tabs
                    .clone()
                    .map(|index| self.tab_width(index, *active_width))
                    .sum::<f32>();
                tabs_width
                    + GAP * (tabs.len() - 1) as f32
                    + if *overflow { CONTROL_HEIGHT + GAP } else { 0. }
            }
        };
        px(inner + 2. * self.inset)
    }

    pub(super) fn overflow_trailing(&self, edge: Pixels, room: Pixels) -> Option<Pixels> {
        self.overflow()
            .then(|| edge + 0.5 * (room + self.width()) - px(self.inset))
    }

    pub(super) fn render(&self, ui: &Scene<'_, '_>, view: &View<'_>, window: &Window) -> Div {
        if self.fit == tabs::Fit::Hidden {
            return div();
        }
        let mut row = island(ui.p).flex_nowrap().gap(px(GAP));
        if let tabs::Fit::Visible {
            tabs, active_width, ..
        } = &self.fit
        {
            for index in tabs.clone() {
                let item = view.rows()[index];
                let width = self.tab_width(index, *active_width);
                row = row.child(ui.tab(view, index, item, width, window));
            }
        }
        if self.overflow() {
            let action = if ui.scene.overflow {
                Action::DismissOverflow
            } else {
                Action::OpenOverflow
            };
            row = row.child(
                ui.button(
                    Key::Overflow,
                    docs::OPEN_DOCUMENTS,
                    controls::ButtonKind::Quiet,
                    action,
                )
                .aria_expanded(ui.scene.overflow)
                .w(px(CONTROL_HEIGHT))
                .flex_none()
                .child("…"),
            );
        }
        div().flex().justify_center().child(
            div()
                .id("document-tabs")
                .w(self.width())
                .flex_none()
                .role(Role::TabList)
                .aria_label(docs::OPEN_DOCUMENTS)
                .child(row),
        )
    }
}

#[test]
fn overflow_anchor_is_the_centered_strip_edge_inside_its_inset() {
    let strip = Strip {
        fit: tabs::Fit::Visible {
            tabs: 0..2,
            active_width: 120.,
            overflow: true,
        },
        widths: vec![120., 90., 240.],
        inset: 4.,
        active: 0,
    };
    assert_eq!(strip.width(), px(258.));
    assert_eq!(strip.overflow_trailing(px(16.), px(400.)), Some(px(341.)));
}

impl Scene<'_, '_> {
    fn tab(&self, view: &View<'_>, index: usize, row: Row, width: f32, window: &Window) -> Div {
        let selected = view.active() == Some(row.id);
        let kind = if selected {
            controls::ButtonKind::Selected
        } else {
            controls::ButtonKind::Quiet
        };
        let epoch = self.scene.epoch;
        let key = Key::Tab(row.id);
        let earlier = view.move_earlier(row.id);
        let later = view.move_later(row.id);
        let close = view.close(row.id);
        let keyboard_close = close.clone();
        let switch = |row: &Row| Action::Switch(row.id, view.switch(row.id));
        let previous = index.checked_sub(1).map(|i| switch(&view.rows()[i]));
        let next = view.rows().get(index + 1).map(switch);
        let earlier = earlier.map(Action::Decide);
        let later = later.map(Action::Decide);
        let keyboard_close = keyboard_close.map(Action::Decide);
        let select = self
            .button(key, docs::OPEN_DOCUMENTS, kind, switch(&row))
            .role(Role::Tab)
            .aria_label(row.accessible_name())
            .aria_selected(selected)
            .aria_keyshortcuts("Alt+ArrowLeft Alt+ArrowRight Delete")
            .font_weight(FontWeight::NORMAL)
            .min_w_0()
            .flex_none()
            .w(px(width - if selected { CONTROL_HEIGHT } else { 0. }))
            .justify_start()
            .gap_0()
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .when(selected, |label| label.truncate())
                    .child(row.title),
            )
            .when(row.modified, |label| {
                label.child(
                    div()
                        .flex_none()
                        .w(px(MODIFIED_WIDTH))
                        .text_center()
                        .child("•"),
                )
            });
        if self.scene.overflow {
            return self.tab_frame(row, width, select, close.filter(|_| selected));
        }
        let p = self.p;
        let select = select
            .tooltip(move |_, cx| cx.new(|_| TabHint(row, p)).into())
            .on_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, cx| {
                        if !host
                            .workspace
                            .as_ref()
                            .is_some_and(|scene| scene.accepts(epoch, key))
                        {
                            return;
                        }
                        let stroke = &event.keystroke;
                        let mods = stroke.modifiers;
                        let alt_only = mods.alt
                            && !mods.control
                            && !mods.platform
                            && !mods.shift
                            && !mods.function;
                        let action = match stroke.key.as_str() {
                            "left" if alt_only => &earlier,
                            "right" if alt_only => &later,
                            "left" if !mods.modified() => &previous,
                            "right" if !mods.modified() => &next,
                            "delete" if !mods.modified() => &keyboard_close,
                            _ => return,
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        if !event.is_held
                            && let Some(action) = action
                        {
                            host.tab_navigation = true;
                            host.workspace_action(epoch, key, action.clone(), window, cx);
                        }
                    }),
            );
        let drag = Drag::capture(self.scene, view, index, row, self.p, window);
        let host = self.cx.weak_entity();
        let drop_fill = crate::surfaces::color(self.p.theme.control(kind).hover);
        let select = select
            .on_mouse_move(
                self.cx
                    .listener(|host, event: &gpui::MouseMoveEvent, window, cx| {
                        // A release outside the window may arrive first as an
                        // unpressed move over the next potential drop target.
                        if event.pressed_button.is_none()
                            && cx.has_active_drag()
                            && let Some(scene) = &mut host.workspace
                        {
                            scene.interrupt_drag(window, cx);
                            cx.notify();
                        }
                    }),
            )
            .capture_any_mouse_up(self.cx.listener(
                |host, event: &gpui::MouseUpEvent, window, cx| {
                    // GPUI's drop listener accepts any released mouse button.
                    if event.button != gpui::MouseButton::Left
                        && cx.has_active_drag()
                        && let Some(scene) = &mut host.workspace
                    {
                        scene.interrupt_drag(window, cx);
                        cx.notify();
                    }
                },
            ))
            .on_drag(drag, move |drag, _, window, cx| {
                let started = host.upgrade().is_some_and(|host| {
                    host.read(cx).workspace.as_ref().is_some_and(|scene| {
                        drag.current(scene, window)
                            && scene.press
                                == Some(Press {
                                    epoch,
                                    key,
                                    button: None,
                                })
                    })
                });
                drag.started.set(started);
                cx.new(|_| Preview(started.then(|| drag.label.clone()), drag.palette))
            })
            .drag_over::<Drag>(move |style, drag, _, _| {
                if drag.started.get() && drag.targets.iter().any(|(target, _)| *target == row.id) {
                    style.bg(drop_fill)
                } else {
                    style
                }
            })
            .on_drop(self.cx.listener(move |host, drag: &Drag, window, cx| {
                let Some(scene) = &host.workspace else { return };
                if let Some(decision) = drag.decision(scene, row.id, window) {
                    host.workspace_action(epoch, key, Action::Decide(decision), window, cx);
                }
            }));
        self.tab_frame(row, width, select, close.filter(|_| selected))
    }

    fn tab_frame(
        &self,
        row: Row,
        width: f32,
        select: Stateful<Div>,
        close: Option<Decision>,
    ) -> Div {
        div()
            .flex()
            .flex_none()
            .w(px(width))
            .child(select)
            .children(close.map(|decision| self.close(Key::TabClose(row.id), row, decision)))
    }

    pub(super) fn overflow(
        &self,
        view: &View<'_>,
        left: Pixels,
        top: Pixels,
        width: Pixels,
        height: Pixels,
    ) -> Stateful<Div> {
        let dismiss = self
            .button(
                Key::Dismiss,
                docs::DISMISS_OVERFLOW,
                controls::ButtonKind::Quiet,
                Action::DismissOverflow,
            )
            .w(px(CONTROL_HEIGHT))
            .flex_none()
            .child("×");
        let scroll = &self.scene.scroll;
        let rows = self.collection_rows(view, scroll, false);
        let recipe = surfaces::recipe(self.p, SurfaceRole::Menu);
        let inset = recipe.geometry.inset;
        let title = docs::open_documents_title(view.rows().len());
        surfaces::paint(div().id("workspace-overflow"), recipe)
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .max_h(height)
            .role(Role::Dialog)
            .aria_label(title.clone())
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .block_mouse_except_scroll()
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(OVERFLOW_HEADER_GAP))
            .p(px(inset))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .h(px(CONTROL_HEIGHT))
                    .flex_none()
                    .child(
                        div()
                            .id("overflow-title")
                            .role(Role::Heading)
                            .aria_level(1)
                            .px_2()
                            .child(title),
                    )
                    .child(dismiss),
            )
            // Keep Dismiss in the fixed header when focus returns from a
            // scrolled row, including when reverse-tabbing from the first row.
            .child(
                div()
                    .id("workspace-overflow-rows")
                    .min_h_0()
                    .max_h(overflow_rows_height(height, inset))
                    .overflow_y_scroll()
                    .track_scroll(scroll)
                    .child(rows),
            )
    }

    pub(super) fn collection_rows(
        &self,
        view: &View<'_>,
        scroll: &gpui::ScrollHandle,
        files: bool,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(if files { 4. } else { 2. }))
            .children(
                view.rows()
                    .iter()
                    .copied()
                    .map(|row| self.collection_row(view, row, scroll, files)),
            )
    }

    fn collection_row(
        &self,
        view: &View<'_>,
        row: Row,
        scroll: &gpui::ScrollHandle,
        files: bool,
    ) -> Stateful<Div> {
        let active = Some(row.id) == view.active();
        let key = Key::Row(row.id);
        let focus = &self.scene.focus[&key];
        let kind = if active {
            controls::ButtonKind::Selected
        } else {
            controls::ButtonKind::Quiet
        };
        let p = self.p;
        let select = controls::menu_row(
            self.keyboard,
            self.cx,
            self.p,
            "select",
            docs::OPEN_DOCUMENTS,
            kind,
            focus,
        )
        .aria_label(row.accessible_name())
        .aria_selected(active)
        .when(files, |select| {
            select
                .w_full()
                .flex_none()
                .tooltip(move |_, cx| cx.new(|_| TabHint(row, p)).into())
        })
        .when(!files, |select| select.flex_1())
        .justify_start()
        .whitespace_normal()
        .child(
            div()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .when(files, |title| title.line_clamp(2))
                        .child(row.title),
                )
                .child(
                    div()
                        .when(files, |meta| meta.truncate())
                        .text_color(rgb(self.p.quiet))
                        .child(if row.modified {
                            docs::modified_parent(row)
                        } else {
                            row.parent.to_owned()
                        }),
                ),
        );
        let move_button = |key, label: String, glyph: &'static str, decision: Option<Decision>| {
            div()
                .w(px(CONTROL_HEIGHT))
                .flex_none()
                .children(decision.map(|decision| {
                    self.button(
                        key,
                        docs::OPEN_DOCUMENTS,
                        controls::ButtonKind::Quiet,
                        Action::Decide(decision),
                    )
                    .aria_label(label)
                    .w(px(CONTROL_HEIGHT))
                    .flex_none()
                    .child(glyph)
                }))
        };
        let actions = div()
            .flex()
            .flex_none()
            .justify_end()
            .child(move_button(
                Key::Earlier(row.id),
                row.move_earlier_label(),
                "↑",
                view.move_earlier(row.id),
            ))
            .child(move_button(
                Key::Later(row.id),
                row.move_later_label(),
                "↓",
                view.move_later(row.id),
            ))
            .children(
                view.close(row.id)
                    .map(|decision| self.close(Key::Close(row.id), row, decision)),
            );
        let actions = match self.reveal.and_then(|key| action_slot(row.id, key)) {
            Some(index) => reveal_control(actions, index, scroll),
            None => actions,
        };
        // A card can be taller than the viewport even when each control fits.
        // Reveal the selection face or an action, using its own layout bounds.
        div()
            .when(self.reveal == Some(key), |frame| {
                reveal_control(frame, 0, scroll)
            })
            .flex()
            .flex_none()
            .when(files, |row| {
                surfaces::paint(row, surfaces::recipe(self.p, SurfaceRole::Card))
                    .flex_col()
                    .p(px(2.))
            })
            .when(!files, |row| row.items_center())
            .child(self.action(
                select.min_w_0(),
                key,
                Action::Switch(row.id, view.switch(row.id)),
            ))
            .child(actions)
            .id((
                gpui::SharedString::from(format!("collection-row-{:?}", row.id)),
                self.scene.epoch,
            ))
    }
}

fn action_slot(row: DocumentId, key: Key) -> Option<usize> {
    [Key::Earlier(row), Key::Later(row), Key::Close(row)]
        .iter()
        .position(|&action| action == key)
}

#[test]
fn collection_reveal_targets_action_slots_even_when_an_adjacent_move_is_unavailable() {
    let id = DocumentId::HarborNotes;
    assert_eq!(action_slot(id, Key::Row(id)), None);
    assert_eq!(action_slot(id, Key::Earlier(id)), Some(0));
    assert_eq!(action_slot(id, Key::Later(id)), Some(1));
    assert_eq!(action_slot(id, Key::Close(id)), Some(2));
    assert_eq!(action_slot(id, Key::Close(DocumentId::IslandNotes)), None);
}

struct TabHint(Row, Palette);

impl Render for TabHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(self.1.ink))
            .text_color(rgb(self.1.paper))
            .text_size(px(LABEL_SIZE))
            .rounded(px(pell_design::CONTROL_RADIUS))
            .max_w(px(280.))
            .px_2()
            .py_1()
            .child(self.0.accessible_name())
    }
}

#[test]
fn overflow_gives_rows_only_the_space_below_the_fixed_dismiss_header() {
    assert_eq!(overflow_rows_height(px(200.), 5.), px(156.));
    assert_eq!(overflow_rows_height(px(38.), 5.), px(0.));
}

struct Drag {
    label: String,
    palette: Palette,
    stamp: DragStamp,
    started: Cell<bool>,
    targets: Vec<(DocumentId, Decision)>,
}

impl Drag {
    fn capture(
        scene: &Workspace,
        view: &View<'_>,
        from: usize,
        row: Row,
        palette: Palette,
        window: &Window,
    ) -> Self {
        Self {
            label: row.title.to_owned(),
            palette,
            stamp: DragStamp::new(scene, window),
            started: Cell::new(false),
            targets: drop_targets(view, from, row.id),
        }
    }

    fn current(&self, scene: &Workspace, window: &Window) -> bool {
        window.is_window_active() && self.stamp == DragStamp::new(scene, window)
    }

    fn decision(&self, scene: &Workspace, id: DocumentId, window: &Window) -> Option<Decision> {
        if !self.started.get() || !self.current(scene, window) {
            return None;
        }
        self.targets
            .iter()
            .find(|(target, _)| *target == id)
            .map(|(_, decision)| decision.clone())
    }
}

#[derive(Clone, Copy, PartialEq)]
struct DragStamp {
    epoch: usize,
    interruption: usize,
    viewport: Size<Pixels>,
    scale: f32,
}

impl DragStamp {
    fn new(scene: &Workspace, window: &Window) -> Self {
        Self {
            epoch: scene.epoch,
            interruption: scene.drag_epoch,
            viewport: window.viewport_size(),
            scale: window.scale_factor(),
        }
    }
}

fn drop_targets(view: &View<'_>, from: usize, source: DocumentId) -> Vec<(DocumentId, Decision)> {
    view.rows()
        .iter()
        .enumerate()
        .filter_map(|(to, target)| {
            let placement = if to < from {
                Placement::Before
            } else {
                Placement::After
            };
            view.reorder(source, target.id, placement)
                .map(|decision| (target.id, decision))
        })
        .collect()
}

struct Preview(Option<String>, Palette);

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().children(self.0.as_ref().map(|label| {
            island(self.1).max_w(px(MAX_LABEL)).px_2().child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(LABEL_SIZE))
                    .child(label.clone()),
            )
        }))
    }
}

#[test]
fn drop_moves_into_the_target_slot_in_either_direction_and_retires_other_targets() {
    use docs::{Collection, DocumentId::*, Focus, Sample};
    for (target, index) in [(HarborNotes, 0), (Checklist, 4)] {
        let mut collection = Collection::new(Sample::Many);
        let view = collection.view();
        let mut targets = drop_targets(&view, 2, Survey);
        assert!(targets.iter().all(|(id, _)| *id != Survey));
        let target_index = targets
            .iter()
            .position(|(id, _)| *id == target)
            .expect("drop target decision");
        let (_, decision) = targets.remove(target_index);
        assert_eq!(
            collection.activate_with_focus(decision),
            Some(Focus::Row(Survey))
        );
        assert_eq!(collection.view().rows()[index].id, Survey);
        assert_eq!(collection.view().active(), Some(HarborNotes));
        assert!(
            targets
                .into_iter()
                .all(|(_, stale)| !collection.activate(stale))
        );
    }
}
