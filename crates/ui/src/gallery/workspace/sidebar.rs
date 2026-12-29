//! The inset Files sidebar: one search, one tree of folders and collections,
//! and the simulated repository below it. Its measurements come from the same
//! placement as the desktop's Files.
use super::{
    Action, FilesCommand, Key, PanelMode, Press, Scene, Workspace,
    library::{
        self, en,
        git::{self, en as git_text},
        tree::{Entry, Item, Move, Node, Place, en as tree_text},
    },
};
use crate::{
    ButtonKind, Host, controls,
    field::{
        TextField,
        search::{Fit, Search},
    },
    icon::{Hint, Icon, IconSize, icon, lead, text_icon, text_lead},
    surfaces,
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Point, Role, Stateful, accesskit, div, point, prelude::*, px, rgb,
};
use pell_design::{
    appearance::SurfaceRole,
    placement::browser::{
        self, Area, Contents, LocationRow, PANEL_PADDING, PANEL_RADIUS, Placement, ROW_PITCH,
        ROW_RADIUS, RowKind, TOOL_RADIUS,
    },
};
use pell_views::{
    file_type::FileType, presentation::files::labels as text,
    presentation::gallery_documents::DocumentId, tool::Tool,
};

const SECTION_GAP: f32 = 8.;
/// The branch and the changed files, on two lines.
const GIT_BAR: f32 = 44.;
const GIT_ROW: f32 = 30.;
const GIT_NOTE: f32 = 16.;
const GIT_GAP: f32 = 4.;
/// An open repository that leaves fewer rows than this takes the whole sidebar.
const LEAST_ROWS: usize = 4;
const TEXT_SIZE: f32 = 12.;
const LABEL_LINE: f32 = 16.;
const DOT_WIDTH: f32 = 16.;
const ROW: &str = "workspace-tree-row";

/// Where the parts of the sidebar sit, in client coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Frame {
    pub(super) place: Placement,
    contents: Contents,
    /// The rows' viewport, a whole number of them high.
    tree: Area,
    git: Area,
    /// Whether the repository covers the search and tree.
    pub(super) full: bool,
}

/// How the room below the search divides between rows and the repository.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Split {
    rows: usize,
    git: f32,
    full: bool,
}

fn split(room: f32, expanded: Option<f32>) -> Split {
    let rows = |git: f32| ((room - git - SECTION_GAP).max(0.) / ROW_PITCH) as usize;
    let git = expanded.unwrap_or(GIT_BAR);
    let full = expanded.is_some() && rows(git) < LEAST_ROWS;
    Split {
        rows: if full { 0 } else { rows(git) },
        git,
        full,
    }
}

/// The height of the open repository with this many changed files.
pub(super) fn git_height(changes: usize) -> f32 {
    let list = if changes == 0 {
        GIT_ROW
    } else {
        // Every file, both staging commands, the message and Commit.
        (changes + 3) as f32 * (GIT_ROW + GIT_GAP)
    };
    GIT_BAR + GIT_GAP + list + GIT_NOTE
}

/// How wide the sidebar is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Width {
    pub(super) saved: f32,
    /// The fitted dock width in saved units. Sheets use desktop placement.
    pub(super) docked: Option<f32>,
    /// Fill the window, over a document that stays where it is.
    pub(super) full: bool,
}

impl Frame {
    /// `space` adds a row for the space button when the header has no room.
    pub(super) fn new(
        client: (f32, f32),
        caption_depth: f32,
        width: Width,
        has_filter: bool,
        expanded: Option<f32>,
        space: bool,
    ) -> Self {
        let mut place = browser::place(client, caption_depth, width.saved);
        if let Some(width) = width.docked {
            let change = width - browser::SAVED_WIDTH_OFFSET - place.panel.width;
            place.panel.width += change;
            place.pane.start = place.panel.right();
            if let Some(splitter) = &mut place.splitter {
                splitter.left += change;
            }
        }
        if width.full {
            place = place.full();
        }
        let contents = place.contents(
            if space {
                LocationRow::Current
            } else {
                LocationRow::Hidden
            },
            has_filter,
        );
        let bottom = place.panel.bottom() - PANEL_PADDING;
        let split = split(bottom - contents.tree.top, expanded);
        let top = if split.full {
            contents
                .location
                .map_or(place.panel.top + PANEL_PADDING, |row| {
                    row.browse.target.bottom() + SECTION_GAP
                })
        } else {
            (bottom - split.git).max(contents.tree.top)
        };
        Self {
            place,
            contents,
            tree: Area {
                height: split.rows as f32 * ROW_PITCH,
                ..contents.tree
            },
            git: Area {
                top,
                height: (bottom - top).max(0.),
                ..contents.tree
            },
            full: split.full,
        }
    }

    /// Where the menu of a row this deep lines up, below any status line.
    pub(super) fn spot(&self, above: f32, depth: usize) -> Spot {
        let label = browser::row(self.tree.width, depth, RowKind::File).label;
        Spot {
            x: px(self.tree.left + label.left),
            top: self.tree.top + above,
            height: (self.tree.height - above).max(0.),
        }
    }

    /// The space button in a compact sheet.
    pub(super) fn space(&self) -> Option<Area> {
        self.contents.location.map(|row| row.browse.target)
    }
}

fn within<E: Styled>(child: E, area: Area, (left, top): (f32, f32)) -> E {
    child
        .absolute()
        .left(px(area.left - left))
        .top(px(area.top - top))
        .w(px(area.width))
        .h(px(area.height))
}

fn step(key: &str) -> Option<Move> {
    Some(match key {
        "up" => Move::Previous,
        "down" => Move::Next,
        "home" => Move::First,
        "end" => Move::Last,
        "right" => Move::Into,
        "left" => Move::Out,
        _ => return None,
    })
}

fn row_icon(entry: &Entry) -> Icon {
    match entry.item {
        Item::Place(Place::Journal) => Tool::List.icon(),
        Item::Place(place) if place.offline() => Icon::FolderWarning,
        Item::Place(_) if entry.expanded == Some(true) => Icon::FolderOpen,
        Item::Place(_) => Icon::Folder,
        Item::File(_) => FileType::of(entry.label).icon(),
        Item::Reference(_) => Icon::Link,
        Item::Missing => Icon::FileMissing,
    }
}

fn troubled(item: Item) -> bool {
    match item {
        Item::Missing => true,
        Item::Place(place) => place.offline(),
        Item::File(_) | Item::Reference(_) => false,
    }
}

/// Where a row's menu lines up. The rows can scroll after they are drawn, so
/// the row itself is only found when the menu opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    pub(super) x: Pixels,
    /// The rows' viewport.
    pub(super) top: f32,
    pub(super) height: f32,
}

impl Spot {
    /// The least scroll that shows this whole row, and the row's top after it.
    fn reveal(self, index: usize, scrolled: f32) -> (f32, f32) {
        let row = index as f32 * ROW_PITCH;
        let scrolled = scrolled.max(row + ROW_PITCH - self.height).min(row);
        (scrolled, self.top + row - scrolled)
    }
}

/// A row's menu, ready to open on a row that is on screen.
pub(super) struct Anchor {
    pub(super) below: Point<Pixels>,
    pub(super) top: Pixels,
    offset: Point<Pixels>,
}

impl Workspace {
    /// Where this row's menu opens once the whole row shows.
    pub(super) fn row_anchor(&self, node: Node, spot: Spot) -> Option<Anchor> {
        let rows = self.file_state.tree.rows();
        let index = rows.iter().position(|row| row.node == node)?;
        let offset = self.files.scroll.offset();
        let (scrolled, top) = spot.reveal(index, -f32::from(offset.y));
        Some(Anchor {
            below: point(spot.x, px(top + ROW_PITCH - browser::FOCUS_INSIDE)),
            top: px(top),
            offset: point(offset.x, px(-scrolled)),
        })
    }

    /// Scroll to where the anchor expects its row.
    pub(super) fn show_anchor(&self, anchor: &Anchor) {
        self.files.scroll.set_offset(anchor.offset);
    }

    /// What pressing the row does. A missing reference offers its repair.
    fn row_action(&self, entry: &Entry, spot: Spot) -> Action {
        Action::Files(match entry.item {
            Item::Missing => FilesCommand::Missing(entry.node, spot),
            _ => FilesCommand::Press(entry.node),
        })
    }

    /// The menu of this row. Its button, a secondary click, Shift+F10 and
    /// assistive technology all open it here.
    pub(super) fn row_options(&self, entry: &Entry, spot: Spot) -> Option<Action> {
        if entry.item == Item::Missing {
            return Some(self.row_action(entry, spot));
        }
        let library = &self.file_state.library;
        let menu = library.menu(&self.documents.view(), entry.item.document()?)?;
        Some(Action::Files(FilesCommand::RowContext(
            entry.node,
            menu.target,
            spot,
        )))
    }
}

impl Scene<'_, '_> {
    pub(super) fn sidebar(&self, frame: &Frame) -> Stateful<Div> {
        let sheet = self.scene.files.mode == PanelMode::Sheet;
        let panel = frame.place.panel;
        let origin = (panel.left, panel.top);
        let role = if sheet {
            SurfaceRole::SpaceSheet
        } else {
            SurfaceRole::Space
        };
        let state = &self.scene.file_state;
        let modal = sheet
            && !self.passive
            && self.scene.warning_band() == px(0.)
            && !self.scene.sample_commands
            && state.popup.is_none();
        let face = surfaces::paint(div(), surfaces::recipe(self.p, role)).id("workspace-files");
        within(face, panel, (0., 0.))
            .rounded(px(PANEL_RADIUS))
            .overflow_hidden()
            .occlude()
            .text_size(px(pell_design::LABEL_SIZE))
            .role(if sheet {
                Role::Dialog
            } else {
                Role::Navigation
            })
            .aria_label(text::FILES)
            .when(modal, |panel| {
                panel.a11y_synthetic_children(|builder| builder.parent_node().set_modal())
            })
            .children(frame.space().map(|area| {
                within(
                    self.space_button(&self.scene.documents.view()),
                    area,
                    origin,
                )
                .px(px(7.))
                .rounded(px(TOOL_RADIUS))
            }))
            .when(!frame.full, |panel| {
                panel
                    .child(self.files_search(frame, origin))
                    .children(self.clear_search(frame, origin))
                    .child(self.full_toggle(frame, origin))
                    .child(within(div(), frame.tree, origin).child(self.files_tree(frame)))
            })
            .child(within(div(), frame.git, origin).child(self.repository(frame.full)))
            .child(self.files_news())
    }

    fn files_search(&self, frame: &Frame, origin: (f32, f32)) -> Stateful<Div> {
        let place = frame.contents.search;
        let Some(field) = &self.scene.file_state.field else {
            return within(div().id("workspace-files-search"), place.field, origin);
        };
        let search = Search {
            id: "workspace-files-filter",
            label: text::SEARCH_FILES,
            hint: text::SEARCH_FILES,
            fit: Fit::placed(&place),
        };
        let epoch = self.scene.epoch;
        let composing = field.clone();
        within(
            search.face(field, !self.passive, self.p, self.cx),
            place.field,
            origin,
        )
        // Down enters the tree. An input method may still own the arrows.
        .capture_key_down(self.cx.listener(
            move |host, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "down"
                    || event.keystroke.modifiers.modified()
                    || composing.read(cx).composing()
                {
                    return;
                }
                window.prevent_default();
                cx.stop_propagation();
                host.tab_navigation = true;
                host.workspace_action(
                    epoch,
                    Key::FilesFilter,
                    Action::Files(FilesCommand::EnterTree),
                    window,
                    cx,
                );
            },
        ))
    }

    /// Fill the window with Files, or give the document its place back. It
    /// stands where the desktop has Sort, which this sample does not need.
    fn full_toggle(&self, frame: &Frame, origin: (f32, f32)) -> Stateful<Div> {
        let tool = if self.scene.full {
            Tool::RestoreSidebar
        } else {
            Tool::FullSidebar
        };
        let p = self.p;
        within(
            self.button(
                Key::Full,
                tool.label(),
                ButtonKind::Quiet,
                Action::ToggleFull,
            ),
            frame.contents.sort.target,
            origin,
        )
        .p_0()
        .min_w_0()
        .min_h_0()
        .rounded(px(TOOL_RADIUS))
        .tooltip(move |_, cx| cx.new(|_| Hint(p, tool.label().into())).into())
        .child(text_icon(tool.icon(), IconSize::Medium))
    }

    fn clear_search(&self, frame: &Frame, origin: (f32, f32)) -> Option<Stateful<Div>> {
        let clear = frame.contents.search.clear?;
        Some(
            within(
                self.button(
                    Key::FilesClear,
                    text::CLEAR_SEARCH,
                    ButtonKind::Quiet,
                    Action::Files(FilesCommand::ClearFilter),
                ),
                clear.target,
                origin,
            )
            .p_0()
            .min_w_0()
            .min_h_0()
            .rounded(px(TOOL_RADIUS))
            .child(text_icon(Tool::ClearSearch.icon(), IconSize::Medium)),
        )
    }

    /// Loading and failure replace the first rows and keep the rest in place.
    fn files_status(&self) -> Option<(f32, Div)> {
        let (message, failed) = self.scene.file_state.status()?;
        let height = if failed { 2. * ROW_PITCH } else { ROW_PITCH };
        let line = div()
            .h(px(height))
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px(px(9.))
            .child(super::files::files_status(message))
            .when(failed, |line| {
                line.child(
                    self.button(
                        Key::FilesRetry,
                        en::RETRY,
                        ButtonKind::Quiet,
                        Action::Files(FilesCommand::Retry),
                    )
                    .text_color(rgb(self.p.accent))
                    .child(text_lead(Tool::Retry.icon()))
                    .child(en::RETRY),
                )
            });
        Some((height, line))
    }

    fn files_tree(&self, frame: &Frame) -> Div {
        let state = &self.scene.file_state;
        let rows = state.tree.rows();
        let current = state.tree.focused();
        let status = self.files_status();
        let above = status.as_ref().map_or(0., |(height, _)| *height);
        let live = !self.passive && self.scene.accepts(self.scene.epoch, Key::Tree);
        let focus = &self.scene.focus[&Key::Tree];
        let inside = live && self.focused == Some(Key::Tree);
        let scroll = super::display_scroll(&self.scene.files.scroll, self.passive);
        let focused = current
            .and_then(|node| rows.iter().position(|row| row.node == node))
            .map(|index| (rows[index], frame.spot(above, rows[index].depth)));
        let ring = inside && self.keyboard && focused.is_none();
        let empty = rows.is_empty().then(|| {
            div()
                .h(px(ROW_PITCH))
                .px(px(9.))
                .flex()
                .items_center()
                .text_size(px(TEXT_SIZE))
                .text_color(rgb(self.p.theme.files_secondary().rgb))
                .child(gpui::Text::new_inaccessible(text::NO_MATCHES.into()))
        });
        let tree = div()
            .id("workspace-files-tree")
            .relative()
            .h(px((frame.tree.height - above).max(0.)))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .children(rows.iter().map(|entry| {
                let shown = inside && current == Some(entry.node);
                div()
                    .h(px(ROW_PITCH))
                    .flex_none()
                    .relative()
                    .child(self.tree_row(
                        entry,
                        frame.tree.width,
                        frame.spot(above, entry.depth),
                        shown,
                    ))
            }))
            .children(empty)
            .when(ring, |tree| {
                tree.child(surfaces::menu_focus_cue(
                    focus,
                    ROW_RADIUS,
                    self.p.theme.focus_ring().stroke,
                    0.,
                ))
            });
        div()
            .flex()
            .flex_col()
            .children(status.map(|(_, line)| line))
            .child(if live {
                self.tree_input(tree, focused)
            } else {
                tree
            })
    }

    /// The tree is one tab stop. The focused row answers Enter and Shift+F10.
    fn tree_input(&self, tree: Stateful<Div>, focused: Option<(Entry, Spot)>) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        let focus = self.scene.focus[&Key::Tree].clone();
        let destination = focus.clone();
        let host = self.cx.weak_entity();
        let activate = focused.map(|(entry, spot)| self.scene.row_action(&entry, spot));
        let options = focused.and_then(|(entry, spot)| self.scene.row_options(&entry, spot));
        controls::pointer_focus(tree, self.cx)
            .track_focus(&focus)
            .role(Role::Tree)
            .aria_label(self.scene.file_state.tree.label())
            .aria_keyshortcuts("ArrowUp ArrowDown ArrowLeft ArrowRight Home End Enter Shift+F10")
            .on_a11y_action(accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host.showing_workspace()
                        && host
                            .workspace
                            .as_ref()
                            .is_some_and(|scene| scene.accepts(epoch, Key::Tree))
                    {
                        host.tab_navigation = true;
                        window.focus(&destination, cx);
                        cx.notify();
                    }
                });
            })
            .on_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, cx| {
                        if !focus.is_focused(window) {
                            return;
                        }
                        let m = event.keystroke.modifiers;
                        let key = event.keystroke.key.as_str();
                        let context = match key {
                            "contextmenu" | "menu" | "apps" => !m.modified(),
                            "f10" => m.shift && !m.alt && !m.control && !m.platform,
                            _ => false,
                        };
                        let once = !event.is_held;
                        let action = if context {
                            options.clone().filter(|_| once)
                        } else if m.modified() {
                            return;
                        } else if let Some(step) = step(key) {
                            Some(Action::Files(FilesCommand::Step(step)))
                        } else if matches!(key, "enter" | "space") {
                            activate.clone().filter(|_| once)
                        } else {
                            return;
                        };
                        window.prevent_default();
                        cx.stop_propagation();
                        if let Some(action) = action {
                            host.tab_navigation = true;
                            host.workspace_action(epoch, Key::Tree, action, window, cx);
                        }
                    }),
            )
    }

    fn tree_row(&self, entry: &Entry, width: f32, spot: Spot, focused: bool) -> Stateful<Div> {
        let p = self.p;
        let node = entry.node;
        let key = Key::TreeRow(node);
        let live = !self.passive && self.scene.accepts(self.scene.epoch, key);
        let kind = if entry.expanded.is_some() {
            RowKind::Folder
        } else {
            RowKind::File
        };
        let folder = matches!(entry.item, Item::Place(_));
        let place = browser::row(width, entry.depth, kind);
        let origin = (place.face.left, place.face.top);
        let view = self.scene.documents.view();
        let file = entry
            .item
            .document()
            .and_then(|id| self.scene.file_state.library.file(&view, id));
        let active = file.as_ref().is_some_and(|file| file.active);
        let modified = file.as_ref().is_some_and(|file| file.row.modified);
        let status = file.as_ref().and_then(|file| file.status);
        let failed = matches!(status, Some(library::FileStatus::Failed { .. }));
        let detail = match status {
            Some(library::FileStatus::Loading(label)) => Some(label),
            Some(library::FileStatus::Failed { message, .. }) => Some(message),
            None if modified => Some(en::MODIFIED),
            None => entry.item.detail(),
        };
        let (ink, mark) = if failed || troubled(entry.item) {
            let warning = p.theme.warning().rgb;
            (warning, warning)
        } else if active {
            let ink = p.theme.file_row_foreground(true).rgb;
            (ink, ink)
        } else {
            (p.ink, p.theme.files_secondary().rgb)
        };
        let hint = detail.map_or_else(
            || entry.label.to_owned(),
            |detail| format!("{}\n{detail}", entry.label),
        );
        let mut label = place.label;
        // A failure has its own mark, since color alone would not tell it.
        let badge = if failed {
            Some(Icon::Warning)
        } else {
            modified.then_some(Icon::Dot)
        };
        if badge.is_some() {
            label.width = (label.width - DOT_WIDTH).max(0.);
        }
        let badge = badge.map(|shown| {
            let area = Area {
                left: label.right(),
                width: DOT_WIDTH,
                ..label
            };
            within(div(), area, origin)
                .flex()
                .items_center()
                .justify_center()
                .child(icon(shown, IconSize::Medium, mark))
        });
        let disclosure = place.disclosure.map(|area| {
            let arrow = if entry.expanded == Some(true) {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            within(div(), area, origin)
                .flex()
                .items_center()
                .child(icon(arrow, IconSize::Medium, mark))
        });
        let action = self.scene.row_action(entry, spot);
        let options = self.scene.row_options(entry, spot);
        let quiet = p.theme.control(ButtonKind::Quiet);
        let target = within(div().id("tree-target"), place.target, origin)
            .rounded(px(ROW_RADIUS))
            .when(live, |target| {
                target.tooltip(move |_, cx| cx.new(|_| Hint(p, hint.clone().into())).into())
            })
            .when(focused && self.keyboard, |target| {
                target.child(surfaces::menu_focus_cue(
                    &self.scene.focus[&Key::Tree],
                    ROW_RADIUS,
                    p.theme.focus_ring().stroke,
                    0.,
                ))
            });
        let target = self.tree_press(target, key, action.clone());
        // This button is for the pointer. The row itself offers the menu to
        // assistive technology, so a named button would only repeat the stop.
        let context = options.clone().filter(|_| live).map(|options| {
            let hover = quiet.hover;
            let button = within(div().id("tree-options"), place.context, origin)
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(ROW_RADIUS))
                .opacity(if focused && self.keyboard { 1. } else { 0. })
                .group_hover(ROW, |style| style.opacity(1.))
                .hover(move |style| style.opacity(1.).bg(surfaces::color(hover)))
                .tooltip(move |_, cx| cx.new(|_| Hint(p, tree_text::ROW_OPTIONS.into())).into())
                .child(lead(Icon::More, mark));
            self.tree_press(button, key, options)
        });
        let face = div().id((
            gpui::SharedString::from(format!("{ROW}-{node:?}")),
            self.scene.epoch,
        ));
        let face = if active {
            let mut recipe = surfaces::recipe(p, SurfaceRole::FileRow { active });
            recipe.geometry.radius = ROW_RADIUS;
            surfaces::paint(face, recipe)
        } else {
            face
        };
        let face = within(face, place.face, (0., 0.))
            .rounded(px(ROW_RADIUS))
            .when(live, |face| {
                let hover = p.theme.file_row_hover();
                face.group(ROW).when(!active, |face| {
                    face.hover(move |style| style.bg(surfaces::color(hover)))
                })
            })
            .child(target)
            .children(disclosure)
            .child(within(div(), place.icon, origin).child(lead(row_icon(entry), mark)))
            .child(
                within(div(), label, origin)
                    .truncate()
                    .line_height(px(LABEL_LINE))
                    .text_color(rgb(ink))
                    .when(folder, |name| name.font_weight(FontWeight::MEDIUM))
                    .when(active, |name| name.font_weight(FontWeight::SEMIBOLD))
                    .child(gpui::Text::new_inaccessible(entry.label.into())),
            )
            .children(badge)
            .children(context);
        if !live {
            return face;
        }
        let face = face
            .role(Role::TreeItem)
            .aria_label(entry.label)
            .aria_level(entry.depth + 1)
            .aria_position_in_set(entry.position)
            .aria_size_of_set(entry.siblings)
            .when_some(detail, |face, detail| face.aria_description(detail))
            .when_some(entry.expanded, |face, open| face.aria_expanded(open))
            .when(file.is_some(), |face| face.aria_selected(active))
            .when(focused, |face| face.aria_active_descendant());
        let face = match options.clone() {
            Some(options) => {
                self.accessible(face, Key::Tree, accesskit::Action::ShowContextMenu, options)
            }
            None => face,
        };
        let face = self.context_press(face, options);
        let face = self.accessible(
            face,
            Key::Tree,
            accesskit::Action::Focus,
            Action::Files(FilesCommand::FocusRow(node)),
        );
        let disclose = match entry.expanded {
            Some(true) => Some(accesskit::Action::Collapse),
            Some(false) => Some(accesskit::Action::Expand),
            None => None,
        };
        let face = match disclose {
            Some(disclose) => self.accessible(face, Key::Tree, disclose, action.clone()),
            None => face,
        };
        self.accessible(face, Key::Tree, accesskit::Action::Click, action)
    }

    /// Rows share the tree's focus, so only the press belongs to the row.
    fn tree_press(&self, part: Stateful<Div>, key: Key, action: Action) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        if self.passive || !self.scene.accepts(epoch, key) {
            return part;
        }
        let press = Press {
            epoch,
            key,
            button: None,
        };
        part.cursor_pointer()
            .capture_any_mouse_down(self.cx.listener(move |host, event: &MouseDownEvent, _, _| {
                if let Some(scene) = &mut host.workspace {
                    scene.press = (event.button == MouseButton::Left && scene.accepts(epoch, key))
                        .then_some(press);
                }
            }))
            .on_click(
                self.cx
                    .listener(move |host, event: &ClickEvent, window, cx| {
                        let Some(scene) = &mut host.workspace else {
                            return;
                        };
                        let held = scene.press.take();
                        let accepted = match event {
                            ClickEvent::Mouse(click) => {
                                click.up.button == MouseButton::Left && held == Some(press)
                            }
                            ClickEvent::Touch(_) => true,
                            ClickEvent::Keyboard(_) => false,
                        };
                        if accepted {
                            host.workspace_action(epoch, Key::Tree, action.clone(), window, cx);
                        }
                    }),
            )
    }

    fn context_press(&self, row: Stateful<Div>, options: Option<Action>) -> Stateful<Div> {
        let Some(options) = options else {
            return row;
        };
        let epoch = self.scene.epoch;
        row.on_mouse_down(
            MouseButton::Right,
            self.cx
                .listener(move |host, event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    controls::clear_focus_cues(host, event, window, cx);
                    let mut options = options.clone();
                    if let Action::Files(
                        FilesCommand::RowContext(_, _, spot) | FilesCommand::Missing(_, spot),
                    ) = &mut options
                    {
                        spot.x = event.position.x;
                    }
                    host.workspace_action(epoch, Key::Tree, options, window, cx);
                }),
        )
    }

    /// Answer an assistive request as if its control had been used.
    fn accessible(
        &self,
        element: Stateful<Div>,
        origin: Key,
        request: accesskit::Action,
        action: Action,
    ) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        let host = self.cx.weak_entity();
        element.on_a11y_action(request, move |_, window, cx| {
            let _ = host.update(cx, |host: &mut Host, cx: &mut Context<Host>| {
                host.tab_navigation = true;
                host.workspace_action(epoch, origin, action.clone(), window, cx);
            });
        })
    }

    /// Say what changed. Rows and controls announce themselves.
    fn files_news(&self) -> Stateful<Div> {
        let state = &self.scene.file_state;
        let news = if let Some(notice) = &state.notice {
            notice.clone()
        } else if state.tree.filter().trim().is_empty() {
            String::new()
        } else {
            match state.tree.rows().len() {
                0 => text::NO_MATCHES.to_owned(),
                count => text::listed_items(count),
            }
        };
        div()
            .id("workspace-files-news")
            .absolute()
            .size_0()
            .role(Role::Status)
            .aria_label(news)
            .a11y_synthetic_children(|builder| {
                builder.parent_node().set_live(accesskit::Live::Polite)
            })
    }

    fn repository(&self, full: bool) -> AnyElement {
        let state = &self.scene.file_state;
        let repository = &state.repository;
        let quiet = self.p.theme.files_secondary().rgb;
        if !state.tree.in_repository() {
            return div()
                .h(px(GIT_BAR))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(9.))
                .text_size(px(TEXT_SIZE))
                .text_color(rgb(quiet))
                .child(lead(Tool::Git.icon(), quiet))
                .child(git_text::NOT_REPOSITORY)
                .into_any_element();
        }
        let open = state.git_open;
        let bar = self
            .button(
                Key::GitPanel,
                git_text::TITLE,
                ButtonKind::Quiet,
                Action::Files(FilesCommand::GitPanel),
            )
            .aria_label(git_text::button(repository))
            .aria_expanded(open)
            .w_full()
            .h(px(GIT_BAR))
            .flex_none()
            .px(px(7.))
            .gap(px(6.))
            .justify_start()
            .rounded(px(ROW_RADIUS))
            .child(lead(Tool::Git.icon(), quiet))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .gap(px(6.))
                            .line_height(px(LABEL_LINE))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(repository.branch()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(TEXT_SIZE))
                                    .text_color(rgb(quiet))
                                    .child(git_text::transfers(repository)),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .line_height(px(14.))
                            .text_color(rgb(quiet))
                            .child(git_text::status(repository)),
                    ),
            )
            .child(text_icon(
                if open {
                    Icon::ChevronDown
                } else {
                    Icon::ChevronRight
                },
                IconSize::Medium,
            ));
        let bar = self.accessible(
            bar,
            Key::GitPanel,
            if open {
                accesskit::Action::Collapse
            } else {
                accesskit::Action::Expand
            },
            Action::Files(FilesCommand::GitPanel),
        );
        let content = open.then(|| self.repository_changes(quiet));
        div()
            .id("workspace-git")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(GIT_GAP))
            .when(full, |section| section.overflow_y_scroll())
            .when(!self.passive, |section| {
                section.role(Role::Group).aria_label(git_text::TITLE)
            })
            .child(bar)
            .children(content)
            .into_any_element()
    }

    fn repository_changes(&self, quiet: u32) -> Div {
        let state = &self.scene.file_state;
        let repository = &state.repository;
        let view = self.scene.documents.view();
        let note = div()
            .h(px(GIT_NOTE))
            .flex_none()
            .px(px(9.))
            .text_size(px(11.))
            .line_height(px(GIT_NOTE))
            .text_color(rgb(quiet))
            .truncate()
            .child(git_text::UNSAVED);
        let list = div().flex().flex_col().flex_none().gap(px(GIT_GAP));
        if repository.changes().is_empty() {
            let result = repository
                .notice()
                .unwrap_or_else(|| git_text::NO_CHANGES.to_owned());
            return list
                .child(
                    div()
                        .h(px(GIT_ROW))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .child(result),
                )
                .child(note);
        }
        list.children(repository.changes().iter().map(|change| {
            let title = state
                .library
                .file(&view, change.id)
                .map_or("", |file| file.row.title);
            self.git_button(
                git::Action::Toggle(change.id),
                title,
                git_text::change(title, change.staged),
            )
            .role(Role::CheckBox)
            .aria_toggled(if change.staged {
                accesskit::Toggled::True
            } else {
                accesskit::Toggled::False
            })
            .w_full()
            .justify_start()
            .child(crate::icon::text_slot(change.staged.then_some(Icon::Check)))
            .child(div().min_w_0().truncate().child(title))
        }))
        .child(
            div().flex().h(px(GIT_ROW)).gap(px(GIT_GAP)).children(
                [
                    (git::Action::StageAll, git_text::STAGE_ALL),
                    (git::Action::UnstageAll, git_text::UNSTAGE_ALL),
                ]
                .map(|(action, label)| {
                    self.git_button(action, label, label.to_owned())
                        .flex_1()
                        .min_w_0()
                        .px(px(4.))
                        .whitespace_nowrap()
                        .child(label)
                }),
            ),
        )
        .child(self.commit_message())
        .child(
            self.git_button(
                git::Action::Commit,
                git_text::COMMIT,
                format!("{}, {}", git_text::COMMIT, git_text::SIMULATED),
            )
            .w_full()
            .child(text_lead(Tool::Commit.icon()))
            .child(git_text::COMMIT),
        )
        .child(note)
    }

    fn commit_message(&self) -> Div {
        let slot = div().h(px(GIT_ROW)).flex_none().relative();
        let Some(field) = &self.scene.file_state.message else {
            return slot;
        };
        let input = if self.passive {
            TextField::paint_only(field, self.p, self.cx).into_any_element()
        } else {
            TextField::element(
                field,
                "workspace-commit-message",
                git_text::MESSAGE,
                self.p,
                self.keyboard,
                self.cx,
            )
            .into_any_element()
        };
        slot.child(input).when(field.read(self.cx).blank(), |slot| {
            slot.child(
                div()
                    .absolute()
                    .left(px(10.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .text_color(rgb(self.p.quiet))
                    .child(gpui::Text::new_inaccessible(git_text::MESSAGE.into())),
            )
        })
    }

    /// A command that cannot run now stays in place without a tab stop.
    fn git_button(&self, action: git::Action, id: &'static str, label: String) -> Stateful<Div> {
        let button = match self.scene.file_state.repository.intent(action) {
            Some(intent) => self.button(
                Key::Git(action),
                id,
                ButtonKind::Quiet,
                Action::Files(FilesCommand::Git(intent)),
            ),
            None => crate::button(
                false,
                self.cx,
                self.p,
                gpui::SharedString::from(format!("unavailable-{action:?}")),
                id,
                ButtonKind::Disabled,
            ),
        };
        button
            .aria_label(label)
            .h(px(GIT_ROW))
            .min_h(px(GIT_ROW))
            .flex_none()
    }
}

/// The keys of an open repository in the order they are drawn.
pub(super) fn git_keys(changes: &[git::Change]) -> impl Iterator<Item = Key> + '_ {
    changes
        .iter()
        .map(|change| Key::Git(git::Action::Toggle(change.id)))
        .chain([
            Key::Git(git::Action::StageAll),
            Key::Git(git::Action::UnstageAll),
            Key::GitMessage,
            Key::Git(git::Action::Commit),
        ])
}

pub(super) fn document_keys(id: DocumentId) -> [Key; 2] {
    [Key::Choice(id), Key::Git(git::Action::Toggle(id))]
}

#[cfg(test)]
fn usual(saved: f32, docked: Option<f32>) -> Width {
    Width {
        saved,
        docked,
        full: false,
    }
}

#[test]
fn the_sidebar_is_inset_below_the_header_and_its_tools_fill_the_row() {
    use pell_design::placement::{GROUP, TOP, header};
    for (client, docked) in [(1250., Some(274.)), (735., Some(274.)), (430., None)] {
        for filter in [false, true] {
            let frame = Frame::new((client, 720.), 0., usual(274., docked), filter, None, false);
            let panel = frame.place.panel;
            let edge = header(client).edge;
            assert_eq!(panel.width, 260.);
            assert_eq!((panel.left, panel.top), (edge, TOP + GROUP + edge));
            assert_eq!(panel.bottom(), 720. - edge);
            let search = frame.contents.search;
            let toggle = frame.contents.sort.target;
            assert_eq!(toggle.right(), panel.right() - PANEL_PADDING);
            assert_eq!(toggle.right(), frame.tree.right());
            assert!(search.field.right() < toggle.left);
            assert_eq!(search.clear.is_some(), filter);
            if let Some(clear) = search.clear {
                assert_eq!(clear.target.left - search.input.right(), 6.);
            }
            assert!(frame.tree.bottom() + SECTION_GAP <= frame.git.top);
            assert_eq!(frame.git.bottom(), panel.bottom() - PANEL_PADDING);
        }
    }
}

#[test]
fn a_narrower_dock_narrows_the_panel_and_carries_its_edge() {
    let alone = Frame::new(
        (900., 720.),
        0.,
        usual(420., Some(420.)),
        false,
        None,
        false,
    );
    let shared = Frame::new(
        (900., 720.),
        0.,
        usual(420., Some(260.)),
        false,
        None,
        false,
    );
    assert_eq!(alone.place.panel.width - shared.place.panel.width, 160.);
    let edge = |frame: &Frame| {
        let splitter = frame.place.splitter.expect("resizable edge");
        splitter.left + splitter.width / 2. - frame.place.panel.right()
    };
    assert_eq!((edge(&alone), edge(&shared)), (0., 0.));
    assert_eq!(shared.place.panel.width, 246.);
    assert_eq!(shared.place.pane.start, shared.place.panel.right());
}

#[test]
fn an_open_repository_takes_the_sidebar_before_it_squeezes_the_tree() {
    let open = git_height(3);
    let least = open + SECTION_GAP + LEAST_ROWS as f32 * ROW_PITCH;
    let roomy = split(least, Some(open));
    assert_eq!((roomy.rows, roomy.full), (LEAST_ROWS, false));
    let short = split(least - 1., Some(open));
    assert_eq!((short.rows, short.full), (0, true));
    // The closed row never hides the tree.
    assert!(!split(100., None).full);
    let full = Frame::new(
        (430., 390.),
        0.,
        usual(274., None),
        false,
        Some(open),
        false,
    );
    assert!(full.full);
    assert_eq!(full.git.top, full.place.panel.top + PANEL_PADDING);
    assert_eq!(full.space(), None);
    // Without room in the header, the space button keeps its row above Git.
    let sheet = Frame::new((430., 390.), 0., usual(274., None), false, Some(open), true);
    let space = sheet.space().expect("space row");
    assert!(sheet.full && space.bottom() < sheet.git.top);
    let tree = Frame::new((430., 720.), 0., usual(274., None), false, None, true);
    assert!(space.bottom() < tree.contents.search.field.top);
}

#[test]
fn tree_icons_tell_references_and_trouble_apart() {
    let tree = library::tree::Tree::default();
    let rows = tree.rows();
    let icon = |item| {
        let entry = rows
            .iter()
            .find(|entry| entry.item == item)
            .expect("sample row");
        row_icon(entry)
    };
    assert_eq!(icon(Item::Place(Place::Survey)), Icon::FolderOpen);
    assert_eq!(icon(Item::Place(Place::Island)), Icon::Folder);
    assert_eq!(icon(Item::File(DocumentId::TideLog)), Icon::Table);
    assert_eq!(icon(Item::Reference(DocumentId::TideLog)), Icon::Link);
    assert_eq!(icon(Item::Missing), Icon::FileMissing);
    assert_eq!(icon(Item::Place(Place::Archive)), Icon::FolderWarning);
    assert!(troubled(Item::Missing) && troubled(Item::Place(Place::Archive)));
    assert!(!troubled(Item::Place(Place::Journal)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(client: (f32, f32), full: bool, has_filter: bool) -> Frame {
        let width = Width {
            saved: browser::DEFAULT_WIDTH,
            docked: None,
            full,
        };
        Frame::new(client, 46., width, has_filter, None, false)
    }

    #[test]
    fn the_search_and_toggle_keep_the_desktop_places() {
        for client in [(430., 390.), (734., 720.), (735., 720.), (1080., 720.)] {
            for has_filter in [false, true] {
                let desktop = browser::place(client, 46., browser::DEFAULT_WIDTH);
                let desktop = desktop.contents(LocationRow::Hidden, has_filter);
                let sample = frame(client, false, has_filter).contents;
                assert_eq!(sample.search, desktop.search);
                assert_eq!(sample.sort, desktop.sort);
            }
        }
    }

    #[test]
    fn a_full_sidebar_covers_the_window_and_keeps_its_rows() {
        for client in [(430., 390.), (734., 720.), (735., 720.), (1080., 720.)] {
            let usual = frame(client, false, false);
            let full = frame(client, true, false);
            let edge = pell_design::placement::header(client.0).edge;
            assert_eq!(full.place.panel.left, edge);
            assert_eq!(full.place.panel.right(), client.0 - edge);
            assert_eq!(full.place.pane, usual.place.pane);
            assert!(full.place.splitter.is_none());
            assert_eq!(full.tree.top, usual.tree.top);
            assert_eq!(full.tree.height, usual.tree.height);
            assert!(full.contents.sort.target.right() <= full.place.panel.right());
        }
    }

    #[test]
    fn a_row_scrolls_only_as_far_as_it_must() {
        let spot = Spot {
            x: px(40.),
            top: 100.,
            height: 4. * ROW_PITCH,
        };
        // Whole rows on screen stay where they are, even between two stops.
        assert_eq!(spot.reveal(2, 0.), (0., 100. + 2. * ROW_PITCH));
        assert_eq!(spot.reveal(3, 10.), (10., 100. + 3. * ROW_PITCH - 10.));
        // Rows beyond an edge stop at that edge.
        assert_eq!(spot.reveal(1, 3. * ROW_PITCH), (ROW_PITCH, 100.));
        assert_eq!(spot.reveal(6, 0.), (3. * ROW_PITCH, 100. + 3. * ROW_PITCH));
    }
}
