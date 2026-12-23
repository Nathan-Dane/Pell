use super::{Action, Key, Press, Scene, Workspace};
use crate::gallery::patterns::reveal_control;
use crate::{
    ButtonKind, Palette, controls,
    icon::{Icon, IconSize, LEAD, text_icon, text_lead},
    island, surfaces,
};
use gpui::{
    Context, Div, FontWeight, KeyDownEvent, Pixels, Render, Role, Size, Stateful, Window, div,
    prelude::*, px, rgb,
};
use pell_design::{CONTROL_HEIGHT, LABEL_SIZE, appearance::SurfaceRole, placement::tabs};
use pell_views::presentation::gallery_documents::{
    self as docs, Decision, DocumentId, Placement, Row, View,
};
use pell_views::{file_type::FileType, tool::Tool};
use std::cell::Cell;

const MIN_LABEL: f32 = 52.;
const MAX_LABEL: f32 = 160.;
const TAB_LABEL_SIZE: f32 = 12.;
const TAB_LABEL_WEIGHT: FontWeight = FontWeight(550.);
const TAB_CLOSE_WIDTH: f32 = 24.;
const TAB_CLOSE_INSET: f32 = 3.;
const TAB_CLOSE_BUDGET: f32 = TAB_CLOSE_WIDTH + TAB_CLOSE_INSET;
// Room for the modified dot and its separation from the label.
const MODIFIED_WIDTH: f32 = 14.;
const OVERFLOW_HEADER_HEIGHT: f32 = 22.;
const TAB_ICON_GAP: f32 = 4.;

/// The icon for a document's type, in the color of its name.
pub(super) fn document_icon(row: Row) -> Div {
    text_lead(FileType::of(row.title).icon())
}

#[test]
fn documents_show_the_type_their_name_gives_them() {
    use pell_views::presentation::gallery_documents::{Collection, Sample};
    let documents = Collection::new(Sample::Many);
    let view = documents.view();
    let icon = |id| {
        let row = view.rows().iter().find(|row| row.id == id);
        FileType::of(row.expect("an open document").title).icon()
    };
    assert_eq!(icon(DocumentId::HarborNotes), Icon::File);
    assert_eq!(icon(DocumentId::TideLog), Icon::Table);
    assert_eq!(icon(DocumentId::Inventory), Icon::Table);
}

fn overflow_rows_height(card: Pixels, inset: f32) -> Pixels {
    (card - px(2. * inset + OVERFLOW_HEADER_HEIGHT)).max(px(0.))
}

pub(super) struct Strip {
    pub(super) fit: tabs::Fit,
    widths: Vec<f32>,
    inset: f32,
    active: usize,
    gap: f32,
    overflow_width: f32,
    overflow_gap: f32,
}

fn label_width(text: f32, padding: f32, max_width: f32, modified: bool, icon: bool) -> f32 {
    let modified = if modified { MODIFIED_WIDTH } else { 0. };
    let icon = if icon { LEAD + TAB_ICON_GAP } else { 0. };
    (text + 2. * padding + modified + icon).clamp(MIN_LABEL, max_width)
}

impl Strip {
    pub(super) fn overflow_width(client: Pixels) -> f32 {
        if client <= px(520.) {
            20.
        } else if client <= px(930.) {
            26.
        } else {
            CONTROL_HEIGHT
        }
    }

    pub(super) fn measure(view: &View<'_>, p: Palette, room: Pixels, window: &Window) -> Self {
        let inset = crate::surfaces::recipe(p, SurfaceRole::Island)
            .geometry
            .inset;
        let active = view
            .rows()
            .iter()
            .position(|row| Some(row.id) == view.active())
            .unwrap_or(view.rows().len());
        let compact = window.viewport_size().width <= px(930.);
        let narrow = window.viewport_size().width <= px(520.);
        let gap = if compact { 1. } else { 4. };
        let overflow_width = Self::overflow_width(window.viewport_size().width);
        let overflow_gap = if narrow { 0. } else { 2. };
        let padding = if compact { 4. } else { 6. };
        let max_width = if compact { 119. } else { MAX_LABEL };
        let widths = view
            .rows()
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let label = row.title;
                let mut run = window.text_style().to_run(label.len());
                run.font.weight = TAB_LABEL_WEIGHT;
                let width = window
                    .text_system()
                    .shape_line(label.into(), px(TAB_LABEL_SIZE), &[run], None)
                    .width
                    .ceil();
                let label = label_width(
                    f32::from(width),
                    padding,
                    max_width,
                    row.modified,
                    window.viewport_size().width > px(pell_design::placement::COMPACT_WIDTH),
                );
                if index == active {
                    label + TAB_CLOSE_BUDGET
                } else {
                    label
                }
            })
            .collect::<Vec<_>>();
        let inner_room = f32::from(room) - 2. * inset;
        let fit = if inner_room < overflow_width {
            tabs::Fit::Hidden
        } else {
            tabs::fit(
                &widths,
                active,
                MIN_LABEL + TAB_CLOSE_BUDGET,
                inner_room,
                gap,
                overflow_width + overflow_gap,
            )
        };
        Self {
            fit,
            widths,
            inset,
            active,
            gap,
            overflow_width,
            overflow_gap,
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

    pub(super) fn width(&self) -> Pixels {
        let inner = match &self.fit {
            tabs::Fit::Hidden => return px(0.),
            tabs::Fit::OverflowOnly => self.overflow_width,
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
                    + self.gap * (tabs.len() - 1) as f32
                    + if *overflow {
                        self.overflow_width + self.overflow_gap
                    } else {
                        0.
                    }
            }
        };
        px(inner + 2. * self.inset)
    }

    pub(super) fn active_tab_left(&self, left: Pixels, right: Pixels) -> Pixels {
        let start = left + (right - left - self.width()) / 2. + px(self.inset);
        let tabs::Fit::Visible { tabs, .. } = &self.fit else {
            return start;
        };
        start
            + px((tabs.start..self.active)
                .map(|index| self.widths[index] + self.gap)
                .sum())
    }

    pub(super) fn overflow_trailing(&self, edge: Pixels, room: Pixels) -> Option<Pixels> {
        self.overflow()
            .then(|| edge + 0.5 * (room + self.width()) - px(self.inset))
    }

    pub(super) fn render(&self, ui: &Scene<'_, '_>, view: &View<'_>, window: &Window) -> Div {
        if self.fit == tabs::Fit::Hidden {
            return div();
        }
        let mut tabs_row = div().flex().flex_none().items_center().gap(px(self.gap));
        if let tabs::Fit::Visible {
            tabs, active_width, ..
        } = &self.fit
        {
            for index in tabs.clone() {
                let item = view.rows()[index];
                let width = self.tab_width(index, *active_width);
                tabs_row = tabs_row.child(ui.tab(view, index, item, width, window));
            }
        }
        let mut row = island(ui.p)
            .flex_nowrap()
            .gap(px(self.overflow_gap))
            .overflow_hidden();
        if matches!(&self.fit, tabs::Fit::Visible { .. }) {
            row = row.child(tabs_row);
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
                    docs::OPEN_TABS,
                    controls::ButtonKind::Quiet,
                    action,
                )
                .w(px(self.overflow_width))
                .min_w(px(self.overflow_width))
                .px_0()
                .flex_none()
                .child(text_icon(Icon::ChevronDown, IconSize::Medium)),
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
        gap: 4.,
        overflow_width: 32.,
        overflow_gap: 2.,
    };
    assert_eq!(strip.width(), px(256.));
    assert_eq!(strip.overflow_trailing(px(16.), px(400.)), Some(px(340.)));
}

#[test]
fn active_tab_anchor_counts_only_visible_tabs_before_it() {
    let strip = Strip {
        fit: tabs::Fit::Visible {
            tabs: 1..3,
            active_width: 90.,
            overflow: true,
        },
        widths: vec![180., 120., 150.],
        inset: 4.,
        active: 2,
        gap: 4.,
        overflow_width: 32.,
        overflow_gap: 2.,
    };
    assert_eq!(strip.width(), px(256.));
    assert_eq!(strip.active_tab_left(px(16.), px(416.)), px(216.));
}

#[test]
fn capped_tab_label_keeps_the_close_and_overflow_budgets_in_the_fit() {
    assert_eq!(label_width(500., 4., 119., true, true), 119.);
    assert_eq!(label_width(60., 6., 160., true, false), 86.);
    assert_eq!(label_width(60., 6., 160., true, true), 106.);
    assert_eq!(119. + TAB_CLOSE_BUDGET, 146.);
    assert_eq!(
        tabs::fit(
            &[146., 119.],
            0,
            MIN_LABEL + TAB_CLOSE_BUDGET,
            113.,
            1.,
            20.
        ),
        tabs::Fit::Visible {
            tabs: 0..1,
            active_width: 93.,
            overflow: true
        }
    );
}

impl Scene<'_, '_> {
    fn tab(&self, view: &View<'_>, index: usize, row: Row, width: f32, window: &Window) -> Div {
        let selected = view.active() == Some(row.id);
        let kind = controls::ButtonKind::Quiet;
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
            .font_weight(TAB_LABEL_WEIGHT)
            .min_w_0()
            .flex_none()
            .w(px(width - if selected { TAB_CLOSE_BUDGET } else { 0. }))
            // The kit already reserves two pixels per side for the focus cue.
            .px(px(if window.viewport_size().width <= px(930.) {
                2.
            } else {
                4.
            }))
            .text_size(px(TAB_LABEL_SIZE))
            .justify_start()
            .gap_0()
            .when(selected, |label| {
                label.text_color(surfaces::color(self.p.theme.selected_tab_foreground()))
            })
            .when(
                !selected && self.p.theme.scheme == pell_design::appearance::ColorScheme::Light,
                |label| label.text_color(rgb(self.p.quiet)),
            )
            .when(
                window.viewport_size().width > px(pell_design::placement::COMPACT_WIDTH),
                |label| label.child(document_icon(row).mr(px(TAB_ICON_GAP))),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(row.title),
            )
            .when(row.modified, |label| {
                label.child(
                    div()
                        .flex_none()
                        .w(px(MODIFIED_WIDTH))
                        .flex()
                        .justify_center()
                        .child(text_icon(Icon::Dot, IconSize::Medium)),
                )
            });
        let select = self.context_label(select, key, row.id);
        if !self.scene.accepts(epoch, key) {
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
        let selected = close.is_some();
        div()
            .flex()
            .flex_none()
            .items_center()
            .w(px(width))
            .when(selected, |tab| {
                surfaces::paint(tab, surfaces::recipe(self.p, SurfaceRole::SelectedTab))
                    .pr(px(TAB_CLOSE_INSET))
            })
            .child(select)
            .children(close.map(|decision| {
                self.close(Key::TabClose(row.id), row, decision)
                    .size(px(TAB_CLOSE_WIDTH))
                    .min_w(px(TAB_CLOSE_WIDTH))
                    .min_h(px(TAB_CLOSE_WIDTH))
                    .px_0()
                    .text_color(surfaces::color(self.p.theme.selected_tab_foreground()))
            }))
    }

    pub(super) fn overflow(
        &self,
        view: &View<'_>,
        left: Pixels,
        top: Pixels,
        width: Pixels,
        height: Pixels,
    ) -> Stateful<Div> {
        let scroll = &super::display_scroll(&self.scene.scroll, self.passive);
        let rows = self.collection_rows(view, scroll);
        let recipe = surfaces::recipe(self.p, SurfaceRole::Menu);
        let inset = recipe.geometry.inset;
        let title = docs::OPEN_TABS;
        let dismiss = self
            .button(
                Key::Dismiss,
                docs::DISMISS_OVERFLOW,
                controls::ButtonKind::Quiet,
                Action::DismissOverflow,
            )
            .w_full()
            .h(px(OVERFLOW_HEADER_HEIGHT))
            .min_h(px(OVERFLOW_HEADER_HEIGHT))
            .px(px(6.))
            .justify_start()
            .text_size(px(12.))
            .line_height(px(17.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.p.quiet))
            .aria_keyshortcuts("Escape")
            .flex_none()
            .child(title);
        surfaces::paint(div().id("workspace-overflow"), recipe)
            .absolute()
            .left(left)
            .top(top)
            .w(width)
            .max_h(height)
            .role(Role::Dialog)
            .aria_label(title)
            .a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            .block_mouse_except_scroll()
            .overflow_hidden()
            .flex()
            .flex_col()
            .p(px(inset))
            .child(
                div()
                    .id("overflow-title")
                    .role(Role::Heading)
                    .aria_level(1)
                    .h(px(OVERFLOW_HEADER_HEIGHT))
                    .flex_none()
                    .child(dismiss),
            )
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

    pub(super) fn collection_rows(&self, view: &View<'_>, scroll: &gpui::ScrollHandle) -> Div {
        div().flex().flex_col().flex_none().gap(px(2.)).children(
            view.rows()
                .iter()
                .copied()
                .map(|row| self.collection_row(view, row, scroll, None)),
        )
    }

    pub(super) fn file_row(
        &self,
        view: &View<'_>,
        file: super::library::File,
        scroll: &gpui::ScrollHandle,
    ) -> Div {
        use super::{
            FilesCommand,
            library::{Command, FileStatus},
        };
        let id = file.row.id;
        let status = file.status;
        let target = file.target.clone();
        let row = self.collection_row(view, file.row, scroll, Some(file));
        let row = div()
            .flex()
            .flex_col()
            .flex_none()
            .child(row)
            .children(status.map(|status| {
                match status {
                    FileStatus::Loading(label) => div().text_size(px(12.)).child(label),
                    FileStatus::Failed {
                        message,
                        retry_label,
                    } => div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1()
                        .child(div().text_size(px(12.)).child(message))
                        .child(
                            self.button(
                                Key::FileRetry(id),
                                retry_label,
                                ButtonKind::Quiet,
                                Action::Files(FilesCommand::Run(target, Command::Open)),
                            )
                            .text_color(rgb(self.p.accent))
                            .child(text_lead(Tool::Retry.icon()))
                            .child(retry_label),
                        ),
                }
            }));
        if matches!(self.reveal, Some(Key::Row(target) | Key::Close(target) | Key::FilePin(target) | Key::FileRetry(target)) if target == id)
        {
            reveal_control(div().flex_none().child(row), 0, scroll)
        } else {
            row
        }
    }

    fn collection_row(
        &self,
        view: &View<'_>,
        row: Row,
        scroll: &gpui::ScrollHandle,
        file: Option<super::library::File>,
    ) -> Stateful<Div> {
        let files = file.is_some();
        let active = Some(row.id) == view.active();
        let key = Key::Row(row.id);
        let focus = &self.scene.focus[&key];
        let p = self.p;
        let recovered = row.recovery().is_some();
        let duplicate = if files {
            self.scene.file_state.library.has_duplicate(view, row)
        } else {
            view.rows()
                .iter()
                .any(|other| other.id != row.id && other.title == row.title)
        };
        let mut recipe = surfaces::recipe(p, SurfaceRole::FileRow { active });
        if !files {
            recipe.geometry.radius = surfaces::recipe(p, SurfaceRole::Menu)
                .geometry
                .inner_radius();
            recipe.border = None;
        }
        let select = controls::pointer_focus(
            div()
                .id("select")
                .role(Role::Button)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .capture_key_down(|event, window, _| {
                    if controls::repeated_activation(event) {
                        window.prevent_default();
                    }
                }),
            self.cx,
        )
        .aria_label(row.accessible_name())
        .aria_selected(active)
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .min_h(px(if files { 30. } else { 28. }))
        .border_2()
        .when((files && duplicate) || recovered, |label| label.py(px(2.)))
        .border_color(gpui::transparent_black())
        .px(px(if files { 5. } else { 6. }))
        .gap(px(if files { 9. } else { 8. }))
        .text_size(px(13.))
        .line_height(px(17.))
        .justify_start()
        .text_color(surfaces::color(p.theme.file_row_foreground(active)))
        .when(active, |select| select.font_weight(FontWeight::SEMIBOLD))
        .when(self.keyboard, |select| {
            let radius = recipe.geometry.radius;
            let stroke = p.theme.focus_ring().stroke;
            select.child(if files {
                surfaces::menu_focus_cue(focus, radius, stroke, 2.)
            } else {
                surfaces::focus_cue(focus, radius, stroke)
            })
        })
        .tooltip(move |_, cx| cx.new(|_| TabHint(row, p)).into())
        .child(document_icon(row))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    filename(row.title)
                        .when(duplicate || recovered, |name| name.line_height(px(14.))),
                )
                .when(duplicate || recovered, |identity| {
                    identity.child(
                        div()
                            .text_size(px(11.))
                            .line_height(px(12.))
                            .text_color(rgb(p.quiet))
                            .when(recovered, |detail| detail.whitespace_normal())
                            .when(!recovered, |detail| detail.truncate())
                            .child(if recovered {
                                row.details()
                            } else {
                                row.parent.to_owned()
                            }),
                    )
                }),
        )
        .when(row.modified, |select| {
            select.child(text_icon(Icon::Dot, IconSize::Medium))
        });
        let select = if files {
            self.context_label(select, key, row.id)
        } else {
            select
        };
        let close_decision = view.close(row.id);
        let select = if !files && let Some(decision) = close_decision.clone() {
            let epoch = self.scene.epoch;
            select
                .aria_keyshortcuts("Delete")
                .on_key_down(
                    self.cx
                        .listener(move |host, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key != "delete"
                                || event.keystroke.modifiers.modified()
                            {
                                return;
                            }
                            window.prevent_default();
                            cx.stop_propagation();
                            if !event.is_held {
                                host.tab_navigation = true;
                                host.workspace_action(
                                    epoch,
                                    key,
                                    Action::Decide(decision.clone()),
                                    window,
                                    cx,
                                );
                            }
                        }),
                )
        } else {
            select
        };
        let close = close_decision
            .filter(|_| files)
            .map(|decision| self.file_row_close(row, decision));
        let (select_action, pin) = if let Some(file) = file {
            use super::{FilesCommand, library::Command};
            let pin_key = Key::FilePin(row.id);
            let pin = self
                .button(
                    pin_key,
                    file.pin.label(),
                    ButtonKind::Quiet,
                    Action::Files(FilesCommand::Run(file.target.clone(), Command::TogglePin)),
                )
                .aria_selected(file.pinned)
                .when(file.pinned, |pin| pin.text_color(rgb(p.accent)))
                .w(px(23.))
                .min_w(px(23.))
                .px_0()
                .flex_none()
                .child(text_lead(file.pin.icon()));
            (
                Action::Files(FilesCommand::Run(file.target, Command::Open)),
                Some(pin),
            )
        } else {
            (Action::Switch(row.id, view.switch(row.id)), None)
        };
        let frame = surfaces::paint(div(), recipe)
            .when(files, |row| row.p(px(1.)))
            .flex()
            .flex_none()
            .items_center()
            .child(self.action(select, key, select_action));
        let frame = if !files && self.reveal == Some(key) {
            reveal_control(frame, 0, scroll)
        } else {
            frame
        };
        let reserve_close = files && close.is_none();
        frame
            .children(pin)
            .children(close)
            .when(reserve_close, |row| row.child(div().w(px(28.)).flex_none()))
            .id((
                gpui::SharedString::from(format!("collection-row-{:?}", row.id)),
                self.scene.epoch,
            ))
            .when(files, |row| row.group("workspace-file-row"))
            .when(!active || !files, |row| {
                row.hover(|style| style.bg(surfaces::color(p.theme.file_row_hover())))
            })
    }

    fn file_row_close(&self, row: Row, decision: Decision) -> Stateful<Div> {
        let key = Key::Close(row.id);
        let p = self.p;
        let face = p.theme.control(controls::ButtonKind::Quiet);
        let reveal = file_close_has_keyboard_focus(self.keyboard, self.focused, row.id);
        let button = controls::pointer_focus(
            surfaces::paint_control(
                div()
                    .id("file-close")
                    .role(Role::Button)
                    .aria_label(row.close_label())
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .child(text_icon(Icon::Close, IconSize::Medium)),
                face,
            ),
            self.cx,
        )
        .opacity(if reveal { 1. } else { 0. })
        .group_hover("workspace-file-row", |style| style.opacity(1.))
        .hover(|style| style.opacity(1.).bg(surfaces::color(face.hover)))
        .focus(|style| style.opacity(1.))
        .active(|style| style.opacity(1.).bg(surfaces::color(face.pressed)))
        .capture_key_down(|event, window, _| {
            if controls::repeated_activation(event) {
                window.prevent_default();
            }
        });
        self.action_with_touch(
            controls::keyboard_cue(
                button,
                self.keyboard,
                p,
                controls::ButtonKind::Quiet,
                &self.scene.focus[&key],
            ),
            key,
            Action::Decide(decision),
            hidden_close_touch_action(self.keyboard, self.focused, row.id),
        )
    }
}

pub(super) fn filename_parts(title: &str) -> (&str, &str) {
    match title.rfind('.') {
        Some(index) if index > 0 && index + 1 < title.len() => title.split_at(index),
        _ => (title, ""),
    }
}

pub(super) fn filename(title: &'static str) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(title)
}

fn hidden_close_touch_action(
    keyboard: bool,
    focused: Option<Key>,
    row: DocumentId,
) -> Option<Action> {
    (focused != Some(Key::Close(row)) && !file_close_has_keyboard_focus(keyboard, focused, row))
        .then_some(Action::RevealFileClose(row))
}

#[test]
fn a_touch_on_hidden_close_reveals_it_before_a_later_touch_can_close() {
    let id = DocumentId::IslandNotes;
    assert!(
        matches!(hidden_close_touch_action(false, None, id), Some(Action::RevealFileClose(target)) if target == id)
    );
    assert!(hidden_close_touch_action(false, Some(Key::Close(id)), id).is_none());
    assert!(hidden_close_touch_action(true, Some(Key::Row(id)), id).is_none());
}

#[test]
fn filenames_keep_the_extension_separate_without_splitting_dotfiles_or_a_trailing_dot() {
    assert_eq!(
        filename_parts("Field notes and observations.md"),
        ("Field notes and observations", ".md")
    );
    assert_eq!(filename_parts(".config.toml"), (".config", ".toml"));
    assert_eq!(filename_parts(".profile"), (".profile", ""));
    assert_eq!(filename_parts("field."), ("field.", ""));
}

fn file_close_has_keyboard_focus(keyboard: bool, focused: Option<Key>, row: DocumentId) -> bool {
    keyboard && matches!(focused, Some(Key::Row(id) | Key::Close(id)) if id == row)
}

#[test]
fn file_close_reveals_for_keyboard_focus_on_its_row_or_its_own_target() {
    let id = DocumentId::HarborNotes;
    for key in [Key::Row(id), Key::Close(id)] {
        assert!(file_close_has_keyboard_focus(true, Some(key), id));
        assert!(!file_close_has_keyboard_focus(false, Some(key), id));
        assert!(!file_close_has_keyboard_focus(
            true,
            Some(key),
            DocumentId::IslandNotes
        ));
    }
}

pub(super) struct TabHint(pub(super) Row, pub(super) Palette);

impl Render for TabHint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(self.1.ink))
            .text_color(rgb(self.1.paper))
            .text_size(px(LABEL_SIZE))
            .rounded(px(pell_design::CONTROL_RADIUS))
            .max_w(px(280.))
            .whitespace_normal()
            .px_2()
            .py_1()
            .child(self.0.accessible_name())
    }
}

#[test]
fn overflow_gives_rows_only_the_space_below_the_fixed_heading() {
    assert_eq!(overflow_rows_height(px(200.), 5.), px(168.));
    assert_eq!(overflow_rows_height(px(30.), 5.), px(0.));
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
