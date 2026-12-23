use super::{
    Host, Palette, Screen, application, control, controls, frame, island, surfaces, viewport,
};
use gpui::{
    Context, Div, ElementId, Pixels, Role, Stateful, Window, div, font, prelude::*, px, rgb,
};
use pell_design::appearance::{Color, Stroke};
use pell_design::placement::{COMPACT_WIDTH, INSPECTION, Insets};
use pell_views::presentation::{Inspection, InspectionView, Intent, SourceSpan};
use std::fmt::Write;

pub(super) const LISTING: super::ControlId = ("inspection", 0);

pub(super) fn action_id(name: &'static str, page: u64, generation: u64) -> ElementId {
    (ElementId::from((name, generation)), page.to_string()).into()
}

const FOCUS_BORDER: f32 = 2.;
const LISTING_SIDE: f32 = INSPECTION.side + 6.;
const HEX_FONT: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "monospace"
};
const HEX_SAMPLE: &str = "01 23 45 67 89 AB CD EF 01 23 45 67 89 AB CD EF";

fn listing_insets(caption_depth: Pixels, lower_clearance: f32) -> Insets {
    let start = INSPECTION.start + FOCUS_BORDER;
    let end = lower_clearance + FOCUS_BORDER;
    let mut insets = Insets {
        side: LISTING_SIDE,
        start,
        end,
        above: start,
        below: end,
    };
    insets.clear_top(caption_depth.into());
    insets
}

fn hex_columns(pane_width: Pixels, wide_row: Pixels) -> usize {
    let available = pane_width - px(2. * LISTING_SIDE);
    if pane_width > px(COMPACT_WIDTH) && available >= wide_row {
        16
    } else {
        8
    }
}

fn measured_hex_columns(window: &Window, pane_width: Pixels) -> usize {
    // Measure a full row with the same fixed-width font and size as the listing.
    let mut run = window.text_style().to_run(HEX_SAMPLE.len());
    run.font = font(HEX_FONT);
    let wide_row = window
        .text_system()
        .shape_line(HEX_SAMPLE.into(), px(pell_design::BODY_SIZE), &[run], None)
        .width;
    hex_columns(pane_width, wide_row)
}

pub(super) fn navigate(session: &mut Inspection, intent: Intent) -> bool {
    let previous = session.page_id();
    session.activate(intent);
    session.page_id() != previous
}

impl Host {
    pub(super) fn schedule_read(&mut self, cx: &mut Context<Self>) {
        let Some(Screen::Inspection(session)) = self.sessions.active_mut() else {
            return;
        };
        let Some(effect) = session.take_read() else {
            return;
        };
        let ticket = session.page_id();
        let pending = cx.background_spawn(async move { effect.execute() });
        cx.spawn(async move |host, cx| {
            let response = pending.await;
            // Closing the window drops the host and its pending result.
            let _ = host.update(cx, |host, cx| {
                let Some(id) = host.sessions.deliver_page(ticket, response) else {
                    return;
                };
                if Some(id) == host.sessions.active_id() {
                    host.scroll.set_offset(Default::default());
                    cx.notify();
                } else {
                    host.tabs.reset_scroll(id);
                }
            });
        })
        .detach();
    }

    pub(super) fn inspection(
        &self,
        p: Palette,
        mut view: InspectionView<'_>,
        page: u64,
        window: &gpui::Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if self.modal_open() {
            if let Some((edit, _)) = &mut view.edit_copy {
                edit.activation = None;
            }
            for action in &mut view.navigation {
                action.activation = None;
            }
        }
        // Keep the live status node across redraws, page loads and file menus.
        // The action island below has its own generation for held presses.
        let root = application("inspection-window", p)
            .track_focus(&self.focus)
            .aria_label(view.title);
        let action =
            |(item, description): (pell_views::presentation::Control, Option<&'static str>)| {
                let focus = item.activation.and_then(|_| self.buttons.get(&item.id));
                let kind = controls::control_kind(&item, controls::Face::Label);
                control(self.tab_navigation && focus.is_none(), p, item, cx)
                    .when_some(description, |el, description| {
                        el.aria_description(description)
                    })
                    .when_some(focus, |el, handle| {
                        controls::keyboard_cue(el, self.tab_navigation, p, kind, handle)
                            .track_focus(handle)
                    })
            };
        let actions = if let Some((edit, description)) = view.edit_copy {
            vec![(edit, Some(description))]
        } else {
            view.navigation
                .into_iter()
                .map(|item| (item, None))
                .collect()
        };
        let pane = self.document_pane(window);
        let (lower, notice) = frame::status::inspection_notice(
            window,
            p,
            pane.width(),
            view.reason.map_or_else(
                || view.title.to_owned(),
                |reason| format!("{} · {reason}", view.title),
            ),
            view.status,
            view.failed,
            actions
                .iter()
                .map(|(action, _)| (action.label, action.tool.is_some())),
        );
        let tools = lower.tools.map(|bounds| {
            island(p)
                .absolute()
                .bottom(px(bounds.bottom))
                .left(px(bounds.left))
                .flex_nowrap()
                .children(actions.into_iter().map(action))
                .id(action_id(
                    "inspection-tools",
                    page,
                    self.file_lifecycle.generation(),
                ))
        });
        let depth = self.chrome(window).depth;
        let mut insets = listing_insets(depth, lower.clearance);
        let progress = self.background_file_feedback();
        let file_notices = self.file_notices(p, pane.width(), depth, progress, window, |bottom| {
            insets.clear_top(bottom.into());
        });
        // A sheet shows the file messages itself and covers the rest, which
        // screen readers must not reach either.
        let sheet = self.sheet_open();
        let file_notices = if sheet { Vec::new() } else { file_notices };
        let mount = |listing: Stateful<Div>| {
            viewport::mount(
                root,
                viewport::beneath_dock(pane, listing).child(
                    viewport::in_pane(pane)
                        .children((!sheet).then_some(notice))
                        .children(tools.filter(|_| !sheet))
                        .children(file_notices),
                ),
            )
        };
        let (leading, scale) = (px(pane.start), window.scale_factor());
        let beside_dock = move |builder: &mut gpui::A11ySubtreeBuilder| {
            viewport::report_beside_dock(builder.parent_node(), leading, scale);
        };
        // Text scrolls beneath a dock, so its own frame must stop there too.
        // A sheet hides the listing from screen readers.
        let readable = |id: &'static str, text: gpui::SharedString| {
            div()
                .id(id)
                .when(!sheet, |el| {
                    el.role(Role::Label)
                        .aria_value(text.clone())
                        .a11y_synthetic_children(beside_dock)
                })
                .child(gpui::Text::new_inaccessible(text))
        };
        let focus = &self.buttons[&LISTING];
        let listing = div()
            .id("inspection")
            .when(!sheet, |el| el.role(Role::Group))
            .a11y_synthetic_children(beside_dock)
            .when(!self.modal_open(), |el| el.track_focus(focus))
            .absolute()
            .inset_0()
            .overflow_hidden();
        let focus_cue = || {
            surfaces::focus_cue(
                focus,
                0.,
                Stroke {
                    color: Color {
                        rgb: p.focus,
                        alpha: 1.,
                    },
                    width: FOCUS_BORDER,
                },
            )
            .top(px(insets.start - FOCUS_BORDER))
            .bottom(px(insets.end - FOCUS_BORDER))
            .left(px(pane.start + INSPECTION.side - FOCUS_BORDER))
            .right(px(INSPECTION.side - FOCUS_BORDER))
        };
        if view.spans.is_empty() {
            // Keep the listing focus mounted across a slow read. Completion must
            // not steal focus if the user moved elsewhere while waiting.
            if self.modal_open() || !self.buttons[&LISTING].is_focused(window) {
                return mount(div().id("inspection-empty").size_full());
            }
            return mount(
                listing
                    .aria_label(view.title)
                    .when(self.tab_navigation, |el| el.child(focus_cue())),
            );
        }
        let (label, body, show_heading, hex) = match view.spans {
            [SourceSpan::Text(text)] => (view.text_label, text.clone(), true, false),
            spans => {
                let mixed = spans.iter().any(|span| matches!(span, SourceSpan::Text(_)));
                let label = if mixed {
                    view.mixed_label
                } else {
                    view.raw_label
                };
                let body = byte_listing(
                    spans,
                    measured_hex_columns(window, px(pane.width())),
                    view.text_label,
                    view.raw_label,
                );
                (label, body, mixed, true)
            }
        };
        let listing = listing.aria_label(label).on_key_down(cx.listener(
            move |host, event: &gpui::KeyDownEvent, _, cx| {
                if host.modal_open() {
                    return;
                }
                let key = &event.keystroke;
                let mods = key.modifiers;
                if mods.alt || mods.control || mods.platform || mods.shift {
                    return;
                }
                let mut pos = host.scroll.offset();
                let page = px(insets.page_step(
                    host.scroll.bounds().size.height.into(),
                    pell_design::SOURCE_LINE_HEIGHT,
                ));
                match key.key.as_str() {
                    "up" => pos.y += px(pell_design::SOURCE_LINE_HEIGHT),
                    "down" => pos.y -= px(pell_design::SOURCE_LINE_HEIGHT),
                    "left" => pos.x += px(48.),
                    "right" => pos.x -= px(48.),
                    "pageup" => pos.y += page,
                    "pagedown" => pos.y -= page,
                    "home" => pos = Default::default(),
                    "end" => pos.y = -host.scroll.max_offset().y,
                    _ => return,
                }
                host.scroll.set_offset(pos);
                cx.stop_propagation();
                cx.notify();
            },
        ));
        let scroll = div()
            .id("inspection-scroll")
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            // Clearance travels with the listing while the clip stays at the window edges.
            .pl(px(pane.start + insets.side))
            .pr(px(insets.side))
            .pt(px(insets.start))
            .pb(px(insets.end))
            .flex()
            .flex_col()
            .items_start()
            .when(show_heading, |el| {
                el.child(
                    div()
                        .flex_none()
                        .pb_2()
                        .text_size(px(pell_design::LABEL_SIZE))
                        .text_color(rgb(p.quiet))
                        .child(readable("inspection-heading", label.into())),
                )
            })
            .child(
                div()
                    .flex_none()
                    .when(hex, |el| el.font_family(HEX_FONT))
                    .whitespace_nowrap()
                    .line_height(px(pell_design::SOURCE_LINE_HEIGHT))
                    .child(readable("inspection-text", body.into())),
            );
        mount(
            listing
                .child(scroll)
                .when(self.tab_navigation && !self.modal_open(), |el| {
                    el.child(focus_cue())
                }),
        )
    }
}

// Plain text keeps its original lines. In a byte listing, quote text (including
// embedded newlines) so content cannot manufacture a raw row. The same labels
// and values reach the accessibility tree, independently of color or styling.
fn byte_listing(
    spans: &[SourceSpan],
    columns: usize,
    text: &'static str,
    raw: &'static str,
) -> String {
    let mut listing = String::new();
    let mut raw_count = 0_usize;
    for span in spans {
        match span {
            SourceSpan::Text(value) => {
                if raw_count > 0 {
                    listing.push('\n');
                    raw_count = 0;
                }
                writeln!(listing, "{text} {value:?}").expect("string");
            }
            SourceSpan::Raw(bytes) => {
                for byte in bytes {
                    if raw_count == 0 {
                        writeln!(listing, "{raw}").expect("string");
                    } else if raw_count.is_multiple_of(columns) {
                        listing.push('\n');
                    } else {
                        listing.push(' ');
                    }
                    write!(listing, "{byte:02X}").expect("string");
                    raw_count += 1;
                }
            }
        }
    }
    if listing.ends_with('\n') {
        listing.pop();
    }
    listing
}

#[test]
fn literal_escapes_and_labels_cannot_create_raw_rows() {
    let spans = [
        SourceSpan::Text("\\xFF\nRaw FF".into()),
        SourceSpan::Raw(vec![255]),
        SourceSpan::Text("80 81".into()),
        SourceSpan::Raw(vec![0]),
    ];
    let listing = byte_listing(&spans, 8, "Text", "Raw");
    assert_eq!(
        listing,
        "Text \"\\\\xFF\\nRaw FF\"\nRaw\nFF\nText \"80 81\"\nRaw\n00"
    );
}

#[test]
fn inspection_scroll_clearance_preserves_spacing_and_page_overlap() {
    let insets = listing_insets(px(32.), 78.);
    assert_eq!((insets.side, insets.start, insets.end), (22., 70., 80.));
    let row = pell_design::SOURCE_LINE_HEIGHT;
    assert_eq!(insets.page_step(400., row), 226.);
    assert_eq!(insets.page_step(170., row), row);

    let deeper_caption = listing_insets(px(64.), 118.);
    assert_eq!((deeper_caption.start, deeper_caption.end), (80., 120.));
    assert_eq!(deeper_caption.page_step(400., row), 176.);
}

#[test]
fn compact_hex_rows_include_the_tail_and_share_the_block_heading() {
    let spans = [
        SourceSpan::Raw((0x80..0x85).collect()),
        SourceSpan::Raw((0x85..=0x8f).collect()),
    ];
    assert_eq!(hex_columns(px(430.), px(376.)), 8);
    assert_eq!(hex_columns(px(630.), px(423.)), 8);
    assert_eq!(hex_columns(px(643.), px(611.)), 8);
    assert_eq!(hex_columns(px(654.75), px(611.)), 8);
    assert_eq!(hex_columns(px(655.), px(611.)), 16);
    assert_eq!(hex_columns(px(740.), px(423.)), 16);
    // A docked panel leaves 488 px of a 740 px window.
    assert_eq!(hex_columns(px(488.), px(423.)), 8);
    assert_eq!(
        byte_listing(&spans, 8, "Text", "Raw"),
        "Raw\n80 81 82 83 84 85 86 87\n88 89 8A 8B 8C 8D 8E 8F"
    );
    assert_eq!(
        byte_listing(&spans, 16, "Text", "Raw"),
        "Raw\n80 81 82 83 84 85 86 87 88 89 8A 8B 8C 8D 8E 8F"
    );
}

#[test]
fn only_accepted_page_changes_transfer_focus_to_the_listing() {
    use pell_views::presentation::SourcePage;
    let mut session = Inspection::new(|index| {
        Ok(SourcePage {
            offset: index,
            spans: vec![SourceSpan::Text("x".into())],
            editable: None,
            more: index == 0,
        })
    });
    for index in [1, 0] {
        let response = session.take_read().expect("pending read").execute();
        assert!(session.deliver(response));
        let intent = session.present().navigation[index]
            .activation
            .expect("enabled");
        assert!(navigate(&mut session, intent));
        assert!(session.present().spans.is_empty());
        assert!(!navigate(&mut session, intent));
    }
    let first = session.take_read().expect("return").execute();
    assert!(session.deliver(first));
    assert!(session.present().navigation[0].activation.is_none());
}
