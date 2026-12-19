use super::{Host, Palette, Screen, application, control, controls, frame, island, viewport};
use gpui::{Context, Div, ElementId, Role, Stateful, div, prelude::*, px, rgb};
use pell_design::placement::{INSPECTION, Insets};
use pell_views::presentation::{Inspection, InspectionView, Intent, SourceSpan};
use std::fmt::Write;

pub(super) const LISTING: super::ControlId = ("inspection", 0);

pub(super) fn action_id(name: &'static str, page: u64, generation: u64) -> ElementId {
    (ElementId::from((name, generation)), page.to_string()).into()
}

fn page_step(insets: Insets, height: gpui::Pixels) -> gpui::Pixels {
    px(insets.page_step(height.into(), pell_design::SOURCE_LINE_HEIGHT))
}

pub(super) fn navigate(session: &mut Inspection, intent: Intent) -> bool {
    let previous = session.page_id();
    session.activate(intent);
    session.page_id() != previous
}

impl Host {
    pub(super) fn schedule_read(&mut self, cx: &mut Context<Self>) {
        let Screen::Inspection(session) = &mut self.screen else {
            return;
        };
        let Some(effect) = session.take_read() else {
            return;
        };
        let pending = cx.background_spawn(async move { effect.execute() });
        cx.spawn(async move |host, cx| {
            let response = pending.await;
            // Closing the window drops the host and its pending result.
            let _ = host.update(cx, |host, cx| {
                if let Screen::Inspection(session) = &mut host.screen
                    && session.deliver(response)
                {
                    host.scroll.set_offset(Default::default());
                    cx.notify();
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
        if self.panel.is_some() {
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
                let kind = controls::control_kind(&item, None);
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
        let (lower, notice) = frame::status::inspection_notice(
            window,
            p,
            format!("{} · {}", view.title, view.reason),
            view.status,
            view.failed,
            actions.iter().map(|(action, _)| action.label),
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
        let mut insets = INSPECTION;
        lower.apply_clearance(&mut insets);
        let mount =
            |listing: Stateful<Div>| viewport::mount(root, listing).child(notice).children(tools);
        let listing = div()
            .id("inspection")
            .role(Role::Group)
            .when(self.panel.is_none(), |el| {
                el.track_focus(&self.buttons[&LISTING])
            })
            .border_2()
            .border_color(gpui::transparent_black())
            .when(self.tab_navigation, |el| {
                el.focus(|el| el.border_color(rgb(p.focus)))
            })
            .size_full();
        if view.spans.is_empty() {
            // Keep the listing focus mounted across a slow read. Completion must
            // not steal focus if the user moved elsewhere while waiting.
            if self.panel.is_some() || !self.buttons[&LISTING].is_focused(window) {
                return mount(div().id("inspection-empty").size_full());
            }
            return mount(listing.aria_label(view.title));
        }
        let (label, text) = source_text(
            view.spans,
            view.text_label,
            view.raw_label,
            view.mixed_label,
        );
        let listing = listing
            .aria_label(label)
            .min_h(px(0.))
            .min_w(px(0.))
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .on_key_down(cx.listener(move |host, event: &gpui::KeyDownEvent, _, cx| {
                if host.panel.is_some() {
                    return;
                }
                let key = &event.keystroke;
                let mods = key.modifiers;
                if mods.alt || mods.control || mods.platform || mods.shift {
                    return;
                }
                let mut pos = host.scroll.offset();
                let height = page_step(insets, host.scroll.bounds().size.height);
                match key.key.as_str() {
                    "up" => pos.y += px(pell_design::SOURCE_LINE_HEIGHT),
                    "down" => pos.y -= px(pell_design::SOURCE_LINE_HEIGHT),
                    "left" => pos.x += px(48.),
                    "right" => pos.x -= px(48.),
                    "pageup" => pos.y += height,
                    "pagedown" => pos.y -= height,
                    "home" => pos = Default::default(),
                    "end" => pos.y = -host.scroll.max_offset().y,
                    _ => return,
                }
                host.scroll.set_offset(pos);
                cx.stop_propagation();
                cx.notify();
            }))
            .flex()
            .flex_col()
            .items_start()
            .child(div().flex_none().h(px(insets.start)))
            .child(
                div()
                    .flex_none()
                    .p_2()
                    .text_size(px(pell_design::LABEL_SIZE))
                    .text_color(rgb(p.quiet))
                    .child(gpui::text!(label)),
            )
            .child(
                div()
                    .flex_none()
                    .pl(px(insets.side))
                    .pr(px(insets.side))
                    .whitespace_nowrap()
                    .line_height(px(pell_design::SOURCE_LINE_HEIGHT))
                    .child(gpui::text!(text)),
            )
            .child(div().flex_none().h(px(insets.end)));
        mount(listing)
    }
}

// Plain text keeps its original lines. In a byte listing, quote text (including
// embedded newlines) so content cannot manufacture a raw row. The same labels
// and values reach the accessibility tree, independently of color or styling.
fn source_text(
    spans: &[SourceSpan],
    text: &'static str,
    raw: &'static str,
    mixed: &'static str,
) -> (&'static str, String) {
    if let [SourceSpan::Text(value)] = spans {
        return (text, value.clone());
    }
    let mut listing = String::new();
    for span in spans {
        match span {
            SourceSpan::Text(value) => writeln!(listing, "{text} {value:?}").expect("string"),
            SourceSpan::Raw(bytes) => {
                for row in bytes.chunks(16) {
                    listing.push_str(raw);
                    for byte in row {
                        write!(listing, " {byte:02X}").expect("string");
                    }
                    listing.push('\n');
                }
            }
        }
    }
    (mixed, listing)
}

#[test]
fn literal_escapes_and_labels_cannot_create_raw_rows() {
    let spans = [
        SourceSpan::Text("\\xFF\nRaw FF".into()),
        SourceSpan::Raw(vec![255]),
    ];
    let (_, listing) = source_text(&spans, "Text", "Raw", "Listing");
    assert_eq!(listing, "Text \"\\\\xFF\\nRaw FF\"\nRaw FF\n");
}

#[test]
fn inspection_pages_overlap_between_controls() {
    assert_eq!(page_step(INSPECTION, px(390.)), px(138.));
    assert_eq!(page_step(INSPECTION, px(200.)), px(24.));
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
