use gpui::{
    App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, Window, accesskit, point, px, size,
};

/// Paint complete text lines at scroll edges while preserving layout and accessibility.
pub(super) struct WholeLines<E>(pub E);

impl<E: Element> Element for WholeLines<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.0.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.0.source_location()
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        self.0.a11y_role()
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.0.write_a11y_info(node);
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector, window, cx)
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
        self.0.prepaint(id, inspector, bounds, layout, window, cx)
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
        if let Some(bounds_mask) = line_mask(bounds, visible, window.line_height()) {
            window.with_content_mask(
                Some(ContentMask {
                    bounds: bounds_mask,
                }),
                |window| {
                    self.0
                        .paint(id, inspector, bounds, layout, prepaint, window, cx);
                },
            );
        }
    }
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
    let label = WholeLines(gpui::text!(id = "metadata", "Never saved"));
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
