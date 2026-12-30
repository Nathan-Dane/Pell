use super::{GROUP, HISTORY_WIDTH, Message, Palette};
use crate::{
    icon::{self, Icon, IconSize},
    surfaces,
};
use gpui::{
    Div, FontFeatures, FontWeight, Pixels, Role, SharedString, Stateful, Styled, TextRun,
    TextStyle, Window, div, prelude::*, px, rgb,
};
use pell_design::ISLAND_INSET;
use pell_design::appearance::SurfaceRole;
use pell_design::placement::{
    self, CLEAR, LowerBounds, LowerInput, LowerLayout, StatusInput, StatusLayout,
};
use pell_views::preferences::StatusCounts;
use pell_views::presentation::{StatusMetrics, TextMetrics, files::labels, table_tools};
use std::sync::{Arc, LazyLock};

const LABEL_SIZE: f32 = 12.;
pub(super) const LINE_HEIGHT: f32 = 16.;
const LABEL_GAP: f32 = 6.;
const ROW_PAD: f32 = 6.;
const SELECTION_GLYPH: f32 = pell_design::appearance::CONTROL_ICON_SIZES[2];
/// The room an icon takes beside the text it explains.
const MARK: f32 = icon::LEAD + LABEL_GAP;
const SEPARATOR: &str = "·";

static TABULAR: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

pub(super) enum Metrics {
    Text(StatusMetrics),
    Table(table_tools::Status),
}

/// More hides the file message itself. Files may instead remove the whole
/// island. Direct Details and a dock leave the same live row mounted.
#[derive(Clone, Copy)]
pub(super) struct Visibility {
    pub panel_cover: bool,
    unmounted: bool,
}

impl Visibility {
    pub(super) fn new(panel: bool, details: bool, unmounted: bool) -> Self {
        Self {
            panel_cover: panel && !details,
            unmounted,
        }
    }

    pub(super) fn covered(self) -> bool {
        self.panel_cover || self.unmounted
    }
}

/// A cover can hide the feedback itself, so compare only visible frames.
/// Once restored, leave the same message quiet on every subsequent repaint.
#[derive(Default)]
pub(crate) struct Attention {
    last: Option<(&'static str, u64)>,
    restored: bool,
}

impl Attention {
    pub(crate) fn live(
        &mut self,
        current: Option<(&'static str, u64)>,
        covered: bool,
    ) -> Option<u64> {
        if covered {
            self.restored = true;
            return None;
        }
        if current != self.last {
            self.last = current;
            self.restored = false;
        }
        current.filter(|_| !self.restored).map(|(_, serial)| serial)
    }
}

/// The pane and mode that decide how much room the lower controls have.
pub(super) struct StatusPane {
    pub counts: StatusCounts,
    pub layer: surfaces::Layer,
    pub width: f32,
    pub source: bool,
    pub sheet_open: bool,
    pub live: Option<u64>,
}

/// Fit the lower controls to the pane. The pane's parent supplies its offset,
/// so there are no side insets to add here.
#[cfg(test)]
pub(super) fn lower(
    width: f32,
    document_width: f32,
    selection_width: Option<f32>,
    source: bool,
    sheet_open: bool,
) -> LowerLayout {
    with_tools(
        width,
        document_width,
        selection_width,
        source,
        sheet_open,
        HISTORY_WIDTH,
    )
}

fn with_tools(
    width: f32,
    document_width: f32,
    selection_width: Option<f32>,
    source: bool,
    sheet_open: bool,
    tools_width: f32,
) -> LowerLayout {
    placement::lower(LowerInput {
        client_width: width,
        left_inset: 0.,
        right_inset: 0.,
        tools_width,
        tools_height: GROUP,
        status: Some(StatusInput {
            side: placement::StatusSide::Right,
            document_width,
            selection_width,
            selection_kind: (source || tools_width > HISTORY_WIDTH)
                .then_some(placement::SelectionKind::Text),
        }),
        sheet_open,
    })
}

pub(super) fn grow_document(layout: &mut LowerLayout, measured_height: f32) {
    let Some(status) = layout.status.as_mut() else {
        return;
    };
    let growth = (measured_height - status.document.height).max(0.);
    status.document.height += growth;
    status.shell.height += growth;
    if let Some(selection) = &mut status.selection {
        selection.bottom += growth;
    }
    clear_status(layout);
}

fn grow_selection(status: &mut StatusLayout, measured_height: f32) {
    if let Some(row) = &mut status.selection {
        let growth = (measured_height - row.height).max(0.);
        row.height += growth;
        status.shell.height += growth;
    }
}

fn clear_status(layout: &mut LowerLayout) {
    if let Some(status) = layout.status {
        layout.clearance = layout
            .clearance
            .max(status.shell.bottom + status.shell.height + CLEAR);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SelectionFit {
    glyph: bool,
    gap: f32,
    wrap: bool,
}

impl SelectionFit {
    fn preferred_width(text: f32, paired: bool) -> f32 {
        text + SELECTION_GLYPH + if paired { 3. * LABEL_GAP } else { LABEL_GAP }
    }

    fn measure(available: f32, text: f32, paired: bool) -> Self {
        let glyph = Self::preferred_width(text, paired) <= available;
        let gaps = if paired { 2. } else { 0. };
        let gap = if !glyph && text + gaps * LABEL_GAP > available {
            2.
        } else {
            LABEL_GAP
        };
        Self {
            glyph,
            gap,
            wrap: !glyph && text + gaps * gap > available,
        }
    }
}

pub(super) fn fit_metrics(
    mut required: f32,
    additions: impl AsRef<[f32]>,
    fits: impl Fn(f32) -> bool,
) -> usize {
    additions
        .as_ref()
        .iter()
        .take_while(|&&width| {
            required += width;
            fits(required)
        })
        .count()
}

/// Measure text wrapped inside a padded row, allowing for device pixel edges.
fn wrapped_height(
    row_width: f32,
    scale: f32,
    snap: impl FnOnce(Pixels) -> Pixels,
    measure_height: impl FnOnce(f32, Pixels) -> f32,
) -> f32 {
    // Measure slightly narrower than the row so a late wrap still has room.
    let wrap_width = (row_width - 2. * ROW_PAD - scale.recip()).max(1.);
    // GPUI snaps each line before laying out wrapped text.
    let height = measure_height(wrap_width, snap(px(LINE_HEIGHT)));
    ((height * scale).ceil() + 1.) / scale
}

/// Wrapped text stays beside centered tools instead of pushing them aside.
fn wrapped_document(
    lane: StatusLayout,
    widest: f32,
    scale: f32,
    snap: impl FnOnce(Pixels) -> Pixels,
    measure_height: impl FnOnce(f32, Pixels) -> f32,
) -> (f32, f32) {
    // Leave room for both edges to snap to device pixels.
    let width = (widest + 2. * ROW_PAD + 2. * scale.recip()).min(lane.centered_width_limit);
    (width, wrapped_height(width, scale, snap, measure_height))
}

fn label_width(window: &Window, text: SharedString, run: TextRun) -> f32 {
    text_width(window, text, run, LABEL_SIZE)
}

fn text_width(window: &Window, text: SharedString, run: TextRun, size: f32) -> f32 {
    window
        .text_system()
        .shape_line(text, px(size), &[run], None)
        .width
        .ceil()
        .into()
}

fn label_height(window: &Window, text: SharedString, run: TextRun, width: f32) -> Pixels {
    let line_height = window.pixel_snap(px(LINE_HEIGHT));
    label_height_at(window, text, run, width, line_height)
}

fn label_height_at(
    window: &Window,
    text: SharedString,
    run: TextRun,
    width: f32,
    line_height: Pixels,
) -> Pixels {
    window
        .text_system()
        .shape_text(text, px(LABEL_SIZE), &[run], Some(px(width)), None)
        .expect("shape status label")
        .iter()
        .map(|line| line.size(line_height).height)
        .sum()
}

pub(crate) fn inspection_notice(
    window: &Window,
    p: Palette,
    pane_width: f32,
    heading: String,
    message: String,
    failed: bool,
    // Each label, and whether it has an icon.
    tools: impl Iterator<Item = (&'static str, bool)>,
) -> (LowerLayout, Div) {
    let style = window.text_style();
    let tools_width = tools
        .enumerate()
        .map(|(index, (label, icon))| {
            let label_width = text_width(
                window,
                label.into(),
                style.to_run(label.len()),
                pell_design::LABEL_SIZE,
            );
            let icon = if icon {
                crate::controls::LABEL_ICON
            } else {
                0.
            };
            let button = (label_width + icon + crate::controls::BUTTON_HORIZONTAL_INSET)
                .max(pell_design::CONTROL_HEIGHT);
            button + if index == 0 { 0. } else { crate::BUTTON_GAP }
        })
        .sum::<f32>()
        + 2. * ISLAND_INSET;
    inspection_status(
        window,
        p,
        pane_width,
        heading,
        (message, None),
        failed,
        tools_width,
    )
}

struct InspectionLabels {
    notice: [(SharedString, Option<Icon>); 2],
    summary: Option<SharedString>,
}

impl InspectionLabels {
    fn new(
        heading: String,
        message: String,
        table: Option<table_tools::Status>,
        failed: bool,
    ) -> Self {
        Self {
            notice: [
                (heading.into(), Some(Icon::Lock)),
                (message.into(), failed.then_some(Icon::Warning)),
            ],
            summary: table.map(|table| table.summary().into()),
        }
    }

    fn rows(&self) -> impl Iterator<Item = (&SharedString, Option<Icon>)> {
        self.notice
            .iter()
            .map(|(text, mark)| (text, *mark))
            .chain(self.summary.iter().map(|text| (text, None)))
    }

    fn elements(&self) -> (Stateful<Div>, Option<gpui::Text>) {
        let [(heading, _), (message, _)] = &self.notice;
        let status = div()
            .id("inspection-status")
            .role(Role::Status)
            .aria_label(format!("{heading} {message}"))
            .a11y_synthetic_children(|builder| {
                builder
                    .parent_node()
                    .set_live(gpui::accesskit::Live::Polite);
            });
        let summary = self
            .summary
            .clone()
            .map(|text| gpui::text!(id = "inspection-table-summary", text));
        (status, summary)
    }
}

pub(crate) fn inspection_status(
    window: &Window,
    p: Palette,
    pane_width: f32,
    heading: String,
    (message, table): (String, Option<table_tools::Status>),
    failed: bool,
    tools_width: f32,
) -> (LowerLayout, Div) {
    let style = window.text_style();
    let width_of =
        |text: &SharedString| label_width(window, text.clone(), style.to_run(text.len()));
    let labels = InspectionLabels::new(heading, message, table, failed);
    let measured = || {
        labels
            .rows()
            .map(|(text, mark)| (text, if mark.is_some() { MARK } else { 0. }))
    };
    let width = measured()
        .map(|(text, mark)| width_of(text) + mark)
        .fold(0., f32::max);
    let layout = inspection_notice_layout(
        pane_width,
        tools_width,
        width,
        window.scale_factor(),
        |height| window.pixel_snap(height),
        |wrap_width, line_height| {
            measured()
                .map(|(text, mark)| {
                    label_height_at(
                        window,
                        text.clone(),
                        style.to_run(text.len()),
                        (wrap_width - mark).max(1.),
                        line_height,
                    )
                })
                .sum::<Pixels>()
                .into()
        },
    );
    let Some(status) = layout.status else {
        return (layout, div());
    };
    let line = |text: gpui::Text, mark: Option<Icon>| {
        let color = match mark {
            Some(Icon::Lock) => p.ink,
            Some(Icon::Warning) => p.danger,
            _ => p.quiet,
        };
        div()
            .w_full()
            .min_w_0()
            .flex_none()
            .flex()
            .justify_end()
            .gap(px(LABEL_GAP))
            .text_color(rgb(color))
            .children(mark.map(icon::text_lead))
            .child(div().min_w_0().flex().flex_col().child(text))
    };
    let (status_node, summary) = labels.elements();
    let reason = labels
        .notice
        .into_iter()
        .map(|(text, mark)| line(gpui::Text::new_inaccessible(text), mark));
    let notice = status_shell(p)
        .absolute()
        .left(px(status.shell.left))
        .bottom(px(status.shell.bottom))
        .w(px(status.shell.width))
        .h(px(status.shell.height))
        .text_size(px(LABEL_SIZE))
        .line_height(px(LINE_HEIGHT))
        .child(
            row(status.document, status.shell)
                .flex()
                .flex_col()
                .whitespace_normal()
                .text_right()
                .child(
                    status_node
                        .w_full()
                        .min_w_0()
                        .flex_none()
                        .flex()
                        .flex_col()
                        .children(reason),
                )
                .children(summary.map(|text| line(text, None))),
        );
    (layout, notice)
}

fn inspection_notice_layout(
    client_width: f32,
    tools_width: f32,
    notice_width: f32,
    scale: f32,
    snap: impl FnOnce(Pixels) -> Pixels,
    measure_height: impl FnOnce(f32, Pixels) -> f32,
) -> LowerLayout {
    let pixel = scale.recip();
    // Leave room for both edges to snap to device pixels.
    let mut layout = inspection_lower(client_width, tools_width, notice_width + 2. * pixel);
    if let Some(status) = layout.status {
        let height = wrapped_height(status.document.width, scale, snap, measure_height);
        grow_document(&mut layout, height);
    }
    layout
}

fn inspection_lower(client_width: f32, tools_width: f32, notice_width: f32) -> LowerLayout {
    placement::lower(LowerInput {
        client_width,
        left_inset: 0.,
        right_inset: 0.,
        tools_width,
        tools_height: GROUP,
        status: Some(StatusInput {
            side: placement::StatusSide::Right,
            document_width: notice_width + 2. * ROW_PAD,
            selection_width: None,
            selection_kind: Some(placement::SelectionKind::Text),
        }),
        sheet_open: false,
    })
}

struct MetricLabels {
    words: SharedString,
    characters: Option<SharedString>,
}

impl MetricLabels {
    fn new(metrics: TextMetrics, counts: StatusCounts) -> Option<Self> {
        if counts == StatusCounts::Hidden {
            return None;
        }
        Some(Self {
            words: metrics.word_label().into(),
            characters: (counts == StatusCounts::WordsAndCharacters)
                .then(|| metrics.character_label().into()),
        })
    }

    fn labels(&self) -> impl Iterator<Item = &SharedString> {
        std::iter::once(&self.words).chain(&self.characters)
    }

    fn widths(&self, window: &Window, style: &TextStyle) -> impl Iterator<Item = f32> {
        self.labels()
            .map(move |label| label_width(window, label.clone(), style.to_run(label.len())))
    }
}

/// Feedback joins the persistent notice only while there is something to report.
fn required_width(feedback: Option<f32>, notice: f32, separator: f32) -> f32 {
    let feedback = feedback.map_or(0., |width| width + separator + 2. * LABEL_GAP);
    2. * ROW_PAD + feedback + notice
}

pub(super) fn layout(
    window: &Window,
    p: Palette,
    (feedback, notice): (Option<(&'static str, Icon)>, &'static str),
    attention: bool,
    metrics: Metrics,
    StatusPane {
        counts,
        layer,
        width,
        source,
        sheet_open,
        live,
    }: StatusPane,
    // Opens the details. It fills the document row and never affects the fit.
    details: Option<Stateful<Div>>,
) -> (LowerLayout, Option<Div>) {
    let scale = window.scale_factor();
    let mut style = window.text_style();
    style.font_features = TABULAR.clone();
    // The icon belongs to what is new. A quiet note shows one for its notice.
    let mark = feedback.map_or(Icon::Info, |(_, icon)| icon);
    let feedback = feedback.map(|(text, _)| {
        let mut run = style.to_run(text.len());
        if attention {
            run.font.weight = FontWeight::MEDIUM;
        }
        (text, run)
    });
    let notice_run = style.to_run(notice.len());
    let separator = label_width(window, SEPARATOR.into(), style.to_run(SEPARATOR.len()));
    let feedback_width = feedback
        .as_ref()
        .map(|(text, run)| label_width(window, (*text).into(), run.clone()));
    let notice_width = label_width(window, notice.into(), notice_run.clone());
    let (text, table, accessible) = match metrics {
        Metrics::Text(metrics) => (
            Some(metrics),
            None,
            if details.is_some() {
                metrics.details_accessible_label()
            } else {
                metrics.document_accessible_label()
            },
        ),
        Metrics::Table(status) => {
            let (summary, accessible) = status.document_labels(details.is_some());
            (None, Some(SharedString::from(summary)), accessible)
        }
    };
    let table_width = table
        .as_ref()
        .map(|label| label_width(window, label.clone(), style.to_run(label.len())));
    let required = required_width(feedback_width, notice_width, separator)
        + table_width.map_or(0., |w| w + separator + 2. * LABEL_GAP);

    // Probe the document lane before introducing selection content.
    let bar = if table.is_some() {
        crate::content::table::tools::bar_width(width)
    } else {
        HISTORY_WIDTH
    };
    let lane = with_tools(width, width, None, source, sheet_open, bar);
    let Some(lane) = lane.status else {
        return (lane, None);
    };
    let fits = |row| row <= lane.centered_width_limit;
    let inline = fits(required);
    let document = text.and_then(|metrics| MetricLabels::new(metrics.document, counts));
    let mut widths = [0.; 2];
    let mut count = 0;
    for width in document
        .iter()
        .flat_map(|labels| labels.widths(window, &style))
    {
        widths[count] = width + separator + 2. * LABEL_GAP;
        count += 1;
    }
    let additions = &widths[..count];
    let metric_count = fit_metrics(required, additions, fits);
    // Words come first. Without room for everything, the icon goes.
    let marked =
        metric_count == additions.len() && fits(required + additions.iter().sum::<f32>() + MARK);

    let (document_width, height) = if inline {
        (
            required
                + additions[..metric_count].iter().sum::<f32>()
                + if marked { MARK } else { 0. },
            LINE_HEIGHT,
        )
    } else {
        wrapped_document(
            lane,
            feedback_width
                .into_iter()
                .chain(table_width)
                .fold(notice_width, f32::max),
            scale,
            |height| window.pixel_snap(height),
            |wrap_width, line_height| {
                let table_height = table.as_ref().map_or(px(0.), |label| {
                    label_height_at(
                        window,
                        label.clone(),
                        style.to_run(label.len()),
                        wrap_width,
                        line_height,
                    )
                });
                f32::from(
                    table_height
                        + feedback
                            .clone()
                            .into_iter()
                            .chain([(notice, notice_run)])
                            .map(|(text, run)| {
                                label_height_at(window, text.into(), run, wrap_width, line_height)
                            })
                            .sum::<Pixels>(),
                )
            },
        )
    };

    let selection = text
        .and_then(|metrics| metrics.selection)
        .filter(|_| source && !sheet_open)
        .and_then(|metrics| MetricLabels::new(metrics, counts));
    let paired = selection
        .as_ref()
        .is_some_and(|labels| labels.characters.is_some());
    let selection_text_width = selection.as_ref().map(|labels| {
        labels.widths(window, &style).sum::<f32>()
            + (if paired { separator } else { 0. })
            + 2. * ROW_PAD
    });
    let mut layout = with_tools(
        width,
        document_width,
        selection_text_width.map(|text| SelectionFit::preferred_width(text, paired)),
        source,
        sheet_open,
        bar,
    );
    grow_document(&mut layout, height);
    let mut selection_fit = None;
    if let Some((status, (labels, text_width))) = layout
        .status
        .as_mut()
        .zip(selection.as_ref().zip(selection_text_width))
        && let Some(row) = status.selection
    {
        let fit = SelectionFit::measure(row.width, text_width, paired);
        if fit.wrap {
            let labels_height = wrapped_height(
                row.width,
                scale,
                |height| window.pixel_snap(height),
                |wrap_width, line_height| {
                    labels
                        .labels()
                        .map(|label| {
                            let run = style.to_run(label.len());
                            label_height_at(window, label.clone(), run, wrap_width, line_height)
                        })
                        .sum::<Pixels>()
                        .into()
                },
            );
            grow_selection(status, labels_height + 3.);
        }
        selection_fit = Some(fit);
        clear_status(&mut layout);
    }
    let quiet = layer.detail(p);
    let Some(bounds) = layout.status else {
        return (layout, None);
    };
    let marked = marked.then(|| icon::text_lead(mark));
    let (feedback_mark, notice_mark) = if feedback.is_some() {
        (marked, None)
    } else {
        (None, marked)
    };
    let feedback = feedback.map(|(text, _)| {
        editor_feedback(feedback_mark, text, live)
            .when(attention, |el| el.font_weight(FontWeight::MEDIUM))
            .text_color(rgb(if attention { p.ink } else { quiet }))
    });
    let sep = || div().text_color(rgb(quiet)).child(SEPARATOR);
    let document = row(bounds.document, bounds.shell)
        .id("document-status")
        .role(Role::Group)
        // The button's name already includes the counts.
        .when(details.is_none(), |el| el.aria_label(accessible.clone()))
        .flex()
        .justify_center()
        .when(inline, |el| {
            el.whitespace_nowrap().items_center().gap(px(LABEL_GAP))
        })
        .when(!inline, |el| el.flex_col().items_end().text_right())
        // Counts lead and collapse first. The disclosure keeps the trailing edge.
        .children(
            document
                .into_iter()
                .flat_map(|labels| std::iter::once(labels.words).chain(labels.characters))
                .take(metric_count)
                .flat_map(|label| [div().text_color(rgb(quiet)).child(label), sep()]),
        )
        .when_some(table, |el, label| {
            el.child(marked_text(None, gpui::Text::new_inaccessible(label)).text_color(rgb(quiet)))
                .when(inline, |el| el.child(sep()))
        })
        .when_some(feedback, |el, feedback| {
            el.child(feedback).when(inline, |el| el.child(sep()))
        })
        .child(marked_text(notice_mark, gpui::text!(id = "notice", notice)));
    let shell = layer
        .shell(p)
        .absolute()
        .left(px(bounds.shell.left))
        .bottom(px(bounds.shell.bottom))
        .w(px(bounds.shell.width))
        .h(px(bounds.shell.height))
        .text_size(px(LABEL_SIZE))
        .line_height(px(LINE_HEIGHT))
        .font_features(TABULAR.clone())
        .when_some(
            bounds.selection.zip(selection).zip(selection_fit),
            |el, ((selection, MetricLabels { words, characters }), fit)| {
                el.child(
                    row(selection, bounds.shell)
                        .id("selection-status")
                        .role(Role::Group)
                        .aria_label(
                            text.and_then(StatusMetrics::selection_accessible_label)
                                .expect("visible selection"),
                        )
                        .flex()
                        .when(!fit.wrap, |row| {
                            row.whitespace_nowrap().items_center().gap(px(fit.gap))
                        })
                        .when(fit.wrap, |row| row.flex_col().justify_center())
                        .pb(px(3.))
                        .when(fit.glyph, |row| {
                            row.child(icon::icon(Icon::Selection, IconSize::Large, p.accent))
                        })
                        .child(
                            div()
                                .max_w_full()
                                .flex_none()
                                .text_color(rgb(p.ink))
                                .child(words),
                        )
                        .when_some(characters, |row, chars| {
                            row.when(!fit.wrap, |row| row.child(sep().flex_none()))
                                .child(
                                    div()
                                        .max_w_full()
                                        .flex_none()
                                        .text_color(rgb(quiet))
                                        .child(chars),
                                )
                        }),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(ISLAND_INSET))
                        .right(px(ISLAND_INSET))
                        .bottom(px(
                            bounds.document.bottom + bounds.document.height - bounds.shell.bottom
                        ))
                        .h(px(1.))
                        .bg(rgb(p.line)),
                )
            },
        )
        // Paint the button's fill beneath the text, which takes no input.
        .children(
            details
                .map(|button| place(button, bounds.document, bounds.shell).aria_label(accessible)),
        )
        .child(document);
    (layout, Some(shell))
}

fn place<E: Styled>(element: E, bounds: LowerBounds, shell: LowerBounds) -> E {
    element
        .absolute()
        .left(px(bounds.left - shell.left))
        .bottom(px(bounds.bottom - shell.bottom))
        .w(px(bounds.width))
        .h(px(bounds.height))
}

/// Text in the status row, after its icon if there is room for one. Text in a
/// flex row never gets narrower than its longest line, so it needs a block that
/// can shrink. Otherwise a long message is cut off instead of wrapping.
fn marked_text(mark: Option<Div>, text: impl IntoElement) -> Div {
    let text = div().min_w_0().max_w_full().child(text);
    match mark {
        Some(mark) => div()
            .max_w_full()
            .flex()
            .gap(px(LABEL_GAP))
            .child(mark)
            .child(text),
        None => text,
    }
}

fn row(bounds: LowerBounds, shell: LowerBounds) -> Div {
    // Clip to the inset row bounds to contain content inside the shell corners.
    place(div(), bounds, shell)
        .overflow_hidden()
        .px(px(ROW_PAD))
}

/// The widest text in a file message, with a little room for rounding.
pub(super) fn notice_room(pane_width: f32) -> f32 {
    (pane_width - 2. * CLEAR - 2. * ROW_PAD - MARK - 3.).max(1.)
}

pub(super) fn notice_height(text: Pixels) -> Pixels {
    text + px(2. * ROW_PAD)
}

/// What fits on screen. Only a name is ever shortened.
fn notice_text(
    window: &Window,
    message: &SharedString,
    named: Option<&super::FileNotice>,
    room: f32,
) -> SharedString {
    named.map_or_else(
        || message.clone(),
        |notice| {
            notice.fit(room, |text| {
                let run = window.text_style().to_run(text.len());
                label_width(window, text.to_owned().into(), run)
            })
        },
    )
}

fn editor_feedback(mark: Option<Div>, text: &'static str, attempt: Option<u64>) -> Stateful<Div> {
    let live = attempt.is_some();
    let value_only = live && cfg!(target_os = "macos");
    marked_text(mark, feedback_text(text, value_only))
        .id(match attempt {
            Some(serial) if value_only && serial != 0 => {
                gpui::ElementId::from(("editor-feedback", serial))
            }
            _ => "editor-feedback".into(),
        })
        .when(live, |el| {
            el.role(Role::Status)
                .when(value_only, |el| el.aria_value(text))
                .a11y_synthetic_children(|b| polite_notice(b.parent_node()))
        })
}

// When there is no live parent value, the visible text remains readable.
fn feedback_text(text: &'static str, value_only: bool) -> gpui::Text {
    if value_only {
        gpui::Text::new_inaccessible(text.into())
    } else {
        gpui::text!(id = "status", text)
    }
}

fn polite_notice(node: &mut gpui::accesskit::Node) {
    node.set_live(gpui::accesskit::Live::Polite);
}

/// A background save can fail without any other sign that it ended.
fn announces(id: &str) -> bool {
    matches!(id, "style-save" | "settings-issue")
}

/// Screen readers get the whole message, whatever fits on screen.
fn notice_face(p: Palette, message: Message, shown: SharedString) -> Stateful<Div> {
    let close_message = message.id == "file-failure"
        && matches!(
            &*message.text,
            labels::CLOSE_STOPPED | labels::CLOSE_COMPOSING
        );
    let value_only = cfg!(target_os = "macos") || close_message;
    status_shell(p)
        .id(message.id)
        .px(px(ROW_PAD))
        .py(px(ROW_PAD))
        .text_size(px(LABEL_SIZE))
        .line_height(px(LINE_HEIGHT))
        .whitespace_normal()
        .role(Role::Status)
        // The macOS adapter announces changes to the live value.
        .when(value_only || announces(message.id), |face| {
            face.aria_value(message.text.clone())
        })
        .when(!value_only, |face| face.aria_label(message.text))
        .a11y_synthetic_children(|b| polite_notice(b.parent_node()))
        .flex()
        .gap(px(LABEL_GAP))
        .child(icon::text_lead(message.icon))
        .child(div().min_w_0().child(gpui::Text::new_inaccessible(shown)))
}

/// A file message that fills the width of the surface listing it.
pub(super) fn listed_notice(
    window: &Window,
    p: Palette,
    message: Message,
    named: Option<&super::FileNotice>,
    width: f32,
) -> Stateful<Div> {
    let room = (width - 2. * ROW_PAD - MARK - 3.).max(1.);
    let shown = notice_text(window, &message.text, named, room);
    notice_face(p, message, shown).flex_none().w_full()
}

/// A file message over the document pane, and where it ends.
pub(super) fn file_notice(
    window: &Window,
    p: Palette,
    message: Message,
    named: Option<&super::FileNotice>,
    top: Pixels,
    pane_width: f32,
) -> (Pixels, Stateful<Div>) {
    let run = |text: &str| window.text_style().to_run(text.len());
    let shown = notice_text(window, &message.text, named, notice_room(pane_width));
    let available = (pane_width - 2. * CLEAR).max(1.);
    let width =
        (label_width(window, shown.clone(), run(&shown)) + MARK + 2. * ROW_PAD + 3.).min(available);
    let text_width = (width - MARK - 2. * ROW_PAD).max(1.);
    let height = notice_height(label_height(window, shown.clone(), run(&shown), text_width));
    let warning = notice_face(p, message, shown)
        .absolute()
        .top(top)
        .right(px(CLEAR))
        .w(px(width));
    (top + height, warning)
}

fn status_shell(p: Palette) -> Div {
    surfaces::paint(div(), surfaces::recipe(p, SurfaceRole::Island))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polite_node(face: Stateful<Div>) -> (gpui::ElementId, gpui::accesskit::Node) {
        use gpui::{
            Element,
            accesskit::{Live, Node},
        };
        assert_eq!(face.a11y_role(), Some(Role::Status));
        let mut node = Node::new(Role::Status);
        face.write_a11y_info(&mut node);
        // GPUI applies the synthetic parent callback after the element.
        polite_notice(&mut node);
        assert_eq!(node.live(), Some(Live::Polite));
        (Element::id(&face).expect("status id"), node)
    }

    #[test]
    fn more_and_covering_files_restore_readable_feedback_without_a_live_value() {
        use gpui::Element;
        let text = "Nothing inserted.";
        let warning = Some((text, 1));
        let visible = Visibility::new(false, false, false);
        let more = Visibility::new(true, false, false);
        let files = Visibility::new(false, false, true);
        for (cover, hidden) in [(more, None), (files, warning)] {
            let mut attention = Attention::default();
            assert_eq!(attention.live(warning, visible.covered()), Some(1));
            assert_eq!(attention.live(hidden, cover.covered()), None);
            for _ in 0..2 {
                let restored = attention.live(warning, visible.covered());
                assert_eq!(restored, None);
                assert_eq!(editor_feedback(None, text, restored).a11y_role(), None);
                let mut node = gpui::accesskit::Node::new(Role::Label);
                feedback_text(text, false).write_a11y_info(&mut node);
                assert_eq!(node.value(), Some(text));
                assert_eq!(node.live(), None);
            }
            assert_eq!(attention.live(None, false), None);
            assert_eq!(attention.live(warning, false), Some(1));
            assert_eq!(attention.live(Some((text, 2)), false), Some(2));
        }
    }

    #[test]
    fn dock_and_direct_details_leave_attention_live_and_new_failures_survive_covers() {
        let mut attention = Attention::default();
        let text = "Nothing inserted.";
        let dock = Visibility::new(false, false, false);
        let details = Visibility::new(true, true, false);
        for frame in [dock, details, dock] {
            assert_eq!(attention.live(Some((text, 1)), frame.covered()), Some(1));
        }
        assert_eq!(attention.live(None, true), None);
        assert_eq!(attention.live(Some((text, 2)), false), Some(2));
        assert_eq!(attention.live(None, true), None);
        assert_eq!(attention.live(Some(("Changed.", 2)), false), Some(2));
    }

    #[test]
    fn attention_feedback_has_a_stable_polite_status() {
        use gpui::Element;
        let text = "Nothing inserted.";
        assert_eq!(editor_feedback(None, text, None).a11y_role(), None);
        let feedback = polite_node(editor_feedback(None, text, Some(0)));
        assert_eq!(
            feedback,
            polite_node(editor_feedback(Some(div()), text, Some(0)))
        );
        assert_eq!(feedback.1.label(), None);
        assert_eq!(
            feedback.1.value(),
            cfg!(target_os = "macos").then_some(text)
        );
        if cfg!(target_os = "macos") {
            let retry = polite_node(editor_feedback(None, text, Some(1)));
            assert_ne!(feedback.0, retry.0);
            assert_eq!(feedback.1.value(), retry.1.value());
            let changed = polite_node(editor_feedback(None, "Changed.", Some(0)));
            assert_eq!(feedback.0, changed.0);
            assert_ne!(feedback.1.value(), changed.1.value());
        }
    }

    #[test]
    fn stopped_and_unfinished_close_messages_have_one_polite_value() {
        for text in [
            labels::CLOSE_STOPPED,
            labels::CLOSE_COMPOSING,
            labels::CLOSE_CHANGED,
        ] {
            let face = notice_face(
                Palette::new(Default::default()),
                Message {
                    id: "file-failure",
                    icon: Icon::Warning,
                    text: text.into(),
                },
                text.into(),
            );
            let (_, node) = polite_node(face);
            let value_only = cfg!(target_os = "macos") || text != labels::CLOSE_CHANGED;
            assert_eq!(node.value(), value_only.then_some(text));
            assert_eq!(node.label(), (!value_only).then_some(text));
        }
    }

    #[test]
    fn file_messages_keep_the_full_polite_notice_when_clipped() {
        use pell_views::presentation::styles::labels::REOPEN;

        let card = super::super::FileNotice::named("long folder/".repeat(20) + "data.csv", REOPEN);
        let full = card.full();
        let shown = card.fit(260., |s| s.chars().count() as f32 * 7.);
        assert_ne!(shown, full);
        for id in ["style-save", "settings-issue", "other-file"] {
            let render = |visible| {
                polite_node(notice_face(
                    Palette::new(Default::default()),
                    Message {
                        id,
                        icon: Icon::Warning,
                        text: full.clone(),
                    },
                    visible,
                ))
            };
            let clipped = render(shown.clone());
            assert_eq!(clipped, render(full.clone()));
            let (_, node) = clipped;
            let mac = cfg!(target_os = "macos");
            assert_eq!(node.label(), (!mac).then_some(&*full));
            assert_eq!(node.value(), (mac || id != "other-file").then_some(&*full));
            assert!(node.children().is_empty());
        }
    }

    #[test]
    fn inspection_selection_updates_only_the_non_live_table_summary() {
        use gpui::{Element, accesskit};

        for row in [1, 2] {
            let (status, summary) = InspectionLabels::new(
                "Read only · Not writable".into(),
                "Bytes 1–64".into(),
                Some(table_tools::Status {
                    location: Some(format!("Row {row} · Col 1")),
                    size: "3 × 2".into(),
                }),
                false,
            )
            .elements();
            assert_eq!(status.a11y_role(), Some(Role::Status));
            let mut notice = accesskit::Node::new(Role::Status);
            status.write_a11y_info(&mut notice);
            assert_eq!(notice.label(), Some("Read only · Not writable Bytes 1–64"));

            let text = summary.expect("table summary");
            assert_eq!(text.a11y_role(), Some(Role::Label));
            let mut node = accesskit::Node::new(Role::Label);
            text.write_a11y_info(&mut node);
            assert_eq!(node.live(), None);
            assert_eq!(
                node.value().expect("accessible position"),
                format!("Row {row} · Col 1 · 3 × 2")
            );
        }
    }

    #[test]
    fn narrow_inspection_keeps_reason_bytes_and_the_table_position_together() {
        let labels = InspectionLabels::new(
            "Read only · Not writable".into(),
            "Bytes 1–64".into(),
            Some(table_tools::Status {
                location: Some("Row 2 · Col 1".into()),
                size: "3 × 2".into(),
            }),
            false,
        );
        assert_eq!(
            labels
                .rows()
                .map(|(text, _)| text.as_ref())
                .collect::<Vec<&str>>(),
            [
                "Read only · Not writable",
                "Bytes 1–64",
                "Row 2 · Col 1 · 3 × 2"
            ]
        );
        let pane = 405.;
        let tools = crate::content::table::tools::bar_width(pane);
        let layout = inspection_notice_layout(
            pane,
            tools,
            500.,
            1.,
            |h| h,
            |width, line| {
                assert!(width < pane);
                f32::from(line) * (labels.rows().count() + 1) as f32
            },
        );
        let status = layout.status.expect("visible");
        assert!(status.document.height >= LINE_HEIGHT * 4.);
        assert!(status.shell.left >= placement::EDGE);
        assert!(layout.clearance >= status.shell.height + status.shell.bottom);
    }

    #[test]
    fn inspection_notice_reserves_the_wrapped_range_tail_at_fractional_scale() {
        // The range is wider than the heading and ends at the compact lane limit.
        let scale = 110. / 96.;
        let range_width = 250.25;
        for (client_width, expected_lines) in [(440.25, 3.), (442.25, 2.), (740., 2.)] {
            let layout = inspection_notice_layout(
                client_width,
                134.,
                range_width,
                scale,
                |height| height,
                |wrap_width, line_height| {
                    let lines = if wrap_width < range_width { 3. } else { 2. };
                    assert_eq!(lines, expected_lines);
                    lines * f32::from(line_height)
                },
            );
            let status = layout.status.expect("range notice");
            assert!(status.document.height > expected_lines * LINE_HEIGHT);
            assert_eq!(
                layout.clearance,
                status.shell.bottom + status.shell.height + CLEAR
            );
        }
    }

    #[test]
    fn inspection_notice_reserves_five_snapped_lines_above_half_pixel() {
        let scale = 1.1565;
        let layout = inspection_notice_layout(
            430.,
            134.,
            280.,
            scale,
            |height| px((f32::from(height) * scale).round() / scale),
            |_, line_height| 5. * f32::from(line_height),
        );
        let status = layout.status.expect("wrapped inspection notice");
        // Each line is 19 device pixels, plus one pixel for the notice edge.
        assert!(status.document.height * scale >= 96. - 0.001);
        assert_eq!(
            layout.clearance,
            status.shell.bottom + status.shell.height + CLEAR
        );
    }

    #[test]
    fn inspection_notice_clears_the_last_row_beside_or_above_tools() {
        for width in [430., 740.] {
            let inline = inspection_lower(width, 130., 240.);
            let tools = inline.tools.expect("navigation");
            let notice = inline.status.expect("notice");
            assert!(!notice.stacked);
            assert_eq!(notice.shell.bottom, tools.bottom);
            assert!(tools.left + tools.width + 10. <= notice.shell.left);
        }

        let mut stacked = inspection_lower(430., 169., 360.);
        let tools = stacked.tools.expect("navigation");
        assert!(stacked.status.expect("notice").stacked);
        grow_document(&mut stacked, 112.);
        let shell = stacked.status.expect("wrapped notice").shell;
        assert!(shell.bottom > tools.bottom + tools.height);
        let mut insets = placement::INSPECTION;
        stacked.apply_clearance(&mut insets);
        assert_eq!(insets.end, shell.bottom + shell.height + CLEAR);
        assert_eq!(insets.below, insets.end);
    }

    #[test]
    fn the_narrowest_docked_pane_fits_every_lower_control() {
        use placement::{browser, panels::MAX_WIDTH};
        let dock = browser::place((735., 390.), 0., MAX_WIDTH);
        let pane = dock.pane.width();
        // The 316 px panel leaves 411 px with the responsive 8 px edge.
        assert_eq!(pane, 735. - dock.panel.left - 316.);
        assert_lower_controls_fit(pane);
        assert_lower_controls_fit(411.);
    }

    fn assert_lower_controls_fit(pane: f32) {
        let inside = |bounds: LowerBounds| {
            bounds.left >= placement::EDGE - 0.01
                && bounds.left + bounds.width <= pane - placement::EDGE + 0.01
        };
        // The row holds a notice such as "No recovery".
        for selection in [None, Some(200.), Some(600.)] {
            let layout = lower(pane, 88., selection, true, false);
            let tools = layout.tools.expect("history");
            let status = layout.status.expect("status");
            assert!(!status.stacked);
            assert_eq!(tools.left, (pane - HISTORY_WIDTH) / 2.);
            assert!(inside(tools) && inside(status.shell));
            assert!(tools.left + tools.width + 10. <= status.shell.left + 0.01);
        }
        // Inspection has wider tools, so a long notice goes above them.
        let inspection = inspection_lower(pane, 169., 360.);
        let tools = inspection.tools.expect("navigation");
        let notice = inspection.status.expect("notice");
        assert!(notice.stacked && inside(tools) && inside(notice.shell));
        assert!(notice.shell.bottom >= tools.bottom + tools.height);
    }

    #[test]
    fn a_quiet_note_fits_both_counts_beside_centered_history() {
        // Generous 12 px widths for "No recovery", the counts and a warning.
        let (notice, counts, separator) = (76., [54., 84.], 4.);
        let additions = counts.map(|label| label + separator + 2. * LABEL_GAP);
        let place = |row| lower(740., row, None, true, false);
        let lane = place(740.).status.expect("document lane");
        let fits = |row| row <= lane.centered_width_limit;

        let quiet = required_width(None, notice, separator);
        assert_eq!(fit_metrics(quiet, additions, fits), 2);
        let mut idle = place(quiet + additions.iter().sum::<f32>());
        grow_document(&mut idle, LINE_HEIGHT);
        assert_eq!(idle.status.expect("idle status").shell.height, 28.);

        // A size warning may drop counts, but history stays where it was.
        let warned = required_width(Some(150.), notice, separator);
        assert_eq!(warned, quiet + 150. + separator + 2. * LABEL_GAP);
        assert!(fits(warned));
        assert_eq!(place(warned).tools, idle.tools);
    }

    #[test]
    fn long_feedback_wraps_without_moving_history() {
        for source in [true, false] {
            for width in [430., 740.25, 1080.] {
                let place = |row| {
                    let layout = lower(width, row, None, source, false);
                    let status = layout.status.expect("document status");
                    (layout.tools.expect("history"), status)
                };
                let (history, _) = place(60.);
                let (_, lane) = place(width);
                let wrap = |widest| {
                    wrapped_document(lane, widest, 1., |height| height, |_, line| line.into())
                };
                assert_eq!(wrap(80.).0, 80. + 2. * ROW_PAD + 2.);
                let (row, _) = wrap(900.);
                assert_eq!(row, lane.centered_width_limit);
                let (moved, status) = place(row);
                assert_eq!(moved, history);
                assert!(history.left + history.width + 10. <= status.shell.left);
            }
        }
    }

    #[test]
    fn a_long_message_in_a_narrow_pane_can_use_more_than_one_line() {
        use gpui::{Display, Length, NoopTextSystem, TextSystem, WindowTextSystem};
        use std::sync::Arc;

        let text = "Nothing inserted. The text contains an unsupported control character.";
        let system =
            WindowTextSystem::new(Arc::new(TextSystem::new(Arc::new(NoopTextSystem::new()))));
        let lines = |width: f32| {
            let run = TextStyle::default().to_run(text.len());
            let shaped = system
                .shape_text(text.into(), px(LABEL_SIZE), &[run], Some(px(width)), None)
                .expect("shaped message");
            let line = px(LINE_HEIGHT);
            shaped
                .iter()
                .map(|part| part.size(line).height)
                .sum::<Pixels>()
                / line
        };
        // Beside history in the narrowest pane, as next to docked Files.
        let lane = lower(405., 405., None, true, false).status.expect("lane");
        assert!(lines(lane.centered_width_limit - 2. * ROW_PAD) > 1.);
        assert_eq!(lines(4000.), 1.);

        // Such a message has no icon. Its block takes the width it is given.
        let mut plain = marked_text(None, text);
        assert_ne!(plain.style().display, Some(Display::Flex));
        let zero = Some(Length::from(px(0.)));
        assert_eq!(plain.style().min_size.width, zero);
        let full = Some(Length::Definite(gpui::relative(1.)));
        assert_eq!(plain.style().max_size.width, full);
        let mut marked = marked_text(Some(icon::text_lead(Icon::Info)), text);
        assert_eq!(marked.style().display, Some(Display::Flex));
        assert_eq!(marked.style().max_size.width, full);
    }

    #[test]
    fn wrapped_feedback_reserves_five_snapped_lines_at_fractional_scale() {
        let scale = 1.1565;
        let lane = lower(430., 430., None, true, false)
            .status
            .expect("document lane");
        let (width, height) = wrapped_document(
            lane,
            400.,
            scale,
            |height| px((f32::from(height) * scale).round() / scale),
            |wrap_width, line_height| {
                assert!(wrap_width < lane.centered_width_limit - 2. * ROW_PAD);
                5. * f32::from(line_height)
            },
        );
        let mut layout = lower(430., width, None, true, false);
        let history = layout.tools;
        grow_document(&mut layout, height);
        let status = layout.status.expect("wrapped feedback");
        // Each line is 19 device pixels, plus one pixel for the row edge.
        assert!(status.document.height * scale >= 96. - 0.001);
        assert_eq!(layout.tools, history);
        assert_eq!(
            layout.clearance,
            status.shell.bottom + status.shell.height + CLEAR
        );
    }

    #[test]
    fn count_choices_limit_both_rows_before_fitting_and_keep_details() {
        let metrics = StatusMetrics {
            document: TextMetrics {
                words: 12,
                characters: 54,
            },
            selection: Some(TextMetrics {
                words: 1,
                characters: 3,
            }),
        };
        let details = metrics.details_accessible_label();
        assert!(details.contains("54 characters"));
        for (counts, expected) in [
            (StatusCounts::WordsAndCharacters, 2),
            (StatusCounts::Words, 1),
            (StatusCounts::Hidden, 0),
        ] {
            for row in [metrics.document, metrics.selection.expect("selection")] {
                let labels = MetricLabels::new(row, counts);
                let visible = labels
                    .iter()
                    .flat_map(MetricLabels::labels)
                    .map(|label| &**label)
                    .collect::<Vec<_>>();
                assert_eq!(visible.len(), expected);
                if let Some(first) = visible.first() {
                    assert_eq!(*first, row.word_label());
                }
                if let Some(second) = visible.get(1) {
                    assert_eq!(*second, row.character_label());
                }
                let additions = &[50., 70.][..visible.len()];
                assert_eq!(fit_metrics(80., additions, |w| w <= 200.), expected);
                assert_eq!(fit_metrics(80., additions, |w| w <= 130.), expected.min(1));
                assert_eq!(fit_metrics(80., additions, |w| w <= 80.), 0);
            }
            assert_eq!(metrics.details_accessible_label(), details);
        }
    }

    #[test]
    fn words_only_selection_needs_no_separator_or_extra_gaps() {
        let text = 90.;
        let preferred = text + SELECTION_GLYPH + LABEL_GAP;
        assert_eq!(SelectionFit::preferred_width(text, false), preferred);
        assert!(SelectionFit::measure(preferred, text, false).glyph);
        assert!(!SelectionFit::measure(text, text, false).wrap);
        assert!(SelectionFit::measure(text - 1., text, false).wrap);
    }

    #[test]
    fn constrained_selection_keeps_both_counts_in_the_upper_row() {
        let idle = lower(430., 140., None, true, false);
        let metrics = TextMetrics {
            words: 4096,
            characters: 8192,
        };
        let labels = MetricLabels::new(metrics, StatusCounts::default()).expect("counts");
        let words = labels.words;
        let chars = labels.characters.expect("characters");
        assert_eq!(&*words, "4096 words");
        assert_eq!(&*chars, "8192 characters");

        // Rounded Segoe UI 12 px widths for both labels, separator, and padding.
        let maximum_text_width = 62. + 84. + 3. + 2. * ROW_PAD;
        let active = lower(
            430.,
            140.,
            Some(SelectionFit::preferred_width(maximum_text_width, true)),
            true,
            false,
        );
        assert_eq!(active.tools, idle.tools);
        let mut status = active.status.expect("selection has a status island");
        assert_eq!(
            status.document,
            idle.status.expect("idle status is visible").document
        );
        let width = status.selection.expect("selection has an upper row").width;
        assert_eq!(width, 153.);
        assert_eq!(
            SelectionFit::measure(width, 102., true),
            SelectionFit {
                glyph: true,
                gap: 6.,
                wrap: false
            }
        );
        assert_eq!(
            SelectionFit::measure(width, 141., true),
            SelectionFit {
                glyph: false,
                gap: 6.,
                wrap: false
            }
        );
        assert_eq!(
            SelectionFit::measure(width, 149., true),
            SelectionFit {
                glyph: false,
                gap: 2.,
                wrap: false
            }
        );
        assert_eq!(
            SelectionFit::measure(width, maximum_text_width, true),
            SelectionFit {
                glyph: false,
                gap: 2.,
                wrap: true
            }
        );
        let upper = status.selection.expect("selection has an upper row");
        let document = status.document;
        grow_selection(&mut status, 35.);
        let wrapped = status.selection.expect("wrapped selection is visible");
        assert_eq!(wrapped.height, 35.);
        assert_eq!(wrapped.bottom, upper.bottom);
        assert_eq!(status.document, document);
        assert_eq!(status.shell.height, 64.);
    }
}
