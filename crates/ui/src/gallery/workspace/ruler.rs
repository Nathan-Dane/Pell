//! The heading ruler at the document's edge. A click goes to a heading. Shift
//! lists the matches in a marked section instead.
use super::{
    Action, Destination, Key, Scene, Workspace,
    files::PanelMode,
    finder::{
        Control, Search,
        copy::sections::{MARKERS, RULER, RULER_KEYS, Section, marked, section_at},
    },
};
use crate::{ButtonKind, Host, controls, modal, surfaces};
use gpui::{
    ClickEvent, Context, Div, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Role, ScrollHandle, Stateful, Window, accesskit, div, prelude::*, px,
    rgb,
};
use pell_design::{
    LABEL_SIZE,
    appearance::{HighlightTone, SurfaceRole},
    placement::ruler::{self, Bounds, Ruler, Stroke},
};
use std::rc::Rc;

const CARD_WIDTH: f32 = 232.;
const CARD_GAP: f32 = 6.;
const CARD_ROW: f32 = 22.;
/// How many headings the card names on each side of the nearest one.
const NEARBY: usize = 3;
const PANEL_HEIGHT: f32 = 180.;

struct Layout {
    document: super::finder::copy::Document,
    area: Bounds,
    scrollable: bool,
    ruler: Option<Rc<Ruler>>,
}

pub(super) struct Browse {
    layout: Option<Layout>,
    /// Whether this window draws the ruler.
    pub(super) shown: bool,
    /// The section whose matches are listed.
    pub(super) open: Option<usize>,
    /// The heading below the pointer.
    hover: Option<usize>,
    /// The heading reached with the arrow keys.
    row: Option<usize>,
    scroll: ScrollHandle,
    focused: Option<Key>,
}

impl Browse {
    pub(super) fn new() -> Self {
        Self {
            layout: None,
            shown: false,
            open: None,
            hover: None,
            row: None,
            scroll: ScrollHandle::new(),
            focused: None,
        }
    }
}

impl Control {
    pub(super) fn on_ruler(self) -> bool {
        matches!(self, Self::Ruler | Self::SectionHeading | Self::Mark(_))
    }
}

impl Search {
    pub(super) fn fit_ruler(&mut self, area: Bounds) -> Option<Rc<Ruler>> {
        self.layout_ruler(area, self.reading.scrollable())
    }

    fn layout_ruler(&mut self, area: Bounds, scrollable: bool) -> Option<Rc<Ruler>> {
        if self.id.is_none() || self.large.is_some() || self.results == PanelMode::Sheet {
            return None;
        }
        let view = self.finder.view();
        let document = view.document();
        if let Some(layout) = &self.ruler.layout
            && layout.area == area
            && layout.scrollable == scrollable
            && std::ptr::eq(layout.document.text, document.text)
            && std::ptr::eq(layout.document.outline, document.outline)
        {
            return layout.ruler.clone();
        }
        let ruler = ruler::fit(area, scrollable, view.sections(), |section| {
            section.heading.landmark.depth
        })
        .map(Rc::new);
        self.ruler.layout = Some(Layout {
            document,
            area,
            scrollable,
            ruler: ruler.clone(),
        });
        ruler
    }

    /// Drop what this window no longer shows, before focus is resolved.
    fn settle_ruler(&mut self, shown: bool, focused: Option<Key>) {
        self.ruler.shown = shown;
        if !shown || self.marks() == 0 {
            self.ruler.open = None;
        }
        if !shown {
            self.ruler.hover = None;
        }
        if !shown || (focused != Some(Control::Ruler.into()) && self.ruler.open.is_none()) {
            self.ruler.row = None;
        }
        if std::mem::replace(&mut self.ruler.focused, focused) != focused {
            match focused {
                Some(Key::Find(Control::SectionHeading)) => self.ruler.scroll.scroll_to_item(0),
                Some(Key::Find(Control::Mark(index))) => {
                    self.ruler.scroll.scroll_to_item(index + 1);
                }
                _ => {}
            }
        }
    }

    /// How many matches the open section lists.
    pub(super) fn marks(&self) -> usize {
        self.ruler.open.map_or(0, |row| {
            let sections = self.view().sections();
            sections.get(row).map_or(0, |section| section.marks.len())
        })
    }

    fn section(&self, sections: &[Section]) -> usize {
        match self.reading.moved_to() {
            // The last headings can be too low to reach the top.
            Some(_) if self.reading.at_end() => sections.len().saturating_sub(1),
            Some(offset) => section_at(sections, offset),
            None => section_at(sections, self.view().anchor()),
        }
    }
}

impl Workspace {
    pub(super) fn settle_ruler(&mut self, shown: bool, focused: Option<Key>) {
        // Escape returns to the invoking row before the next focus pass.
        let focused = match self.pending {
            Some(Destination::Find(Control::Ruler)) => Some(Control::Ruler.into()),
            _ => focused,
        };
        self.search.settle_ruler(shown, focused);
    }

    pub(super) fn open_markers(&mut self, row: Option<usize>) -> bool {
        if let Some(row) = row {
            let sections = self.search.view().sections();
            if sections
                .get(row)
                .is_none_or(|section| section.marks.is_empty())
            {
                return false;
            }
            self.search.ruler.row = Some(row);
        }
        self.search.ruler.open = row;
        self.search.ruler.hover = None;
        self.pending = Some(Destination::Find(if row.is_some() {
            Control::SectionHeading
        } else {
            Control::Ruler
        }));
        true
    }
}

/// The sections that a stroke stands for when there is no room for them all.
fn group(ruler: &Ruler, row: usize, sections: usize) -> std::ops::Range<usize> {
    let strokes = ruler.strokes();
    let next = strokes.partition_point(|stroke| stroke.index <= row);
    let start = next.checked_sub(1).map_or(0, |place| strokes[place].index);
    let end = strokes.get(next).map_or(sections, |stroke| stroke.index);
    start..end
}

/// The tone of the matches in these sections. The current match leads.
fn tone(sections: &[Section]) -> Option<HighlightTone> {
    let mut marks = sections.iter().flat_map(|section| &section.marks);
    let first = marks.next()?;
    Some(if first.current || marks.any(|hit| hit.current) {
        HighlightTone::Cool
    } else {
        HighlightTone::Warm
    })
}

/// Where a card of this height goes so that a point in it meets a stroke.
fn card_top(area: Bounds, stroke: f32, within: f32, height: f32) -> f32 {
    (stroke - within).min(area.bottom - height).max(area.top)
}

/// The heading after a key, if it is one that moves along the ruler.
fn step(key: &str, row: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "up" => Some(row.saturating_sub(1)),
        "down" => Some((row + 1).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

impl Host {
    /// Go to a heading, or list the matches in its section if it has any.
    fn use_ruler(
        &mut self,
        epoch: usize,
        row: usize,
        markers: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scene) = &self.workspace else { return };
        let Some(section) = scene.search.view().sections().get(row) else {
            return;
        };
        let action = if markers && !section.marks.is_empty() {
            Action::Markers(Some(row))
        } else {
            Action::Find(section.heading.jump.clone())
        };
        self.workspace_action(epoch, Control::Ruler.into(), action, window, cx);
    }

    fn browse_ruler(&mut self, epoch: usize, row: usize, cx: &mut Context<Self>) {
        if let Some(scene) = &mut self.workspace
            && scene.accepts(epoch, Control::Ruler.into())
        {
            scene.search.ruler.row = Some(row);
            scene.search.ruler.hover = None;
            self.tab_navigation = true;
            cx.notify();
        }
    }

    /// Escape steps back from the matches to the ruler, then to the text.
    pub(super) fn leave_ruler(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(escape) = modal::Escape::from_event(event) else {
            return false;
        };
        let Some(scene) = &mut self.workspace else {
            return false;
        };
        let ruler = Key::from(Control::Ruler);
        let listed = scene.search.ruler.open.is_some();
        if !scene.accepts(scene.epoch, ruler)
            || !(listed || scene.focused_key(window) == Some(ruler) && !scene.search.finding())
        {
            return false;
        }
        window.prevent_default();
        cx.stop_propagation();
        if escape == modal::Escape::Fresh {
            if listed {
                let epoch = scene.epoch;
                self.workspace_action(epoch, ruler, Action::Markers(None), window, cx);
            } else {
                scene.pending = Some(Destination::Find(Control::Reading));
                cx.notify();
            }
        }
        true
    }
}

impl Scene<'_, '_> {
    /// The heading the card names, below the pointer or reached with the keys.
    fn ruler_row(&self, sections: &[Section]) -> Option<usize> {
        let search = &self.scene.search;
        let browse = &search.ruler;
        if browse.open.is_some() || self.passive {
            return None;
        }
        let keyed = self.keyboard && self.focused == Some(Control::Ruler.into());
        browse
            .hover
            .or_else(|| keyed.then(|| browse.row.unwrap_or_else(|| search.section(sections))))
            .filter(|&row| row < sections.len())
    }

    pub(super) fn ruler(&self, ruler: &Rc<Ruler>) -> Stateful<Div> {
        let search = &self.scene.search;
        let sections = search.view().sections();
        let bounds = ruler.bounds();
        let current = search.section(sections);
        let active = ruler.active(current);
        let strokes = ruler.strokes().iter().map(|&stroke| {
            let marks = tone(&sections[group(ruler, stroke.index, sections.len())]);
            self.stroke(stroke, bounds, active == Some(stroke.index), marks)
        });
        let base = div()
            .id(("workspace-ruler", self.scene.epoch))
            .absolute()
            .left(px(bounds.left))
            .top(px(bounds.top))
            .w(px(bounds.right - bounds.left))
            .h(px(bounds.bottom - bounds.top))
            .children(strokes);
        if self.passive {
            return base;
        }
        let row = search.ruler.row.unwrap_or(current);
        let count = sections.len();
        let value = marked(
            sections[row.min(count - 1)].heading.landmark.label,
            sections[row.min(count - 1)].marks.len(),
        );
        self.ruler_input(base, ruler, row, count)
            .role(Role::Slider)
            .aria_label(RULER)
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_keyshortcuts(RULER_KEYS)
            .aria_value(value)
            .aria_numeric_value((row + 1) as f64)
            .aria_min_numeric_value(1.)
            .aria_max_numeric_value(count as f64)
            .aria_numeric_value_step(1.)
    }

    fn stroke(
        &self,
        stroke: Stroke,
        bounds: Bounds,
        current: bool,
        marks: Option<HighlightTone>,
    ) -> Div {
        let height = if marks.is_some() {
            3.
        } else {
            stroke.height(current.then_some(stroke.index))
        };
        let color = match marks {
            Some(tone) => self.p.theme.highlight(tone).foreground.rgb,
            None if current => self.p.accent,
            None => self.p.quiet,
        };
        div()
            .absolute()
            .left(px(stroke.left - bounds.left))
            .top(px(stroke.top - bounds.top))
            .w(px(stroke.width))
            .h(px(height))
            .rounded(px(2.))
            .overflow_hidden()
            .bg(rgb(color))
            // A marked heading still shows that the reader is in it.
            .when(current && marks.is_some(), |line| {
                line.child(
                    div()
                        .absolute()
                        .right_0()
                        .top_0()
                        .h_full()
                        .w(px(4.))
                        .bg(rgb(self.p.accent)),
                )
            })
    }

    fn ruler_input(
        &self,
        base: Stateful<Div>,
        ruler: &Rc<Ruler>,
        row: usize,
        count: usize,
    ) -> Stateful<Div> {
        let epoch = self.scene.epoch;
        let key = Key::from(Control::Ruler);
        let focus = &self.scene.focus[&key];
        let (moved, clicked) = (ruler.clone(), ruler.clone());
        let (host, focused) = (self.cx.weak_entity(), focus.clone());
        let pressed = host.clone();
        let base = base
            .cursor_pointer()
            .block_mouse_except_scroll()
            .track_focus(focus)
            .capture_any_mouse_down(self.cx.listener(controls::clear_focus_cues))
            .on_mouse_move(
                self.cx
                    .listener(move |host, event: &MouseMoveEvent, _, cx| {
                        let Some(scene) = &mut host.workspace else {
                            return;
                        };
                        let hover = moved
                            .nearest(event.position.y.into())
                            .filter(|_| scene.accepts(epoch, key));
                        if std::mem::replace(&mut scene.search.ruler.hover, hover) != hover {
                            cx.notify();
                        }
                    }),
            )
            .on_hover(self.cx.listener(|host, hovered: &bool, _, cx| {
                if !hovered
                    && let Some(scene) = &mut host.workspace
                    && scene.search.ruler.hover.take().is_some()
                {
                    cx.notify();
                }
            }))
            .on_click(
                self.cx
                    .listener(move |host, event: &ClickEvent, window, cx| {
                        // Enter and Space have their own handler below.
                        let ClickEvent::Mouse(click) = event else {
                            return;
                        };
                        if click.up.button != MouseButton::Left {
                            return;
                        }
                        let Some(row) = clicked.nearest(click.up.position.y.into()) else {
                            return;
                        };
                        let markers = click.up.modifiers.shift;
                        let row = host
                            .workspace
                            .as_ref()
                            .filter(|_| markers)
                            .and_then(|scene| {
                                let sections = scene.search.view().sections();
                                group(&clicked, row, sections.len())
                                    .find(|&row| !sections[row].marks.is_empty())
                            })
                            .unwrap_or(row);
                        host.use_ruler(epoch, row, markers, window, cx);
                    }),
            )
            .on_key_down(
                self.cx
                    .listener(move |host, event: &KeyDownEvent, window, cx| {
                        let stroke = &event.keystroke;
                        let mods = stroke.modifiers;
                        if mods.alt || mods.control || mods.platform || mods.function {
                            return;
                        }
                        let go = matches!(stroke.key.as_str(), "enter" | "space");
                        let next = step(&stroke.key, row, count).filter(|_| !mods.shift);
                        if !go && next.is_none() {
                            return;
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                        if let Some(next) = next {
                            host.browse_ruler(epoch, next, cx);
                        } else if !event.is_held {
                            host.tab_navigation = true;
                            host.use_ruler(epoch, row, mods.shift, window, cx);
                        }
                    }),
            )
            .on_a11y_action(accesskit::Action::Focus, move |_, window, cx| {
                let _ = host.update(cx, |host, cx| {
                    if host
                        .workspace
                        .as_ref()
                        .is_some_and(|scene| scene.accepts(epoch, key))
                    {
                        host.tab_navigation = true;
                        window.focus(&focused, cx);
                        cx.notify();
                    }
                });
            })
            .on_a11y_action(accesskit::Action::Click, move |_, window, cx| {
                let _ = pressed.update(cx, |host, cx| {
                    host.tab_navigation = true;
                    host.use_ruler(epoch, row, false, window, cx);
                });
            });
        let base = [
            (accesskit::Action::Decrement, "up"),
            (accesskit::Action::Increment, "down"),
        ]
        .into_iter()
        .fold(base, |base, (action, direction)| {
            let host = self.cx.weak_entity();
            base.on_a11y_action(action, move |_, _, cx| {
                if let Some(next) = step(direction, row, count) {
                    let _ = host.update(cx, |host, cx| host.browse_ruler(epoch, next, cx));
                }
            })
        });
        controls::keyboard_cue(base, self.keyboard, self.p, ButtonKind::Quiet, focus)
    }

    /// The headings around the pointer or the arrow keys. The slider already
    /// speaks the nearest one.
    pub(super) fn ruler_card(&self, ruler: &Ruler, area: Bounds) -> Option<Stateful<Div>> {
        let sections = self.scene.search.view().sections();
        let row = self.ruler_row(sections)?;
        let current = self.scene.search.section(sections);
        let first = row.saturating_sub(NEARBY);
        let shown = &sections[first..(row + NEARBY + 1).min(sections.len())];
        let recipe = surfaces::recipe(self.p, SurfaceRole::Menu);
        let inset = recipe.geometry.inset;
        let height = 2. * inset + shown.len() as f32 * CARD_ROW;
        let within = inset + (row - first) as f32 * CARD_ROW + CARD_ROW / 2.;
        let rows = shown.iter().enumerate().map(|(index, section)| {
            let index = first + index;
            let marks = section.marks.len();
            div()
                .h(px(CARD_ROW))
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(6.))
                .text_color(rgb(if index == current {
                    self.p.accent
                } else if index == row {
                    self.p.ink
                } else {
                    self.p.quiet
                }))
                .when(index == row, |line| line.font_weight(FontWeight::SEMIBOLD))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(gpui::Text::new_inaccessible(
                            section.heading.landmark.label.into(),
                        )),
                )
                .children((marks > 0).then(|| {
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .child(gpui::Text::new_inaccessible(marks.to_string().into()))
                }))
        });
        let (left, width) = beside(ruler, area);
        Some(
            surfaces::paint(div().id("workspace-ruler-headings"), recipe)
                .absolute()
                .left(left)
                .top(px(card_top(area, stroke_top(ruler, row), within, height)))
                .w(width)
                .p(px(inset))
                .flex()
                .flex_col()
                .text_size(px(LABEL_SIZE))
                .children(rows),
        )
    }

    /// The matches in one section, after its heading.
    pub(super) fn section_markers(&self, ruler: &Ruler, area: Bounds) -> Option<Stateful<Div>> {
        let row = self.scene.search.ruler.open?;
        let section = self.scene.search.view().sections().get(row)?;
        let count = section.marks.len();
        let label = section.heading.landmark.label;
        let recipe = surfaces::recipe(self.p, SurfaceRole::Menu);
        let (left, width) = beside(ruler, area);
        let height = PANEL_HEIGHT.min(area.bottom - area.top);
        let heading = self
            .button(
                Control::SectionHeading.into(),
                label,
                ButtonKind::Quiet,
                Action::Find(section.heading.jump.clone()),
            )
            .w_full()
            .flex_none()
            .justify_start()
            .px(px(7.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(super::strip::filename(label));
        let marks = section.marks.iter().enumerate().map(|(index, hit)| {
            let excerpt = hit.excerpt();
            let action = Action::Find(hit.select.clone());
            self.match_row(
                Control::Mark(index),
                index,
                excerpt,
                hit.current,
                action,
                None,
            )
        });
        Some(
            surfaces::paint(div().id("workspace-section-matches"), recipe)
                .absolute()
                .left(left)
                .top(px(card_top(area, stroke_top(ruler, row), 23., height)))
                .w(width)
                .max_h(px(height))
                .p(px(recipe.geometry.inset))
                .flex()
                .flex_col()
                .overflow_y_scroll()
                .track_scroll(&self.scene.search.ruler.scroll)
                .occlude()
                .role(Role::Group)
                .aria_label(MARKERS)
                .on_mouse_down_out(self.cx.listener(|host, _: &MouseDownEvent, _, cx| {
                    if let Some(scene) = &mut host.workspace
                        && scene.search.ruler.open.take().is_some()
                    {
                        cx.notify();
                    }
                }))
                .on_key_down(
                    self.cx
                        .listener(move |host, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.modifiers.modified() {
                                return;
                            }
                            let Some(scene) = &host.workspace else {
                                return;
                            };
                            let place = match scene.focused_key(window) {
                                Some(Key::Find(Control::SectionHeading)) => 0,
                                Some(Key::Find(Control::Mark(index))) => index + 1,
                                _ => return,
                            };
                            let Some(next) = step(&event.keystroke.key, place, count + 1) else {
                                return;
                            };
                            let key: Key = next
                                .checked_sub(1)
                                .map_or(Control::SectionHeading, Control::Mark)
                                .into();
                            window.prevent_default();
                            cx.stop_propagation();
                            if scene.accepts(scene.epoch, key) {
                                window.focus(&scene.focus[&key], cx);
                                host.tab_navigation = true;
                                cx.notify();
                            }
                        }),
                )
                .child(heading)
                .children(marks),
        )
    }
}

/// The left edge and width of what opens beside the ruler.
fn beside(ruler: &Ruler, area: Bounds) -> (Pixels, Pixels) {
    let right = ruler.bounds().left - CARD_GAP;
    let width = CARD_WIDTH.min((right - area.left - CARD_GAP).max(0.));
    (px(right - width), px(width))
}

fn stroke_top(ruler: &Ruler, row: usize) -> f32 {
    let strokes = ruler.strokes();
    let next = strokes.partition_point(|stroke| stroke.index <= row);
    strokes[next.saturating_sub(1)].top
}

#[cfg(test)]
mod tests {
    use super::super::{Collection, DocumentId, Sample, finder::search_scene};
    use super::*;
    use std::collections::HashMap;

    const AREA: Bounds = Bounds {
        left: 0.,
        top: 101.,
        right: 430.,
        bottom: 331.,
    };

    fn survey(query: &str) -> Workspace {
        let mut scene = search_scene(query);
        let switch = scene.documents.view().switch(DocumentId::Survey);
        assert!(scene.documents.activate(switch.expect("open tab")));
        scene.search.bind_document(&scene.documents.view(), false);
        let open = scene.search.view().open_from_reading();
        scene.activate_find(Control::Open.into(), open);
        let target = scene.search.view().target();
        assert!(scene.search.finder.set_query(&target, query));
        scene.search.ruler.shown = true;
        scene
    }

    fn fit(scene: &Workspace, area: Bounds) -> Ruler {
        let sections = scene.search.view().sections();
        ruler::fit(area, true, sections, |section| {
            section.heading.landmark.depth
        })
        .expect("room for the ruler")
    }

    #[test]
    fn layout_survives_repaint_and_query_changes_but_tracks_the_pane_and_outline() {
        let mut scene = survey("north point");
        let search = &mut scene.search;
        let first = search.layout_ruler(AREA, true).expect("ruler");
        search.ruler.hover = Some(2);
        let target = search.view().target();
        assert!(search.finder.set_query(&target, "gulls"));
        let again = search.layout_ruler(AREA, true).expect("same ruler");
        assert!(Rc::ptr_eq(&first, &again));
        assert_eq!(search.ruler.hover, Some(2));
        let short = Bounds {
            bottom: AREA.top + 48.,
            ..AREA
        };
        let resized = search.layout_ruler(short, true).expect("short ruler");
        assert!(resized.strokes().len() < first.strokes().len());
        assert!(search.layout_ruler(short, false).is_none());
        assert!(search.layout_ruler(short, true).is_some());
        let mut document = search.view().document();
        document.outline = &[];
        search.finder.bind(document);
        assert!(search.layout_ruler(short, true).is_none());
    }

    #[test]
    fn the_results_sheet_hides_the_ruler_on_first_paint_and_resize() {
        let mut scene = survey("north point");
        super::super::finder::show_results(&mut scene);
        for width in [430., 1080., 430.] {
            scene.show(scene.shown(width), width);
            let visible = scene.search.layout_ruler(AREA, true).is_some();
            scene.settle_ruler(visible, Some(Control::Ruler.into()));
            assert_eq!(visible, width == 1080.);
            assert_eq!(scene.accepts(scene.epoch, Control::Ruler.into()), visible);
            if visible {
                assert!(scene.open_markers(Some(1)));
            } else {
                assert!(scene.search.ruler.open.is_none());
                for control in [Control::Ruler, Control::SectionHeading, Control::Mark(0)] {
                    assert!(!scene.accepts(scene.epoch, control.into()));
                    assert_eq!(scene.search.find_focus(control), Control::Query);
                }
                assert!(!scene.accepts(scene.epoch, Control::Marker.into()));
            }
        }
    }

    #[test]
    fn escape_returns_to_the_clicked_heading_before_the_next_shift_enter() {
        let mut scene = survey("north point");
        let ruler = Control::Ruler.into();
        scene.search.ruler.row = Some(6);
        assert!(scene.change(Action::Markers(Some(1)), ruler));
        scene.settle_ruler(true, Some(ruler));
        assert!(scene.change(Action::Markers(None), ruler));
        scene.settle_ruler(true, Some(Control::Mark(0).into()));
        scene.pending = None;
        scene.settle_ruler(true, Some(ruler));
        let row = scene.search.ruler.row;
        assert_eq!(row, Some(1));
        assert!(scene.change(Action::Markers(row), ruler));
        assert_eq!(scene.search.ruler.open, Some(1));
    }

    #[test]
    fn a_heading_jumps_and_a_marked_one_lists_its_matches() {
        let mut scene = survey("north point");
        let sections = scene.search.view().sections();
        assert_eq!(sections.len(), 7);
        let row = sections
            .iter()
            .rposition(|section| !section.marks.is_empty())
            .expect("a marked section");
        let empty = sections
            .iter()
            .position(|section| section.marks.is_empty())
            .expect("a section without matches");
        let marks = sections[row].marks.len();
        let heading = &sections[row].heading;
        let offset = heading.landmark.offset;
        let jump = heading.jump.clone();

        let ruler = Key::from(Control::Ruler);
        assert!(!scene.change(Action::Markers(Some(empty)), ruler));
        assert!(scene.change(Action::Markers(Some(row)), ruler));
        assert!(matches!(
            scene.pending,
            Some(Destination::Find(Control::SectionHeading))
        ));
        assert!(scene.accepts(scene.epoch, Control::SectionHeading.into()));
        assert!(scene.accepts(scene.epoch, Control::Mark(marks - 1).into()));
        assert!(!scene.accepts(scene.epoch, Control::Mark(marks).into()));
        // Escape goes back to the ruler, which stays in place.
        assert!(scene.change(Action::Markers(None), ruler));
        assert!(matches!(
            scene.pending,
            Some(Destination::Find(Control::Ruler))
        ));
        assert!(!scene.accepts(scene.epoch, Control::Mark(0).into()));

        assert!(scene.change(Action::Markers(Some(row)), ruler));
        let effect = scene
            .activate_find(Control::SectionHeading.into(), jump)
            .expect("go to the heading");
        assert_eq!(effect.reveal, Some(offset));
        assert_eq!(scene.search.ruler.open, None);
        assert!(scene.search.view().back().is_some());
        let sections = scene.search.view().sections();
        assert_eq!(scene.search.section(sections), row);
    }

    #[test]
    fn the_ruler_leaves_with_its_window_and_takes_its_list_along() {
        let mut scene = survey("north point");
        scene.search.ruler.open = Some(1);
        assert!(scene.search.marks() > 0);
        scene.search.settle_ruler(true, None);
        assert_eq!(scene.search.ruler.open, Some(1));
        scene.search.settle_ruler(false, None);
        assert_eq!(scene.search.ruler.open, None);
        assert!(!scene.accepts(scene.epoch, Control::Ruler.into()));

        // One heading, or none, needs no ruler.
        let documents = Collection::new(Sample::Single);
        let mut scene = Workspace::with_focus(HashMap::new());
        scene.search.bind_document(&documents.view(), false);
        assert!(scene.search.fit_ruler(AREA).is_none());
    }

    #[test]
    fn a_crowded_stroke_stands_for_the_sections_it_hides() {
        let scene = survey("north point");
        let sections = scene.search.view().sections();
        let roomy = fit(&scene, AREA);
        assert_eq!(roomy.strokes().len(), sections.len());
        for row in 0..sections.len() {
            assert_eq!(group(&roomy, row, sections.len()), row..row + 1);
        }
        let short = Bounds {
            bottom: AREA.top + 48.,
            ..AREA
        };
        let crowded = fit(&scene, short);
        assert!(crowded.strokes().len() < sections.len());
        let mut covered = 0;
        for stroke in crowded.strokes() {
            let group = group(&crowded, stroke.index, sections.len());
            assert_eq!(group.start, covered);
            covered = group.end;
        }
        assert_eq!(covered, sections.len());
        assert!(tone(sections).is_some());
    }

    #[test]
    fn cards_stay_beside_the_ruler_and_inside_the_text() {
        let scene = survey("gulls");
        let ruler = fit(&scene, AREA);
        let (left, width) = beside(&ruler, AREA);
        assert!(left >= px(0.));
        assert!(left + width < px(ruler.bounds().left));
        for row in 0..7 {
            let top = card_top(AREA, stroke_top(&ruler, row), 23., PANEL_HEIGHT);
            assert!(top >= AREA.top && top + PANEL_HEIGHT <= AREA.bottom);
        }
        assert_eq!(step("down", 6, 7), Some(6));
        assert_eq!(step("up", 0, 7), Some(0));
        assert_eq!(step("end", 0, 7), Some(6));
        assert_eq!(step("enter", 0, 7), None);
        assert_eq!(step("down", 0, 0), None);
    }
}
