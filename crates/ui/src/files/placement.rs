use gpui::{
    AnyElement, App, Bounds, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId,
    Pixels, Point, Size, Window, point, px,
};

const WIDTH: f32 = 220.;
const MARGIN: f32 = 10.;
const GAP: f32 = 6.;

pub(super) struct Fit {
    pub width: Pixels,
    left: Pixels,
    below_top: Pixels,
    below: Pixels,
    above_bottom: Pixels,
    above: Pixels,
}

impl Fit {
    pub(super) fn new(
        client: Size<Pixels>,
        trigger: Bounds<Pixels>,
        trailing: bool,
        caption: Option<Bounds<Pixels>>,
    ) -> Self {
        let margin = px(MARGIN);
        let gap = px(GAP);
        let width = px(WIDTH).min((client.width - margin * 2.).max(px(0.)));
        let aligned_left = if trailing {
            trigger.right() - width
        } else {
            trigger.left()
        };
        let left = aligned_left.min(client.width - margin - width).max(margin);
        let top = caption
            .filter(|bounds| left < bounds.right() && left + width > bounds.left())
            .map_or(margin, |bounds| margin.max(bounds.bottom()));
        let bottom = (client.height - margin).max(margin);
        let below_top = (trigger.bottom() + gap).max(top).min(bottom);
        let above_bottom = (trigger.top() - gap).min(bottom);
        Self {
            width,
            left,
            below_top,
            below: bottom - below_top,
            above_bottom,
            above: (above_bottom - top).max(px(0.)),
        }
    }

    pub(super) fn max_height(&self) -> Pixels {
        // A card taller than the lower space can use the upper limit only
        // when there is more room above.
        self.below.max(self.above)
    }

    pub(super) fn origin(&self, height: Pixels) -> Point<Pixels> {
        let top = if height > self.below && self.above > self.below {
            self.above_bottom - height
        } else {
            self.below_top
        };
        point(self.left, top)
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
#[derive(IntoElement)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn measured_height_keeps_short_cards_below_and_flips_taller_cards() {
        let client = size(px(260.5), px(161.5));
        let trigger = Bounds::new(point(px(218.25), px(100.5)), size(px(39.), px(32.)));
        let fit = Fit::new(client, trigger, true, None);
        assert_eq!(fit.max_height(), px(84.5));
        assert_eq!(fit.origin(px(13.)), point(px(30.5), px(138.5)));
        assert_eq!(fit.origin(px(50.)), point(px(30.5), px(44.5)));
        assert_eq!(fit.origin(fit.max_height()), point(px(30.5), px(10.)));
    }

    #[test]
    fn short_client_constrains_the_card_below_a_deep_caption() {
        let client = size(px(201.25), px(90.5));
        let trigger = Bounds::new(point(px(8.), px(15.)), size(px(26.), px(32.)));
        let caption = Bounds::new(point(px(155.), px(0.)), size(px(46.25), px(62.25)));
        let fit = Fit::new(client, trigger, false, Some(caption));
        assert_eq!(fit.width, px(181.25));
        assert_eq!(fit.max_height(), px(18.25));
        assert_eq!(fit.origin(fit.max_height()), point(px(10.), px(62.25)));
    }
}
