use super::*;
use pell_design::appearance::MENU_INSET;

pub(super) fn item_height(touch: bool) -> f32 {
    if touch { 46. } else { 34. }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Layout {
    pub viewport: (f32, f32),
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
    pub rail: f32,
    pub pad: f32,
}

impl Layout {
    pub fn current(window: &Window) -> Self {
        let size = window.viewport_size();
        Self::fit(size.width.into(), size.height.into())
    }
    pub fn sheet(self, touch: bool) -> bool {
        touch && self.viewport.0 < 520.
    }

    pub fn fit(width: f32, height: f32) -> Self {
        let (margin, rail, cap) = if width < 600. {
            (8., 0., 404.)
        } else if width < 820. {
            (16., 172., 470.)
        } else {
            (28., 210., 470.)
        };
        let w = (width - 2. * margin).clamp(0., 780.);
        let h = (height - 44. - margin).clamp(0., cap);
        Self {
            viewport: (width, height),
            left: (width - w) * 0.5,
            top: ((height - h) * 0.5).max(44.),
            width: w,
            height: h,
            rail,
            pad: if width < 600. {
                18.
            } else if width < 820. {
                22.
            } else {
                34.
            },
        }
    }
    pub fn inset(self) -> f32 {
        if self.narrow() {
            0.
        } else if self.viewport.0 < 820. {
            8.
        } else {
            10.
        }
    }
    pub fn room(self) -> f32 {
        (self.width - self.inset() - self.rail - 2. * self.pad).max(0.)
    }
    pub fn narrow(self) -> bool {
        self.rail == 0.
    }
    pub fn preview_height(self, view: &Presentation<'_>) -> Option<f32> {
        (self.height >= 360.
            && view.query.trim().is_empty()
            && view.selected != Destination::Changed)
            .then_some(if self.narrow() { 138. } else { 172. })
    }
    pub fn menu(
        self,
        anchor: Option<gpui::Bounds<Pixels>>,
        count: usize,
        touch: bool,
    ) -> (f32, f32, f32, f32) {
        let (w, h) = self.viewport;
        let sheet = self.sheet(touch);
        let width = if sheet {
            w
        } else {
            228_f32.min((w - 16.).max(0.))
        };
        let max = (h - 52.).max(0.);
        let wanted = (count as f32 * item_height(touch) + 2. * MENU_INSET)
            .min(360.)
            .min(max);
        if sheet {
            return (0., h - wanted, width, wanted);
        }
        let (right, top, bottom) = anchor
            .map(|b| {
                (
                    f32::from(b.right()),
                    f32::from(b.top()),
                    f32::from(b.bottom()),
                )
            })
            .unwrap_or((self.left + self.width, self.top, self.top + 44.));
        let x = (right - width).clamp(8., (w - width - 8.).max(8.));
        let below = (h - 12. - bottom).max(0.);
        let above = (top - 48.).max(0.);
        if below >= wanted || below >= above {
            (x, bottom + 4., width, wanted.min(below))
        } else {
            let height = wanted.min(above);
            (x, top - height - 4., width, height)
        }
    }
}

pub(super) fn measure(w: &Window, label: &'static str) -> f32 {
    let run = w.text_style().to_run(label.len());
    w.text_system()
        .shape_line(label.into(), px(13.), &[run], None)
        .width
        .ceil()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn caption_and_preview_survive_resizing() {
        for (width, rail) in [
            (300., 0.),
            (599., 0.),
            (600., 172.),
            (819., 172.),
            (820., 210.),
            (1920., 210.),
        ] {
            let fit = Layout::fit(width, 900.);
            assert_eq!(fit.rail, rail);
            assert!(fit.width <= 780. && fit.left >= 8. && fit.top >= 44.);
            assert_eq!(fit.height, if rail == 0. { 404. } else { 470. });
        }
        let panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        assert_eq!(
            Layout::fit(320., 411.).preview_height(&panel.present()),
            None
        );
        assert_eq!(
            Layout::fit(320., 412.).preview_height(&panel.present()),
            Some(138.)
        );
        assert_eq!(
            Layout::fit(820., 432.).preview_height(&panel.present()),
            Some(172.)
        );
    }
    #[test]
    fn rail_and_content_share_the_card_width() {
        for (width, inset, room) in [(320., 0., 268.), (740., 8., 484.), (1200., 10., 492.)] {
            let fit = Layout::fit(width, 511.);
            assert_eq!(fit.inset(), inset);
            assert_eq!(fit.room(), room);
        }
    }

    #[test]
    fn three_counts_rows_have_equal_menu_insets() {
        for (width, touch) in [(740., false), (320., true)] {
            let fit = Layout::fit(width, 511.);
            let (_, _, _, height) = fit.menu(None, 3, touch);
            assert_eq!(height - 3. * item_height(touch), 2. * MENU_INSET);
        }
    }
    #[test]
    fn list_flips_and_sheet_stays_below_caption() {
        let fit = Layout::fit(320., 380.);
        let b = gpui::Bounds::new(
            gpui::point(px(180.), px(320.)),
            gpui::size(px(104.), px(30.)),
        );
        let (x, y, w, h) = fit.menu(Some(b), 4, false);
        assert!(x >= 8. && x + w <= 312. && y >= 44. && y + h < 320.);
        let (x, y, w, h) = fit.menu(Some(b), 12, true);
        assert_eq!((x, w, y + h), (0., 320., 380.));
        assert!(y >= 44.);
    }
}
