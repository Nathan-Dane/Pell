use gpui::{
    App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    Pixels, StyledText, Window, point, px, size,
};

/// Keep wrapped comparison text and its highlight on whole lines at scroll edges.
pub(super) struct WholeLines(pub StyledText);

impl gpui::IntoElement for WholeLines {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for WholeLines {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.0.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0.prepaint(id, inspector, bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut (),
        prepaint: &mut (),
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
