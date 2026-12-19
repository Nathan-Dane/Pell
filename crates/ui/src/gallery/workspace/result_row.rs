use gpui::{
    App, Bounds, ContentMask, Div, Element, ElementId, GlobalElementId, InspectorElementId,
    LayoutId, Pixels, Window, px, size,
};

/// Keep clipped rows in layout and tab order, with an empty mask until scrolling
/// brings the whole row into the result viewport.
pub(super) struct WholeRow(pub(super) Div);

impl Element for WholeRow {
    type RequestLayoutState = <Div as Element>::RequestLayoutState;
    type PrepaintState = <Div as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.0.id()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.0.source_location()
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
        // The same mask keeps a hidden row from receiving pointer hits while
        // its child still registers for keyboard reveal.
        let mask = partial_row_mask(bounds, window.content_mask().bounds);
        window.with_content_mask(mask, |window| {
            self.0.prepaint(id, inspector, bounds, layout, window, cx)
        })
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
        let mask = partial_row_mask(bounds, window.content_mask().bounds);
        window.with_content_mask(mask, |window| {
            self.0
                .paint(id, inspector, bounds, layout, prepaint, window, cx);
        });
    }
}

fn partial_row_mask(row: Bounds<Pixels>, viewport: Bounds<Pixels>) -> Option<ContentMask<Pixels>> {
    (row.top() < viewport.top() || row.bottom() > viewport.bottom()).then(|| ContentMask {
        bounds: Bounds::new(viewport.origin, size(px(0.), px(0.))),
    })
}

#[test]
fn result_rows_paint_whole_at_110_dpi_through_scroll_and_last_row_reveal() {
    use gpui::point;

    let bounds = |y, height| Bounds::new(point(px(0.), px(y)), size(px(252.), px(height)));
    let row_height = 34.;
    let clipped = 3. / (110. / 96.);
    let viewport = bounds(200., 340. - clipped);
    let last = bounds(506., row_height);
    let mask = partial_row_mask(last, viewport).expect("hide the clipped last row");
    assert_eq!(mask.bounds.size, size(px(0.), px(0.)));
    assert!(partial_row_mask(bounds(200. - clipped, row_height), viewport).is_some());

    // Scrolling can expose the whole last row without changing its height.
    let mut revealed = last;
    revealed.origin.y -= px(clipped + 4.);
    assert!(partial_row_mask(revealed, viewport).is_none());
    assert!(partial_row_mask(bounds(200., row_height), viewport).is_none());
    assert!(partial_row_mask(bounds(200., 340. - clipped), viewport).is_none());
}
