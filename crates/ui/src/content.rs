//! The scrolling content plane and its stationary controls.
mod bytes;
pub(super) use bytes::ByteMetrics;
pub(super) mod line;
mod source;
pub(super) use source::SourceFrame;
#[cfg(test)]
pub(super) use source::frame_is_current;
pub(super) mod table;

use super::{Host, Palette, Screen, inspection::LISTING, surfaces, viewport};
use gpui::{Context, Div, Pixels, Role, Stateful, Window, canvas, div, prelude::*, px, rgb};
use pell_design::appearance::{Color, Stroke};
use pell_design::placement::{INSPECTION, Insets, panels};
use pell_views::{
    presentation::{Inspection, InspectionView, SourceSpan},
    surface::SurfaceKey,
    window::WindowSessions,
};

pub(super) fn mount(
    root: Stateful<Div>,
    pane: panels::Bounds,
    body: impl IntoElement,
    controls: impl Into<Option<Div>>,
) -> Stateful<Div> {
    let plane = viewport::beneath_dock(pane, body)
        .when_some(controls.into(), |plane, controls| plane.child(controls));
    viewport::mount(root, plane)
}

const FOCUS_BORDER: f32 = 2.;
const LISTING_SIDE: f32 = INSPECTION.side + 6.;
pub(super) fn listing_insets(caption_depth: Pixels, lower_clearance: f32) -> Insets {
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

fn active_key(sessions: &WindowSessions) -> Option<SurfaceKey> {
    let Screen::Inspection(session) = sessions.active()? else {
        return None;
    };
    session.surface_key(sessions.active_id()?)
}

pub(super) enum Listing<'a> {
    Empty(&'static str),
    Text(&'static str, &'a str),
    Bytes(&'static str, bytes::Page),
}

impl Host {
    pub(super) fn prepare_listing<'a>(
        &self,
        session: &Inspection,
        view: &InspectionView<'a>,
        window: &Window,
    ) -> Listing<'a> {
        match view.spans {
            [] => Listing::Empty(view.title),
            [SourceSpan::Text(text)] => Listing::Text(view.text_label, text),
            spans => {
                let mixed = spans.iter().any(|span| matches!(span, SourceSpan::Text(_)));
                let label = if mixed {
                    view.mixed_label
                } else {
                    view.raw_label
                };
                let width = px(self.document_pane(window).width());
                let page = active_key(&self.sessions).and_then(|key| {
                    self.tabs
                        .byte_metrics
                        .page(session, key, view, mixed, width, window)
                });
                match page {
                    Some(page) => Listing::Bytes(label, page),
                    None => Listing::Empty(view.title),
                }
            }
        }
    }

    pub(super) fn listing(
        &self,
        p: Palette,
        view: Listing<'_>,
        insets: Insets,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let pane = self.document_pane(window);
        let sheet = self.sheet_open();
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
            .items_start();
        let heading = |label: &'static str| {
            div()
                .flex_none()
                .pb_2()
                .text_size(px(pell_design::LABEL_SIZE))
                .text_color(rgb(p.quiet))
                .child(readable("inspection-heading", label.into()))
        };
        let (listing, scroll) = match view {
            Listing::Bytes(label, page) => {
                let listing = listing
                    .aria_label(label)
                    .when(!sheet, |el| page.document(el, leading, scale));
                (
                    listing,
                    scroll
                        .child(heading(label))
                        .child(page.canvas(p, &self.scroll, cx.entity())),
                )
            }
            Listing::Text(label, text) => {
                let listing = listing.aria_label(label).when(!sheet, |el| {
                    el.role(Role::Group).a11y_synthetic_children(beside_dock)
                });
                (
                    listing,
                    scroll.child(heading(label)).child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .line_height(px(pell_design::SOURCE_LINE_HEIGHT))
                            .child(readable("inspection-text", text.to_owned().into())),
                    ),
                )
            }
            Listing::Empty(title) => {
                // Keep focus through a slow read, without stealing it back on completion.
                if self.modal_open() || !focus.is_focused(window) {
                    return div().id("inspection-empty").size_full();
                }
                return listing
                    .role(Role::Group)
                    .aria_label(title)
                    .a11y_synthetic_children(beside_dock)
                    .when(self.tab_navigation, |el| el.child(focus_cue()));
            }
        };
        let key = active_key(&self.sessions);
        let listing =
            listing.on_key_down(cx.listener(move |host, event: &gpui::KeyDownEvent, _, cx| {
                if host.modal_open() || key.is_none() || active_key(&host.sessions) != key {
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
            }));
        let handle = self.scroll.clone();
        let thumb = canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                if let Some(thumb) = viewport::content_thumb(
                    bounds,
                    px(insets.above),
                    px(insets.below),
                    handle.max_offset().y,
                    -handle.offset().y,
                ) {
                    viewport::paint_scroll_thumb(thumb, p.quiet, window);
                }
            },
        )
        .absolute()
        .inset_0();
        listing
            .child(scroll)
            .child(thumb)
            .when(self.tab_navigation && !self.modal_open(), |el| {
                el.child(focus_cue())
            })
    }
}

#[test]
fn old_listing_keys_expire_on_page_and_tab_changes() {
    use pell_views::presentation::SourcePage;
    let reader = || {
        Inspection::new(|index| {
            Ok(SourcePage {
                offset: index * 8,
                spans: vec![SourceSpan::Raw(vec![255; 8])],
                editable: None,
                more: index == 0,
            })
        })
    };
    let mut sessions = WindowSessions::new(Screen::Inspection(reader()));
    let deliver = |sessions: &mut WindowSessions| {
        let Some(Screen::Inspection(session)) = sessions.active_mut() else {
            panic!("inspection")
        };
        let response = session.take_read().expect("pending page").execute();
        assert!(session.deliver(response));
    };
    deliver(&mut sessions);
    let first = active_key(&sessions).expect("first");
    for index in [1, 0] {
        let Some(Screen::Inspection(session)) = sessions.active_mut() else {
            panic!("inspection")
        };
        session.activate(
            session.present().navigation[index]
                .activation
                .expect("navigation"),
        );
        assert_eq!(active_key(&sessions), None);
        deliver(&mut sessions);
        assert_ne!(active_key(&sessions), Some(first));
        let Some(Screen::Inspection(session)) = sessions.active() else {
            panic!("inspection")
        };
        assert!(session.byte_rows(first.open, first, 8, 0..1).is_none());
    }
    let back = active_key(&sessions).expect("returned");
    sessions.add(Screen::Inspection(reader()));
    deliver(&mut sessions);
    assert_ne!(active_key(&sessions).expect("new tab").open, back.open);
}
