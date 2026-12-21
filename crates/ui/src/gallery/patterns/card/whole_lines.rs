use gpui::{
    App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, Window, accesskit, point, px, size,
};

/// Paint complete text lines at scroll edges while preserving layout and accessibility.
pub(super) struct ScrollPaint<E> {
    inner: E,
    first_line: Option<Pixels>,
}

impl<E> ScrollPaint<E> {
    pub(super) fn whole_lines(inner: E) -> Self {
        Self {
            inner,
            first_line: None,
        }
    }

    pub(super) fn card(inner: E, first_line: Pixels) -> Self {
        Self {
            inner,
            first_line: Some(first_line),
        }
    }
}

impl<E: Element> Element for ScrollPaint<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.inner.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.inner.source_location()
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.inner.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.inner.write_a11y_info(node);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.inner.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.inner
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let visible = window.content_mask().bounds;
        if let Some(first_line) = self.first_line {
            let mask = card_mask(bounds, visible, first_line);
            // GPUI registers descendant tab stops during paint, even if the
            // card has no visible pixels at the scroll edge.
            window.with_content_mask(mask, |window| {
                self.inner
                    .paint(id, inspector, bounds, layout, prepaint, window, cx);
            });
            return;
        }
        if let Some(bounds_mask) = line_mask(bounds, visible, window.line_height()) {
            window.with_content_mask(
                Some(ContentMask {
                    bounds: bounds_mask,
                }),
                |window| {
                    self.inner
                        .paint(id, inspector, bounds, layout, prepaint, window, cx);
                },
            );
        }
    }
}

fn card_mask(
    card: Bounds<Pixels>,
    viewport: Bounds<Pixels>,
    first_line: Pixels,
) -> Option<ContentMask<Pixels>> {
    let sliver = card.top() >= viewport.top() && card.top() + first_line > viewport.bottom();
    sliver.then(|| ContentMask {
        bounds: Bounds::new(viewport.origin, size(px(0.), px(0.))),
    })
}

#[test]
fn recovery_card_has_an_empty_mask_until_keyboard_reveal() {
    use super::super::reveal_with_margin;

    let bounds = |y, height| Bounds::new(point(px(0.), px(y)), size(px(100.), px(height)));
    let viewport = bounds(100., 200.);
    let mut card = bounds(269., 110.);
    let mask = card_mask(card, viewport, px(32.)).expect("mask the sliver during paint");
    let clipped = mask.intersect(&ContentMask { bounds: viewport });
    assert_eq!(clipped.bounds.size, size(px(0.), px(0.)));

    card.origin.y += reveal_with_margin(card, viewport, px(6.));
    assert_eq!(card.bottom(), viewport.bottom() - px(6.));
    assert!(card_mask(card, viewport, px(32.)).is_none());
    assert!(card_mask(bounds(268., 110.), viewport, px(32.)).is_none());
    assert!(card_mask(bounds(80., 110.), viewport, px(32.)).is_none());
}

#[test]
fn draft_clip_omits_a_line_cut_at_110_dpi() {
    let bounds = |y, height| Bounds::new(point(px(0.), px(y)), size(px(100.), px(height)));
    let clipped = 3. / (110. / 96.);
    assert_eq!(
        line_mask(bounds(10., 40.), bounds(0., 50. - clipped), px(20.)),
        Some(bounds(10., 20.)),
    );
    assert_eq!(
        line_mask(bounds(20., 18.), bounds(0., 38. - clipped), px(18.)),
        None,
    );
    assert_eq!(
        line_mask(bounds(10., 40.), bounds(0., 56.), px(20.)),
        Some(bounds(10., 40.)),
    );
}

#[test]
fn draft_clip_preserves_the_accessible_text_value_and_identity() {
    let label = ScrollPaint::whole_lines(gpui::text!(id = "metadata", "Never saved"));
    assert_eq!(label.id(), Some("metadata".into()));
    assert_eq!(label.a11y_role(), Some(accesskit::Role::Label));
    let mut node = accesskit::Node::new(accesskit::Role::Label);
    label.write_a11y_info(&mut node);
    assert_eq!(node.value(), Some("Never saved"));
}

fn line_mask(
    text: Bounds<Pixels>,
    visible: Bounds<Pixels>,
    line_height: Pixels,
) -> Option<Bounds<Pixels>> {
    let origin = text.top();
    let height = line_height.as_f32();
    let first = ((visible.top() - origin).as_f32() / height).ceil().max(0.);
    let end = ((visible.bottom() - origin).as_f32() / height).floor();
    let top = origin + px(first * height);
    let bottom = if visible.bottom() >= text.bottom() {
        text.bottom()
    } else {
        origin + px(end * height)
    };
    (bottom > top).then(|| {
        Bounds::new(
            point(visible.left(), top),
            size(visible.size.width, bottom - top),
        )
    })
}

#[test]
fn comparison_clip_omits_partial_lines_at_both_edges() {
    let bounds = |y, height| Bounds::new(point(px(0.), px(y)), size(px(100.), px(height)));
    assert_eq!(
        line_mask(bounds(4., 84.), bounds(12., 64.), px(21.)),
        Some(bounds(25., 42.)),
    );
    assert_eq!(line_mask(bounds(4., 84.), bounds(26., 20.), px(21.)), None);
    assert_eq!(
        line_mask(bounds(4., 84.), bounds(0., 100.), px(21.)),
        Some(bounds(4., 84.)),
    );
}

#[test]
fn comparison_header_rows_paint_only_when_complete() {
    let bounds = |y, height| Bounds::new(point(px(0.), px(y)), size(px(100.), px(height)));
    let heading = bounds(100., super::CARD_TITLE_LINE);
    let metadata = bounds(124., 18.);
    assert_eq!(
        line_mask(heading, bounds(0., 112.), px(super::CARD_TITLE_LINE)),
        None
    );
    let visible = bounds(0., 134.);
    assert_eq!(
        line_mask(heading, visible, px(super::CARD_TITLE_LINE)),
        Some(heading)
    );
    assert_eq!(line_mask(metadata, visible, px(18.)), None);
    assert_eq!(
        line_mask(metadata, bounds(0., 142.), px(18.)),
        Some(metadata)
    );
}
