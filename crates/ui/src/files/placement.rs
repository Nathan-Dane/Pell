use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Point, Size, Window, point, px,
};

use pell_design::placement::menu;

pub(super) struct Fit(menu::Fit);

impl Fit {
    pub(super) fn new(
        client: Size<Pixels>,
        trigger: Bounds<Pixels>,
        trailing: bool,
        caption: Option<Bounds<Pixels>>,
    ) -> Self {
        let edges = |bounds: Bounds<Pixels>| menu::Bounds {
            left: bounds.left().into(),
            top: bounds.top().into(),
            right: bounds.right().into(),
            bottom: bounds.bottom().into(),
        };
        Self(menu::Fit::new(
            (client.width.into(), client.height.into()),
            edges(trigger),
            trailing,
            caption.map(edges),
        ))
    }

    pub(super) fn width(&self) -> Pixels {
        px(self.0.width)
    }

    pub(super) fn max_height(&self) -> Pixels {
        px(self.0.max_height())
    }

    pub(super) fn origin(&self, height: Pixels) -> Point<Pixels> {
        let (left, top) = self.0.origin(height.into());
        point(px(left), px(top))
    }

    pub(super) fn place(self, card: impl IntoElement) -> PlacedCard {
        PlacedCard {
            fit: self,
            card: card.into_any_element(),
        }
    }
}

/// Keep the card in the normal tree and position it after GPUI measures its
/// wrapped contents at the constrained width and maximum available height.
pub(super) struct PlacedCard {
    fit: Fit,
    card: AnyElement,
}

impl Element for PlacedCard {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.card.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // The card's absolute layout starts at the overlay's top-left.
        let offset = self.fit.origin(bounds.size.height);
        window.with_element_offset(offset, |window| self.card.prepaint(window, cx));
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.card.paint(window, cx);
    }
}
