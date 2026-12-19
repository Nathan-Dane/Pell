//! Fit a menu to a trigger within the logical client.

use super::{GROUP, TOP};
use crate::ISLAND_INSET;

const WIDTH: f32 = 220.;
const MARGIN: f32 = 10.;
const GAP: f32 = 6.;

/// Edges in logical client coordinates.
pub struct Bounds {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// The button face sits inside its island on all four sides.
pub fn header_trigger(island_left: f32, island_width: f32) -> Bounds {
    Bounds {
        left: island_left + ISLAND_INSET,
        top: TOP + ISLAND_INSET,
        right: island_left + island_width - ISLAND_INSET,
        bottom: TOP + GROUP - ISLAND_INSET,
    }
}

/// A menu's available space at a given trigger.
pub struct Fit {
    pub width: f32,
    left: f32,
    below_top: f32,
    below: f32,
    above_bottom: f32,
    above: f32,
}

impl Fit {
    pub fn new(
        client: (f32, f32),
        trigger: Bounds,
        trailing: bool,
        caption: Option<Bounds>,
    ) -> Self {
        let (client_width, client_height) = client;
        let width = WIDTH.min((client_width - MARGIN * 2.).max(0.));
        let aligned_left = if trailing {
            trigger.right - width
        } else {
            trigger.left
        };
        let left = aligned_left.min(client_width - MARGIN - width).max(MARGIN);
        let top = caption
            .filter(|bounds| left < bounds.right && left + width > bounds.left)
            .map_or(MARGIN, |bounds| MARGIN.max(bounds.bottom));
        let bottom = (client_height - MARGIN).max(MARGIN);
        let below_top = (trigger.bottom + GAP).max(top).min(bottom);
        let above_bottom = (trigger.top - GAP).min(bottom);
        Self {
            width,
            left,
            below_top,
            below: bottom - below_top,
            above_bottom,
            above: (above_bottom - top).max(0.),
        }
    }

    pub fn max_height(&self) -> f32 {
        // A card taller than the lower space can use the upper limit only
        // when there is more room above.
        self.below.max(self.above)
    }

    /// Use the card height measured at the returned width and height limit.
    pub fn origin(&self, height: f32) -> (f32, f32) {
        let top = if height > self.below && self.above > self.below {
            self.above_bottom - height
        } else {
            self.below_top
        };
        (self.left, top)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_header_faces_share_the_menu_baseline() {
        for width in [430., 430.5, 630., 630.25, 930., 930.25] {
            let header = super::super::header(width);
            let plus = header_trigger(header.edge, header.button + 2. * ISLAND_INSET);
            let file = super::super::file_face_width(width);
            let trailing = width - 138. - header.gap;
            let identity = header_trigger(
                trailing - file - 2. * ISLAND_INSET,
                file + 2. * ISLAND_INSET,
            );
            assert!(plus.right < identity.left && identity.right < trailing);
            assert_eq!((identity.top, identity.bottom), (15., 47.));
            assert_eq!(
                identity.right - identity.left,
                if width <= 630. { 26. } else { 120. }
            );
            let client = (width, 390.);
            assert_eq!(Fit::new(client, plus, false, None).origin(80.).1, 53.);
            assert_eq!(Fit::new(client, identity, true, None).origin(80.).1, 53.);
        }
    }

    #[test]
    fn width_matches_the_rendered_menu_and_keeps_both_client_margins() {
        for (client, expected) in [(740., 220.), (240., 220.), (239.5, 219.5), (18., 0.)] {
            for trailing in [false, true] {
                let trigger = Bounds {
                    left: 0.,
                    top: 10.,
                    right: client,
                    bottom: 51.,
                };
                let fit = Fit::new((client, 420.), trigger, trailing, None);
                assert_eq!(fit.width, expected);
                let expected_x = if trailing && client == 740. {
                    510.
                } else {
                    10.
                };
                assert_eq!(fit.origin(28.), (expected_x, 57.));
            }
        }
    }

    #[test]
    fn measured_height_keeps_short_cards_below_and_flips_taller_cards() {
        let client = (260.5, 161.5);
        let trigger = Bounds {
            left: 218.25,
            top: 100.5,
            right: 257.25,
            bottom: 132.5,
        };
        let fit = Fit::new(client, trigger, true, None);
        assert_eq!(fit.max_height(), 84.5);
        assert_eq!(fit.origin(13.), (30.5, 138.5));
        assert_eq!(fit.origin(50.), (30.5, 44.5));
        assert_eq!(fit.origin(fit.max_height()), (30.5, 10.));
    }

    #[test]
    fn short_client_constrains_the_card_below_a_deep_caption() {
        let client = (201.25, 90.5);
        let trigger = Bounds {
            left: 8.,
            top: 15.,
            right: 34.,
            bottom: 47.,
        };
        let caption = Bounds {
            left: 155.,
            top: 0.,
            right: 201.25,
            bottom: 62.25,
        };
        let fit = Fit::new(client, trigger, false, Some(caption));
        assert_eq!(fit.width, 181.25);
        assert_eq!(fit.max_height(), 18.25);
        assert_eq!(fit.origin(fit.max_height()), (10., 62.25));
    }
}
