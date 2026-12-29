use super::*;
use crate::icon::{self, Hint, Icon, IconSize};
use gpui::{FontWeight, Toggled};
use pell_design::appearance::{BorderPolicy, ColorScheme};

impl Menu {
    fn preview(&self, l: &Layout<'_>, g: &Grid<'_, '_>, p: Palette) -> Option<Div> {
        let a = self.hover.or(self.cursor)?;
        if a.clip()
            || a == ResetAll
            || a == Rename
            || SORTS.contains(&a)
            || self.reason(a, g).is_some()
        {
            return None;
        }
        let left = l.gutter().end;
        let right = l
            .columns()
            .into_iter()
            .rev()
            .find_map(|r| r.last())
            .and_then(|i| l.column(i))?
            .end;
        let top = l.heading().start;
        let bottom = l
            .rows()
            .last()
            .and_then(|i| l.row(i))
            .map_or(l.heading().end, |r| r.end);
        if a.row() {
            let index = g.display_row(self.target.row?)?;
            let mut r = l.row(index)?;
            if index != 0 || !g.header() {
                r.start = r.start.max(l.body_top());
            }
            let y = if a == Below { r.end } else { r.start };
            return Some(if a == DeleteRow {
                edges::mark(left, r.start, right - left, r.end - r.start, p.danger).opacity(0.20)
            } else {
                edges::Guide::Row(right).line((left, y), p)
            });
        }
        let mut col = l.column(self.target.col)?;
        if self.target.col >= l.columns()[0].end {
            col.start = col.start.max(l.boundary());
        }
        if col.start >= col.end {
            return None;
        }
        let x = if a == Right { col.end } else { col.start };
        Some(if matches!(a, Left | Right) {
            edges::Guide::Column(bottom).line((x, top), p)
        } else {
            edges::mark(
                col.start,
                top,
                col.end - col.start,
                bottom - top,
                if a.deletion() { p.danger } else { p.accent },
            )
            .opacity(0.16)
        })
    }

    fn button(&self, a: Action, g: &Grid<'_, '_>, p: Palette, cx: &Context<Host>) -> Stateful<Div> {
        let disabled = self.reason(a, g);
        let sure = disabled.is_none() && self.confirm.is_some_and(|(key, _)| key == a);
        let (name, symbol) = a.label();
        let radio = SORTS.contains(&a);
        let small = radio || matches!(a, Plus | Minus | Reset);
        let selected = radio && self.order(g) == Some(a);
        let (count, hidden) = self.counts(a);
        let label = if sure {
            text::amount(count, hidden, true)
        } else {
            name.to_owned()
        };
        let hint = if a.clip() {
            a.shortcut().to_owned()
        } else if let Some(reason) = disabled {
            reason.into()
        } else if a.deletion() && !sure {
            text::amount(count, hidden, false)
        } else if matches!(a, Above | Below) && g.order().is_some() {
            text::anchor(self.target.row.unwrap_or_default(), a == Below)
        } else {
            String::new()
        };
        let accessible = if let Some(reason) = disabled {
            format!("{label}, {reason}")
        } else if hint.is_empty() {
            label.clone()
        } else {
            format!("{label}, {hint}")
        };
        let id = self.input.entity_id();
        let dark = p.theme.scheme == ColorScheme::Dark;
        let contrast = p.theme.borders == BorderPolicy::HighContrast;
        let ink = if disabled.is_some() {
            p.disabled
        } else if a.deletion() {
            p.danger
        } else if selected {
            p.accent
        } else {
            p.ink
        };
        let secondary = if disabled.is_some() || a.deletion() || selected || contrast {
            ink
        } else {
            p.quiet
        };
        let hot = if a.deletion() {
            rgb(p.danger).opacity(0.09)
        } else {
            rgb(p.hover).opacity(1.)
        };
        let mut b = div()
            .id(("structure-option", a as usize))
            .role(Role::Button)
            .aria_label(SharedString::from(accessible))
            .flex()
            .items_center()
            .justify_center()
            .text_color(rgb(ink))
            .when(radio, |b| {
                b.role(Role::RadioButton).aria_toggled(if selected {
                    Toggled::True
                } else {
                    Toggled::False
                })
            })
            .when(selected, |b| {
                b.bg(rgb(crate::controls::panel::raised(p)))
                    .shadow_sm()
                    .when(contrast, |b| b.border_1().border_color(rgb(p.accent)))
            })
            .when(sure, |b| {
                b.bg(rgb(p.danger).opacity(if dark { 0.15 } else { 0.12 }))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!sure && !selected && self.cursor == Some(a), |b| b.bg(hot))
            .on_hover(cx.listener(move |host, over: &bool, _, cx| {
                if let Some(m) = host
                    .table
                    .as_mut()
                    .and_then(|s| s.structure.menu.as_mut())
                    .filter(|m| m.input.entity_id() == id)
                {
                    if *over {
                        m.hover = Some(a);
                        m.cursor = None;
                        if m.confirm.is_some_and(|(x, _)| x != a) {
                            m.confirm = None;
                        }
                    } else {
                        pointer_exit(a, &mut m.hover, &mut m.confirm);
                    }
                    cx.notify();
                }
            }));
        if disabled.is_none() {
            b = b
                .track_focus(&self.handles[a as usize])
                .cursor_pointer()
                .when(!sure && !selected, |b| b.hover(|s| s.bg(hot)))
                .focus_visible(|s| s.border_1().border_color(rgb(p.focus)))
                .on_click(cx.listener(move |host, _, w, cx| host.menu_action(id, a, w, cx)));
        } else {
            b = b.a11y_synthetic_children(|b| b.parent_node().set_disabled());
        }
        if small {
            b.h(px(24.))
                .rounded(px(6.))
                .when(radio, |b| b.flex_1())
                .when(!radio, |b| {
                    b.flex_none().w(px(if a == Reset { 22. } else { 30. }))
                })
                .tooltip(move |_, cx| cx.new(|_| Hint(p, name.into())).into())
                .child(icon::icon(
                    symbol,
                    if a == Reset {
                        IconSize::Small
                    } else {
                        IconSize::Large
                    },
                    secondary,
                ))
        } else {
            b.flex_none()
                .w_full()
                .h(px(28.))
                .gap(px(9.))
                .px(px(8.))
                .rounded(px(7.))
                .text_size(px(13.))
                .child(icon::icon(symbol, IconSize::Small, secondary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(sure && label.chars().count() > 23, |d| d.text_size(px(11.)))
                        .child(label),
                )
                .when(!hint.is_empty(), |b| {
                    b.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(if disabled.is_some() {
                                p.disabled
                            } else {
                                p.quiet
                            }))
                            .child(hint),
                    )
                })
        }
    }

    fn control(&self, sort: bool, g: &Grid<'_, '_>, p: Palette, cx: &Context<Host>) -> Div {
        let button = |a| self.button(a, g, p, cx);
        let (name, symbol) = if sort {
            (
                pell_views::presentation::table_tools::SORT,
                Icon::ColumnSort,
            )
        } else {
            Width.label()
        };
        let mut track = div()
            .id(if sort {
                "structure-sort"
            } else {
                "structure-stepper"
            })
            .flex()
            .flex_none()
            .items_center()
            .w(px(114.))
            .h(px(28.))
            .p(px(2.))
            .rounded(px(8.))
            .bg(rgb(p.hover))
            .when(p.theme.borders == BorderPolicy::HighContrast, |d| {
                d.border_1().border_color(rgb(p.line)).p(px(1.))
            });
        if sort {
            track = track
                .role(Role::RadioGroup)
                .aria_label(name)
                .children(SORTS.map(button));
        } else {
            let input =
                TextField::element(&self.input, "structure-width", text::WIDTH, p, true, cx)
                    .h(px(24.))
                    .w(px(50.))
                    .px(px(4.))
                    .rounded(px(6.))
                    .border_0()
                    .bg(gpui::transparent_black())
                    .hover(|s| s.bg(rgb(p.hover)))
                    .focus(|s| s.bg(rgb(p.card)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|host, _, _, cx| {
                            if let Some(m) =
                                host.table.as_mut().and_then(|s| s.structure.menu.as_mut())
                            {
                                m.cursor = Some(Width);
                                m.confirm = None;
                                cx.notify();
                            }
                        }),
                    );
            track = track.child(button(Minus)).child(input).child(button(Plus));
        }
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(9.))
            .h(px(32.))
            .pl(px(8.))
            .pr(px(2.))
            .text_size(px(13.))
            .child(icon::icon(symbol, IconSize::Small, p.quiet))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .gap(px(3.))
                    .items_center()
                    .child(name)
                    .when(!sort && self.reset, |d| d.child(button(Reset))),
            )
            .child(track)
    }

    pub(in super::super) fn render(
        &self,
        g: &Grid<'_, '_>,
        l: &Layout<'_>,
        (w, h): Point,
        p: Palette,
        base: &crate::surfaces::Layer,
        cx: &Context<Host>,
    ) -> Stateful<Div> {
        let toolbar = self.target.part == Part::Toolbar;
        let width = (if toolbar || self.target.part == Part::Heading {
            248_f32
        } else {
            224.
        })
        .min((w - 16.).max(1.));
        let row_title = if g.header() && self.target.row == Some(0) {
            text::HEADER.to_owned()
        } else {
            text::row(self.target.row.unwrap_or_default())
        };
        let title = match self.target.part {
            Part::Toolbar => text::TITLE.to_owned(),
            Part::Cell => text::CELL.to_owned(),
            Part::Row => row_title.clone(),
            Part::Many => text::cells(self.target.count),
            Part::Heading => self.column_title.clone(),
        };
        let mut body = div()
            .id("table-structure-list")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .size_full();
        let inset = pell_design::appearance::MENU_INSET;
        let mut height = 2. * inset;
        for (i, &line) in self.lines.iter().enumerate() {
            height += line.height();
            body = match line {
                Line::Command(a) => body.child(self.button(a, g, p, cx)),
                Line::Size | Line::Sort => body.child(self.control(line == Line::Sort, g, p, cx)),
                Line::Gap => body.child(div().flex_none().h(px(line.height()))),
                _ => {
                    let label = match line {
                        Line::Row => row_title.clone(),
                        Line::Column => self.column_title.clone(),
                        Line::Cells => text::cells(self.target.count),
                        Line::Table => text::TABLE.to_owned(),
                        _ => unreachable!(),
                    };
                    let gap = if i == 0 {
                        0.
                    } else if toolbar {
                        8.
                    } else {
                        14.
                    };
                    height += gap;
                    body.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .mt(px(gap))
                            .h(px(line.height()))
                            .px(px(8.))
                            .text_size(px(12.))
                            .text_color(rgb(p.quiet))
                            .child(div().truncate().child(label)),
                    )
                }
            }
        }
        let height = height.min((h - 16.).max(1.));
        let (x, y) = self.at.unwrap_or(((w - width) * 0.5, h - height - 66.));
        let x = if self.at.is_some() && x + width + 8. > w {
            x - width - 4.
        } else {
            x
        };
        let preview = self.preview(l, g, p);
        // The preview is drawn after the grid. Never sample through an
        // unrecorded insertion line or destructive wash.
        let layer = if preview.is_some() {
            crate::surfaces::Layer::default()
        } else {
            base.above()
        };
        div()
            .id("structure-dismiss")
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|host, _, w, cx| {
                host.close_structure(w, cx);
                cx.stop_propagation();
            }))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .children(preview)
            .child(
                layer
                    .floating_shell(
                        p,
                        pell_design::appearance::SurfaceRole::Menu,
                        p.theme.shape.surface_radius,
                    )
                    .id("table-structure")
                    .role(Role::Group)
                    .aria_label(SharedString::from(title))
                    .track_focus(&self.root)
                    .absolute()
                    .left(px(x.clamp(8., (w - width - 8.).max(8.))))
                    .top(px(y.clamp(8., (h - height - 8.).max(8.))))
                    .w(px(width))
                    .h(px(height))
                    .p(px(inset))
                    .text_color(rgb(p.ink))
                    .occlude()
                    .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .child(body),
            )
    }
}
