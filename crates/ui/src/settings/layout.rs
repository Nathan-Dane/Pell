use super::*;
use gpui::SharedString;
use pell_design::appearance::MENU_INSET;
use pell_views::preferences::PreviewKind;
use std::collections::HashMap;

pub(super) mod sample;

pub(super) fn item_height(touch: bool) -> f32 {
    if touch {
        46.
    } else {
        pell_design::appearance::MENU_ROW_HEIGHT
    }
}

pub(super) type Layout = pell_design::placement::ModalPanel;

/// Views decides which pages have an example. The panel only checks its room.
pub(super) fn preview(fit: Layout, view: &Presentation<'_>) -> Option<(PreviewKind, f32)> {
    view.preview
        .filter(|_| fit.height >= 360.)
        .map(|kind| (kind, if fit.narrow() { 138. } else { 172. }))
}
pub(super) fn menu(
    fit: Layout,
    anchor: Option<gpui::Bounds<Pixels>>,
    count: usize,
    touch: bool,
) -> (f32, f32, f32, f32) {
    let (w, h) = fit.viewport;
    let sheet = fit.sheet(touch);
    let width = if sheet {
        w
    } else {
        228_f32.min((w - 16.).max(0.))
    };
    let max = (h - fit.clearance - 8.).max(0.);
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
        .unwrap_or((fit.left + fit.width, fit.top, fit.top + 44.));
    let x = (right - width).clamp(8., (w - width - 8.).max(8.));
    let below = (h - 12. - bottom).max(0.);
    let above = (top - fit.clearance - 4.).max(0.);
    if below >= wanted || below >= above {
        (x, bottom + 4., width, wanted.min(below))
    } else {
        let height = wanted.min(above);
        (x, top - height - 4., width, height)
    }
}

/// Padding and border on both sides of an option's label.
pub(super) const OPTION_CHROME: f32 = 24.;

/// Label widths at the control size, shaped once per label in a frame. GPUI
/// already keeps shaped lines between frames.
pub(super) struct Widths(HashMap<&'static str, f32>);

impl Widths {
    pub fn measure<'a>(
        rows: impl Iterator<Item = &'a Row>,
        mut shape: impl FnMut(&'static str) -> f32,
    ) -> Self {
        let mut widths = HashMap::new();
        for row in rows {
            let options = match &row.control {
                Control::Choice(options) | Control::Menu(options) => options.as_slice(),
                Control::Switch { .. } | Control::Stepper { .. } | Control::Description { .. } => {
                    &[]
                }
            };
            for label in options.iter().map(|o| o.label).chain([row.name]) {
                widths.entry(label).or_insert_with(|| shape(label));
            }
        }
        Self(widths)
    }

    pub fn of(&self, label: &'static str) -> f32 {
        *self.0.get(label).expect("visible labels are measured")
    }

    /// Whether the options of an inline choice fit beside its name.
    pub fn inline(&self, row: &Row, room: f32) -> bool {
        let Control::Choice(options) = &row.control else {
            return true;
        };
        let width = options
            .iter()
            .map(|o| self.of(o.label) + OPTION_CHROME + 1.)
            .sum::<f32>()
            + 6.;
        width <= room * 0.62 && width + self.of(row.name) + 72. <= room
    }
}

pub(super) fn shape(w: &Window, label: impl Into<SharedString>, size: f32) -> f32 {
    let label = label.into();
    let run = w.text_style().to_run(label.len());
    w.text_system()
        .shape_line(label, px(size), &[run], None)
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
            (600., 184.),
            (819., 184.),
            (820., 184.),
            (1920., 184.),
        ] {
            let fit = Layout::fit(width, 900.);
            assert_eq!(fit.rail, rail);
            assert!(fit.width <= 780. && fit.left >= 8. && fit.top >= 44.);
            assert_eq!(fit.height, if rail == 0. { 404. } else { 470. });
        }
        let mut panel = Panel::new(Catalog::new(Settings::default(), Access::Editable));
        let height = |panel: &Panel, width, height| {
            preview(Layout::fit(width, height), &panel.present()).map(|(_, height)| height)
        };
        assert_eq!(height(&panel, 320., 411.), None);
        assert_eq!(height(&panel, 320., 412.), Some(138.));
        assert_eq!(height(&panel, 820., 432.), Some(172.));
        let changed = panel
            .present()
            .offer(Target::Page(Destination::Changed))
            .expect("Changed");
        panel.dispatch(&changed, Input::Activate);
        assert_eq!(height(&panel, 820., 660.), None);
    }
    #[test]
    fn folding_shapes_each_label_once_and_settles_after_one_projection() {
        use pell_views::preferences::fixture;
        let mut panel = Panel::new(fixture::catalog());
        for width in [320., 600., 820.] {
            let fit = Layout::fit(width, 660.);
            let folds = |panel: &Panel| {
                let view = panel.present();
                let mut shaped = Vec::new();
                let widths = Widths::measure(paint::visible_rows(&view), |label| {
                    shaped.push(label);
                    label.len() as f32 * 7.
                });
                let folded = view.needs_fold(|row| widths.inline(row, fit.room()));
                let calls = shaped.len();
                shaped.sort_unstable();
                shaped.dedup();
                assert_eq!(shaped.len(), calls);
                folded
            };
            let folded = folds(&panel);
            panel.set_layout(fit.narrow(), folded);
            // The answer cannot depend on the current fold.
            assert_eq!(folds(&panel), folded);
        }
    }

    #[test]
    fn rail_and_content_share_the_card_width() {
        for (width, inset, room) in [(320., 0., 268.), (740., 8., 472.), (1200., 10., 518.)] {
            let fit = Layout::fit(width, 511.);
            assert_eq!(fit.inset(), inset);
            assert_eq!(fit.room(), room);
        }
    }

    #[test]
    fn three_counts_rows_have_equal_menu_insets() {
        for (width, touch) in [(740., false), (320., true)] {
            let fit = Layout::fit(width, 511.);
            let (_, _, _, height) = menu(fit, None, 3, touch);
            assert_eq!(height - 3. * item_height(touch), 2. * MENU_INSET);
        }
    }
    #[test]
    fn native_caption_moves_card_menu_and_touch_sheet_together() {
        let fit = Layout::below_caption(430., 390., 68.);
        assert_eq!(
            (fit.left, fit.top, fit.width, fit.height),
            (8., 68., 414., 314.)
        );
        let b = gpui::Bounds::new(
            gpui::point(px(180.), px(320.)),
            gpui::size(px(104.), px(30.)),
        );
        let (_, top, _, height) = menu(fit, Some(b), 20, false);
        assert_eq!((top, top + height), (68., 316.));
        let (_, top, _, height) = menu(fit, Some(b), 20, true);
        assert_eq!((top, top + height), (76., 390.));
        assert_eq!(
            Layout::below_caption(430., 390., 32.),
            Layout::fit(430., 390.)
        );
    }
    #[test]
    fn list_flips_and_sheet_stays_below_caption() {
        let fit = Layout::fit(320., 380.);
        let b = gpui::Bounds::new(
            gpui::point(px(180.), px(320.)),
            gpui::size(px(104.), px(30.)),
        );
        let (x, y, w, h) = menu(fit, Some(b), 4, false);
        assert!(x >= 8. && x + w <= 312. && y >= 44. && y + h < 320.);
        let (x, y, w, h) = menu(fit, Some(b), 12, true);
        assert_eq!((x, w, y + h), (0., 320., 380.));
        assert!(y >= 44.);
    }
}
