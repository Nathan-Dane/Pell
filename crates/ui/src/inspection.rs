use super::{
    Host, Palette, Screen, application, content, control, controls, frame, island, viewport,
};
use gpui::{Context, Div, ElementId, Stateful, Window, prelude::*, px};
use pell_views::presentation::{Inspection, InspectionView, Intent};

pub(super) const LISTING: super::ControlId = ("inspection", 0);

pub(super) fn action_id(name: &'static str, page: u64, generation: u64) -> ElementId {
    (ElementId::from((name, generation)), page.to_string()).into()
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
                    host.tabs.byte_metrics.clear();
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
        session: &Inspection,
        window: &Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let page = session.page_id();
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
        let listing = self.prepare_listing(session, &view, window);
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
        let mut insets = content::listing_insets(depth, lower.clearance);
        let progress = self.background_file_feedback();
        let file_notices = self.file_notices(p, pane.width(), depth, progress, window, |bottom| {
            insets.clear_top(bottom.into());
        });
        // A sheet shows the file messages itself and covers the rest, which
        // screen readers must not reach either.
        let sheet = self.sheet_open();
        let file_notices = if sheet { Vec::new() } else { file_notices };
        let controls = viewport::in_pane(pane)
            .children((!sheet).then_some(notice))
            .children(tools.filter(|_| !sheet))
            .children(file_notices);
        let body = self.listing(p, listing, insets, window, cx);
        content::mount(root, pane, body, controls)
    }
}

#[test]
fn inspection_scroll_clearance_preserves_spacing_and_page_overlap() {
    use content::listing_insets;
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
fn only_accepted_page_changes_transfer_focus_to_the_listing() {
    use pell_views::presentation::{SourcePage, SourceSpan};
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
