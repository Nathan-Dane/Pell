use super::{GROUP, HISTORY_WIDTH, Palette};
use crate::{Surface, backdrop};
use gpui::{
    Div, FontFeatures, FontWeight, PathBuilder, Pixels, Role, SharedString, TextRun, TextStyle,
    Window, canvas, div, point, prelude::*, px, rgb,
};
use pell_design::placement::{self, CLEAR, LowerBounds, LowerInput, LowerLayout, StatusInput};
use pell_design::{ISLAND_INSET, ISLAND_RADIUS};
use pell_views::presentation::{StatusMetrics, TextMetrics};
use std::sync::{Arc, LazyLock};

const LABEL_SIZE: f32 = 12.;
const LINE_HEIGHT: f32 = 16.;
const LABEL_GAP: f32 = 6.;
const ROW_PAD: f32 = 6.;
const SELECTION_GLYPH: f32 = 14.;
const SEPARATOR: &str = "·";

static TABULAR: LazyLock<FontFeatures> =
    LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1)])));

pub(super) fn lower(
    width: f32,
    document_width: f32,
    selection_width: Option<f32>,
    source: bool,
    sheet_open: bool,
) -> LowerLayout {
    placement::lower(LowerInput {
        client_width: width,
        left_inset: 0.,
        right_inset: 0.,
        tools_width: HISTORY_WIDTH,
        tools_height: GROUP,
        status: Some(StatusInput {
            side: placement::StatusSide::Right,
            document_width,
            selection_width,
            selection_kind: source.then_some(placement::SelectionKind::Text),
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
    layout.clearance = layout
        .clearance
        .max(status.shell.bottom + status.shell.height + CLEAR);
}

pub(super) fn fit_metrics(required: f32, additions: [f32; 2], fits: impl Fn(f32) -> bool) -> usize {
    if fits(required + additions[0] + additions[1]) {
        2
    } else {
        usize::from(fits(required + additions[0]))
    }
}

fn label_width(window: &Window, text: SharedString, run: TextRun) -> f32 {
    window
        .text_system()
        .shape_line(text, px(LABEL_SIZE), &[run], None)
        .width
        .ceil()
        .into()
}

fn label_height(window: &Window, text: &'static str, run: TextRun, width: f32) -> Pixels {
    window
        .text_system()
        .shape_text(text.into(), px(LABEL_SIZE), &[run], Some(px(width)), None)
        .expect("shape document disclosure")
        .iter()
        .map(|line| line.size(px(LINE_HEIGHT)).height)
        .sum()
}

fn metric_labels(metrics: TextMetrics) -> [SharedString; 2] {
    [
        metrics.word_label().into(),
        metrics.character_label().into(),
    ]
}

fn metric_widths(window: &Window, style: &TextStyle, labels: &[SharedString; 2]) -> [f32; 2] {
    labels
        .each_ref()
        .map(|label| label_width(window, label.clone(), style.to_run(label.len())))
}

pub(super) fn layout(
    window: &Window,
    p: Palette,
    [feedback, notice]: [&'static str; 2],
    refusal: bool,
    metrics: StatusMetrics,
    source: bool,
    sheet_open: bool,
) -> (LowerLayout, Option<Div>) {
    let width: f32 = window.viewport_size().width.into();
    let mut style = window.text_style();
    style.font_features = TABULAR.clone();
    let mut feedback_run = style.to_run(feedback.len());
    if refusal {
        feedback_run.font.weight = FontWeight::MEDIUM;
    }
    let notice_run = style.to_run(notice.len());
    let separator = label_width(window, SEPARATOR.into(), style.to_run(SEPARATOR.len()));
    let feedback_width = label_width(window, feedback.into(), feedback_run.clone());
    let notice_width = label_width(window, notice.into(), notice_run.clone());
    let required = 2. * ROW_PAD + feedback_width + notice_width + separator + 2. * LABEL_GAP;

    // Probe the document lane before introducing selection content.
    let lane = lower(width, width, None, source, sheet_open);
    let Some(lane) = lane.status else {
        return (lane, None);
    };
    let fits = |row| {
        let room = row + 2. * ISLAND_INSET;
        row <= lane.document_width_limit
            && (lane.stacked || placement::fits_inline(width, HISTORY_WIDTH, room))
    };
    let inline = fits(required);
    let document = metric_labels(metrics.document);
    let additions =
        metric_widths(window, &style, &document).map(|label| label + separator + 2. * LABEL_GAP);
    let metric_count = fit_metrics(required, additions, fits);

    let (document_width, height) = if inline {
        (
            required + additions[..metric_count].iter().sum::<f32>(),
            LINE_HEIGHT,
        )
    } else {
        let text_width = (lane.document_width_limit - 2. * ROW_PAD).max(1.);
        let widest = feedback_width.max(notice_width).min(text_width);
        let height = label_height(window, feedback, feedback_run, widest.max(1.))
            + label_height(window, notice, notice_run, widest.max(1.));
        (
            (widest + 2. * ROW_PAD).min(lane.document_width_limit),
            height.into(),
        )
    };

    let selection = metrics
        .selection
        .filter(|_| source && !sheet_open)
        .map(metric_labels);
    let selection_width = selection.as_ref().map(|labels| {
        metric_widths(window, &style, labels)
            .into_iter()
            .sum::<f32>()
            + separator
            + SELECTION_GLYPH
            + 2. * ROW_PAD
            + 3. * LABEL_GAP
    });
    let mut layout = lower(width, document_width, selection_width, source, sheet_open);
    grow_document(&mut layout, height);
    let Some(bounds) = layout.status else {
        return (layout, None);
    };
    let feedback = div()
        .id("editor-feedback")
        .when(refusal && !sheet_open, |el| {
            el.role(Role::Status).a11y_synthetic_children(|builder| {
                builder
                    .parent_node()
                    .set_live(gpui::accesskit::Live::Polite);
            })
        })
        .max_w_full()
        .when(refusal, |el| el.font_weight(FontWeight::MEDIUM))
        .text_color(rgb(if refusal { p.ink } else { p.quiet }))
        .child(gpui::text!(id = "status", feedback));
    let sep = || div().text_color(rgb(p.quiet)).child(SEPARATOR);
    let document = row(bounds.document, bounds.shell)
        .id("document-status")
        .role(Role::Group)
        .aria_label(metrics.document_accessible_label())
        .flex()
        .justify_center()
        .when(inline, |el| {
            el.whitespace_nowrap().items_center().gap(px(LABEL_GAP))
        })
        .when(!inline, |el| el.flex_col().items_end().text_right())
        .child(feedback)
        .when(inline, |el| el.child(sep()))
        .child(div().max_w_full().child(gpui::text!(id = "notice", notice)))
        .children(
            document
                .into_iter()
                .take(metric_count)
                .flat_map(|label| [sep(), div().text_color(rgb(p.quiet)).child(label)]),
        );
    let shell = status_shell(p)
        .absolute()
        .left(px(bounds.shell.left))
        .bottom(px(bounds.shell.bottom))
        .w(px(bounds.shell.width))
        .h(px(bounds.shell.height))
        .text_size(px(LABEL_SIZE))
        .line_height(px(LINE_HEIGHT))
        .font_features(TABULAR.clone())
        .when_some(
            bounds.selection.zip(selection),
            |el, (selection, [words, chars])| {
                let gap = if selection_width.is_some_and(|width| width > selection.width) {
                    LABEL_GAP / 2.
                } else {
                    LABEL_GAP
                };
                el.child(
                    row(selection, bounds.shell)
                        .id("selection-status")
                        .role(Role::Group)
                        .aria_label(
                            metrics
                                .selection_accessible_label()
                                .expect("visible selection"),
                        )
                        .overflow_x_scroll()
                        .whitespace_nowrap()
                        .flex()
                        .items_center()
                        .gap(px(gap))
                        .pb(px(3.))
                        .child(selection_glyph(p))
                        .child(div().flex_none().text_color(rgb(p.ink)).child(words))
                        .child(sep().flex_none())
                        .child(div().flex_none().text_color(rgb(p.quiet)).child(chars)),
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
        .child(document);
    (layout, Some(shell))
}

fn row(bounds: LowerBounds, shell: LowerBounds) -> Div {
    div()
        .absolute()
        .left(px(bounds.left - shell.left))
        .bottom(px(bounds.bottom - shell.bottom))
        .w(px(bounds.width))
        .h(px(bounds.height))
        .px(px(ROW_PAD))
}

fn selection_glyph(p: Palette) -> Div {
    div().size(px(SELECTION_GLYPH)).flex_none().child(
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |x, y| bounds.origin + point(px(x), px(y));
                let mut path = PathBuilder::stroke(px(1.));
                for (x, y, dx, dy) in [
                    (2.5, 2.5, 3., 3.),
                    (11.5, 2.5, -3., 3.),
                    (2.5, 11.5, 3., -3.),
                    (11.5, 11.5, -3., -3.),
                ] {
                    path.move_to(at(x + dx, y));
                    path.line_to(at(x, y));
                    path.line_to(at(x, y + dy));
                }
                window.paint_path(path.build().expect("fixed selection glyph"), rgb(p.accent));
            },
        )
        .size_full(),
    )
}

fn status_shell(p: Palette) -> Div {
    div()
        .rounded(px(ISLAND_RADIUS))
        .bg(backdrop(p, Surface::Local))
        .shadow_sm()
}
