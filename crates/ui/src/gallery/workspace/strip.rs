use super::{Action, FilesCommand, HeaderMenu, Key, Press, Scene, Workspace};
use crate::gallery::patterns::reveal_control;
use crate::{
    ButtonKind, Palette,
    chrome::Chrome,
    controls,
    icon::{Icon, IconSize, LEAD, side, text_icon, text_lead},
    island, surfaces,
};
use gpui::{
    Context, Div, FontWeight, KeyDownEvent, Pixels, Render, Role, SharedString, Size, Stateful,
    Window, div, prelude::*, px, rgb,
};
use pell_design::{
    ISLAND_INSET, LABEL_SIZE,
    appearance::SurfaceRole,
    placement::{COMPACT_WIDTH, panels, shell, tabs, workspace},
};
use pell_views::presentation::gallery_documents::{
    self as docs, Decision, DocumentId, Placement, Row, View,
};
use pell_views::{file_type::FileType, presentation::files::labels, tool::Tool};
use std::cell::Cell;

// These follow the desktop's tabs, so both headers fold at the same widths.
const TAB_PADDING: f32 = 4.;
// Each side also reserves the button's focus border.
const TAB_SIDE: f32 = TAB_PADDING + 2.;
const TAB_TITLE_SIZE: f32 = 12.;
/// Words after a name that another tab shares.
const TAB_QUALIFIER_SIZE: f32 = 11.;
const TAB_QUALIFIER_GAP: f32 = 4.;
/// A shorter piece of a name says nothing, so its qualifier stands alone.
const TAB_NAME_MIN: f32 = 24.;
const TAB_TITLE_WEIGHT: FontWeight = FontWeight(550.);
const TAB_ICON: f32 = LEAD + TAB_ICON_GAP;
const TAB_ICON_GAP: f32 = 4.;
/// Reserved while clean too, so the first edit leaves the header still.
const TAB_MARK: f32 = 14.;
const TAB_CLOSE_FACE: f32 = 24.;
const TAB_CLOSE_INSET: f32 = 3.;
const TAB_CLOSE: f32 = TAB_CLOSE_FACE + TAB_CLOSE_INSET;
const MIN_TAB: f32 = 52.;
const MAX_TAB: f32 = 185.;
const COUNT_GAP: f32 = 3.;
const SPACE_PADDING: f32 = 6.;
const OVERFLOW_HEADER_HEIGHT: f32 = 22.;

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

/// The measured header. Its tabs, menus and drag regions share these edges.
pub(super) struct Strip {
    pub(super) header: workspace::Header,
    widths: Vec<f32>,
    active: usize,
}

fn title_width(window: &Window, title: &str) -> f32 {
    text_width(window, title, TAB_TITLE_SIZE)
}

/// What a qualifier adds to its tab.
fn qualifier_width(window: &Window, qualifier: Option<&str>) -> f32 {
    qualifier.map_or(0., |words| {
        TAB_QUALIFIER_GAP + text_width(window, words, TAB_QUALIFIER_SIZE)
    })
}

/// Whether a tab this wide shows its name beside its qualifier.
fn shows_name(width: f32, icon: bool, active: bool, qualifier: f32) -> bool {
    let close = if active { TAB_CLOSE } else { 0. };
    let icon = if icon { TAB_ICON } else { 0. };
    qualifier == 0. || width - close - icon - TAB_MARK - 2. * TAB_SIDE - qualifier >= TAB_NAME_MIN
}

fn text_width(window: &Window, title: &str, size: f32) -> f32 {
    let mut run = window.text_style().to_run(title.len());
    run.font.weight = TAB_TITLE_WEIGHT;
    window
        .text_system()
        .shape_line(title.to_owned().into(), px(size), &[run], None)
        .width
        .ceil()
        .into()
}

fn tab_width(title: f32, icon: bool, active: bool) -> f32 {
    let icon = if icon { TAB_ICON } else { 0. };
    let label = (title + icon + TAB_MARK + 2. * TAB_SIDE).clamp(MIN_TAB, MAX_TAB);
    label + if active { TAB_CLOSE } else { 0. }
}

fn count_label(hidden: usize) -> String {
    if hidden > 99 {
        "99+".to_owned()
    } else {
        hidden.to_string()
    }
}

/// Reserve for the most tabs that can hide, so the count cannot change the fit.
fn overflow_width(window: &Window, tabs: usize) -> f32 {
    let widest = match tabs.saturating_sub(1) {
        0..=9 => "8",
        10..=99 => "88",
        _ => "99+",
    };
    title_width(window, widest) + COUNT_GAP + side(Icon::ChevronDown, IconSize::Medium) + 6.
}

impl Strip {
    pub(super) fn measure(
        view: &View<'_>,
        chrome: Chrome,
        pane: panels::Bounds,
        sidebar: Option<f32>,
        window: &Window,
    ) -> Self {
        let client = window.viewport_size().width;
        let roomy = client > px(COMPACT_WIDTH);
        let rows = view.rows();
        let active = rows
            .iter()
            .position(|row| Some(row.id) == view.active())
            .unwrap_or(rows.len());
        let widths = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                // A pin always shows its icon. The others need the room.
                let icon = roomy || index >= view.first_pin();
                let title = title_width(window, &row.name())
                    + qualifier_width(window, view.qualifier(*row).as_deref());
                tab_width(title, icon, index == active)
            })
            .collect::<Vec<_>>();
        let space = roomy.then(|| {
            crate::modal::filename::measure_at(window, view.space().label(), LABEL_SIZE, false)
                .ceil()
                + side(Icon::ChevronDown, IconSize::Medium)
                + crate::controls::LABEL_GAP
                + 2. * (SPACE_PADDING + 2.)
        });
        let header = workspace::header(
            shell::HeaderInput {
                client: client.into(),
                pane,
                leading: chrome.new_left().into(),
                trailing: chrome.trailing.into(),
                file: view.active().is_some(),
                tabs: &widths,
                active,
                overflow: overflow_width(window, rows.len()),
            },
            space,
            sidebar,
        );
        Self {
            header,
            widths,
            active,
        }
    }

    pub(super) fn contains(&self, rows: &[Row], id: DocumentId) -> bool {
        matches!(&self.header.document.tabs, tabs::Fit::Visible { tabs, .. } if rows[tabs.clone()].iter().any(|row| row.id == id))
    }

    pub(super) fn overflow(&self) -> bool {
        self.header.document.overflow.is_some()
    }

    fn tab_width(&self, index: usize, active_width: f32) -> f32 {
        if index == self.active {
            active_width
        } else {
            self.widths[index]
        }
    }

    pub(super) fn active_tab_left(&self) -> f32 {
        let start = self.header.document.strip.start + ISLAND_INSET;
        let tabs::Fit::Visible { tabs, .. } = &self.header.document.tabs else {
            return start;
        };
        start
            + (tabs.start..self.active)
                .map(|index| self.widths[index] + shell::GAP)
                .sum::<f32>()
    }

    /// Where the list of open tabs lines up. A wider window can retire the
    /// overflow control while its list is open.
    pub(super) fn overflow_left(&self) -> f32 {
        let document = &self.header.document;
        document
            .overflow_start()
            .unwrap_or_else(|| document.menu_face(false).start)
            - ISLAND_INSET
    }

    /// The edge a header menu lines up with. More stands in for a folded button.
    pub(super) fn menu_left(&self, key: Key) -> Option<f32> {
        let document = &self.header.document;
        let face = match key {
            Key::Plus => document.plus.unwrap_or(document.more),
            Key::File => document.file.unwrap_or(document.more),
            Key::More => document.more,
            Key::Space => self.header.space?,
            _ => return None,
        };
        Some(face.start - ISLAND_INSET)
    }

    fn island(&self, p: Palette, bounds: panels::Bounds) -> Div {
        island(p)
            .flex_nowrap()
            .gap(px(shell::GAP))
            .absolute()
            .top_0()
            .left(px(bounds.start))
            .w(px(bounds.width()))
    }

    pub(super) fn render_start(&self, ui: &Scene<'_, '_>, view: &View<'_>) -> Div {
        let header = &self.header;
        self.island(ui.p, header.document.files)
            .child(ui.files_trigger(px(header.toggle.width())))
            .children(header.space.map(|bounds| {
                ui.space_button(view)
                    .w(px(bounds.width()))
                    .min_w(px(bounds.width()))
                    .px(px(SPACE_PADDING))
            }))
    }

    pub(super) fn render_end(&self, ui: &Scene<'_, '_>) -> Div {
        let header = &self.header;
        let button = px(header.find.width());
        self.island(ui.p, header.document.trailing)
            .children(header.document.file.map(|_| {
                ui.button(
                    Key::File,
                    super::library::en::FILE,
                    ButtonKind::Quiet,
                    Action::Files(FilesCommand::FileMenu),
                )
                .w(button)
                .min_w(button)
                .px_0()
                .flex_none()
                .child(text_icon(Icon::File, IconSize::Medium))
            }))
            .child(ui.find_trigger(button))
            .child(ui.header_button(
                Key::More,
                Tool::More,
                button,
                Action::Files(FilesCommand::OpenMenu(HeaderMenu::More)),
            ))
    }

    pub(super) fn render_tabs(&self, ui: &Scene<'_, '_>, view: &View<'_>, window: &Window) -> Div {
        let document = &self.header.document;
        let mut strip = self.island(ui.p, document.strip);
        if let tabs::Fit::Visible {
            tabs, active_width, ..
        } = &document.tabs
        {
            let shown = tabs.clone().map(|index| {
                let width = self.tab_width(index, *active_width);
                ui.tab(view, index, view.rows()[index], width, window)
            });
            strip = strip.child(
                div()
                    .id("document-tabs")
                    .role(Role::TabList)
                    .aria_label(docs::OPEN_DOCUMENTS)
                    .aria_size_of_set(view.rows().len())
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(shell::GAP))
                    .children(shown),
            );
        }
        if let Some(overflow) = document.overflow {
            let action = if ui.scene.overflow {
                Action::DismissOverflow
            } else {
                Action::OpenOverflow
            };
            strip =
                strip.child(
                    ui.button(Key::Overflow, docs::OPEN_TABS, ButtonKind::Quiet, action)
                        // The count includes pins that did not fit.
                        .aria_label(labels::more_tabs(overflow.hidden))
                        .w(px(overflow.width))
                        .min_w(px(overflow.width))
                        .px_0()
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(px(TAB_TITLE_SIZE))
                        .font_weight(TAB_TITLE_WEIGHT)
                        .gap(px(COUNT_GAP))
                        .children(overflow.counted.then(|| {
                            gpui::Text::new_inaccessible(count_label(overflow.hidden).into())
                        }))
                        .child(text_icon(Icon::ChevronDown, IconSize::Medium)),
                );
        }
        strip.children(document.plus.map(|plus| {
            ui.header_button(
                Key::Plus,
                Tool::Start,
                px(plus.width()),
                Action::Files(FilesCommand::OpenMenu(HeaderMenu::Start)),
            )
        }))
    }
}

#[cfg(test)]
fn sample_strip(widths: &[f32], active: usize, client: f32) -> Strip {
    let header = workspace::header(
        shell::HeaderInput {
            client,
            pane: panels::Bounds {
                start: 0.,
                end: client,
            },
            leading: 10.,
            trailing: 10.,
            file: true,
            tabs: widths,
            active,
            overflow: 40.,
        },
        None,
        None,
    );
    Strip {
        header,
        widths: widths.to_vec(),
        active,
    }
}

#[test]
fn header_menus_line_up_with_their_buttons_and_fold_into_more() {
    let wide = sample_strip(&[120., 90.], 0, 1000.);
    assert!(!wide.overflow());
    let document = &wide.header.document;
    let plus = document.plus.expect("room for plus");
    assert_eq!(wide.menu_left(Key::Plus), Some(plus.start - ISLAND_INSET));
    assert_eq!(wide.overflow_left(), plus.start - ISLAND_INSET);
    assert_eq!(wide.menu_left(Key::Tree), None);

    let narrow = sample_strip(&[185.; 12], 11, 300.);
    assert!(narrow.header.document.file.is_none());
    assert_eq!(narrow.menu_left(Key::File), narrow.menu_left(Key::More));
}

#[test]
fn active_tab_anchor_counts_only_visible_tabs_before_it() {
    let strip = sample_strip(&[120., 90., 147.], 2, 1000.);
    let start = strip.header.document.strip.start + ISLAND_INSET;
    assert_eq!(
        strip.active_tab_left(),
        start + 120. + 90. + 2. * shell::GAP
    );
    let one = sample_strip(&[147.], 0, 430.);
    assert_eq!(
        one.active_tab_left(),
        one.header.document.strip.start + ISLAND_INSET
    );
}

#[test]
fn a_short_tab_gives_up_its_name_before_its_qualifier() {
    let qualifier = TAB_QUALIFIER_GAP + 52.;
    // At its measured width a tab always has room for both.
    for (icon, active) in [(false, false), (true, false), (false, true), (true, true)] {
        let full = tab_width(46. + qualifier, icon, active);
        assert!(shows_name(full, icon, active, qualifier));
    }
    // The shortest active tab keeps the words that tell it apart.
    assert!(!shows_name(shell::MIN_ACTIVE_TAB, false, true, qualifier));
    assert!(shows_name(shell::MIN_ACTIVE_TAB, false, true, 0.));
}

#[test]
fn tabs_reserve_their_mark_and_close_inside_a_bounded_width() {
    assert_eq!(tab_width(1., false, false), MIN_TAB);
    assert_eq!(tab_width(500., true, false), MAX_TAB);
    assert_eq!(tab_width(500., true, true), MAX_TAB + TAB_CLOSE);
    assert_eq!(tab_width(60., false, false), 60. + TAB_MARK + 2. * TAB_SIDE);
    assert_eq!(
        tab_width(60., true, false) - tab_width(60., false, false),
        TAB_ICON
    );
    for (hidden, expected) in [(1, "1"), (99, "99"), (100, "99+")] {
        assert_eq!(count_label(hidden), expected);
    }
}

impl Scene<'_, '_> {
    fn header_button(&self, key: Key, tool: Tool, width: Pixels, action: Action) -> Stateful<Div> {
        self.button(key, tool.label(), ButtonKind::Quiet, action)
            .w(width)
            .min_w(width)
            .px_0()
            .flex_none()
            .child(text_icon(tool.icon(), IconSize::Medium))
    }

    /// The space this window shows. It opens the list of spaces.
    pub(super) fn space_button(&self, view: &View<'_>) -> Stateful<Div> {
        let label = view.space().label();
        self.button(
            Key::Space,
            docs::SWITCH_SPACE,
            ButtonKind::Quiet,
            Action::Files(FilesCommand::OpenMenu(HeaderMenu::Spaces)),
        )
        .aria_label(docs::space_button(view.space()))
        .flex_none()
        .justify_start()
        .child(div().min_w_0().flex_1().truncate().child(label))
        .child(text_icon(Icon::ChevronDown, IconSize::Medium))
    }

    fn tab(&self, view: &View<'_>, index: usize, row: Row, width: f32, window: &Window) -> Div {
        let selected = view.active() == Some(row.id);
        let pinned = index >= view.first_pin();
        let icon = window.viewport_size().width > px(COMPACT_WIDTH);
        let qualifier = view.qualifier(row);
        let qualified = qualifier.is_some();
        let named = shows_name(
            width,
            icon || pinned,
            selected,
            qualifier_width(window, qualifier.as_deref()),
        );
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
            .aria_label(if pinned {
                docs::pinned(&row.accessible_name())
            } else {
                row.accessible_name()
            })
            .aria_position_in_set(index + 1)
            .aria_selected(selected)
            .aria_keyshortcuts("Alt+ArrowLeft Alt+ArrowRight Delete")
            .font_weight(TAB_TITLE_WEIGHT)
            .min_w_0()
            .flex_none()
            .w(px(width - if selected { TAB_CLOSE } else { 0. }))
            .px(px(TAB_PADDING))
            .text_size(px(TAB_TITLE_SIZE))
            .justify_start()
            .gap_0()
            .when(selected, |label| {
                label.text_color(surfaces::color(self.p.theme.selected_tab_foreground()))
            })
            .when(
                !selected && self.p.theme.scheme == pell_design::appearance::ColorScheme::Light,
                |label| label.text_color(rgb(self.p.quiet)),
            )
            .when(pinned, |label| {
                label.child(text_lead(Tool::Pin.icon()).mr(px(TAB_ICON_GAP)))
            })
            .when(icon && !pinned, |label| {
                label.child(document_icon(row).mr(px(TAB_ICON_GAP)))
            })
            .children(named.then(|| {
                div()
                    .min_w_0()
                    .when(!qualified, |name| name.flex_1())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .child(row.name())
            }))
            .children(qualifier.map(|words| {
                div()
                    .when(named, |words| words.flex_none().ml(px(TAB_QUALIFIER_GAP)))
                    .min_w_0()
                    .truncate()
                    .text_size(px(TAB_QUALIFIER_SIZE))
                    .child(words)
            }))
            .when(qualified, |label| label.child(div().flex_1()))
            .child(
                div()
                    .flex_none()
                    .w(px(TAB_MARK))
                    .flex()
                    .justify_center()
                    .when(row.modified, |mark| {
                        mark.child(text_icon(Icon::Dot, IconSize::Medium))
                    }),
            );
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
                    .size(px(TAB_CLOSE_FACE))
                    .min_w(px(TAB_CLOSE_FACE))
                    .min_h(px(TAB_CLOSE_FACE))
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

    fn collection_rows(&self, view: &View<'_>, scroll: &gpui::ScrollHandle) -> Div {
        div().flex().flex_col().flex_none().gap(px(2.)).children(
            view.rows()
                .iter()
                .copied()
                .map(|row| self.collection_row(view, row, scroll)),
        )
    }

    fn collection_row(
        &self,
        view: &View<'_>,
        row: Row,
        scroll: &gpui::ScrollHandle,
    ) -> Stateful<Div> {
        let active = Some(row.id) == view.active();
        let key = Key::Row(row.id);
        let focus = &self.scene.focus[&key];
        let p = self.p;
        let recovered = row.recovery().is_some();
        let duplicate = view
            .rows()
            .iter()
            .any(|other| other.id != row.id && other.same_name(row));
        let mut recipe = surfaces::recipe(p, SurfaceRole::FileRow { active });
        recipe.geometry.radius = surfaces::recipe(p, SurfaceRole::Menu)
            .geometry
            .inner_radius();
        recipe.border = None;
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
        .aria_label(if view.pinned(row.id) {
            docs::pinned(&row.accessible_name())
        } else {
            row.accessible_name()
        })
        .aria_selected(active)
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .min_h(px(28.))
        .border_2()
        .when(recovered, |label| label.py(px(2.)))
        .border_color(gpui::transparent_black())
        .px(px(6.))
        .gap(px(8.))
        .text_size(px(13.))
        .line_height(px(17.))
        .justify_start()
        .text_color(surfaces::color(p.theme.file_row_foreground(active)))
        .when(active, |select| select.font_weight(FontWeight::SEMIBOLD))
        .when(self.keyboard, |select| {
            let radius = recipe.geometry.radius;
            let stroke = p.theme.focus_ring().stroke;
            select.child(surfaces::focus_cue(focus, radius, stroke))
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
                    filename(row.name())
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
        })
        .when(view.pinned(row.id), |select| {
            select.child(text_icon(Tool::Pin.icon(), IconSize::Medium))
        });
        let select = if let Some(decision) = view.close(row.id) {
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
        let select_action = Action::Switch(row.id, view.switch(row.id));
        let frame = surfaces::paint(div(), recipe)
            .flex()
            .flex_none()
            .items_center()
            .child(self.action(select, key, select_action));
        let frame = if self.reveal == Some(key) {
            reveal_control(frame, 0, scroll)
        } else {
            frame
        };
        frame
            .id((
                gpui::SharedString::from(format!("collection-row-{:?}", row.id)),
                self.scene.epoch,
            ))
            .hover(|style| style.bg(surfaces::color(p.theme.file_row_hover())))
    }
}

pub(super) fn filename_parts(title: &str) -> (&str, &str) {
    match title.rfind('.') {
        Some(index) if index > 0 && index + 1 < title.len() => title.split_at(index),
        _ => (title, ""),
    }
}

pub(super) fn filename(title: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis_middle()
        .child(title.into())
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
            label: row.name(),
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
            island(self.1).max_w(px(MAX_TAB)).px_2().child(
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
