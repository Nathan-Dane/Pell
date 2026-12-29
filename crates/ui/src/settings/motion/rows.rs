//! Movement of the controls in the visible rows, keyed by row identity.
use super::{Clock, Transition};
use crate::settings::{
    layout::{OPTION_CHROME, Widths},
    paint,
};
use pell_views::preferences::{Choice, Control, OptionId, Presentation, Row, RowId};
use std::collections::{HashMap, HashSet};

const CONTROL: f32 = 190.;

#[derive(Default)]
pub(in crate::settings) struct Rows(HashMap<RowId, Tracks>);

#[derive(Default)]
struct Tracks {
    control: Option<Track>,
    reset: Option<Transition<1>>,
}

enum Track {
    Switch(Transition<1>),
    /// Left edge and width of the fill behind the selected option.
    Segments(OptionId, Transition<2>),
}

/// Outer left edge and width of the selected option, from the first option.
fn segment(options: &[Choice], widths: &Widths) -> Option<(OptionId, [f32; 2])> {
    let mut left = 0.;
    for option in options {
        let width = widths.of(option.label) + OPTION_CHROME;
        if option.selected {
            return Some((option.id, [left, width]));
        }
        left += width;
    }
    None
}

impl Track {
    fn advance(
        track: Option<Self>,
        row: &Row,
        menu: bool,
        widths: &Widths,
        clock: &Clock,
    ) -> Option<Self> {
        match &row.control {
            Control::Switch { on, .. } => {
                let to = [if *on { 1. } else { 0. }];
                let mut position = match track {
                    Some(Self::Switch(position)) => position,
                    _ => Transition::still(to),
                };
                position.travel(to, CONTROL, clock);
                Some(Self::Switch(position))
            }
            Control::Choice(options) if !menu => {
                let (selected, to) = segment(options, widths)?;
                let mut fill = match track {
                    // Moved or remeasured options are not a new selection.
                    Some(Self::Segments(old, fill)) if old != selected || fill.to == to => fill,
                    _ => Transition::still(to),
                };
                fill.travel(to, CONTROL, clock);
                Some(Self::Segments(selected, fill))
            }
            Control::Choice(_)
            | Control::Menu(_)
            | Control::Stepper { .. }
            | Control::Description { .. } => None,
        }
    }
}

impl Rows {
    /// Sample every visible row once, before painting. A row that went away
    /// starts settled when it returns.
    pub fn advance(&mut self, view: &Presentation<'_>, widths: &Widths, clock: &Clock) {
        let visible = || paint::visible_rows(view);
        let ids: HashSet<_> = visible().map(|row| row.id).collect();
        self.0.retain(|id, _| ids.contains(id));
        for row in visible() {
            let tracks = self.0.entry(row.id).or_default();
            tracks.control =
                Track::advance(tracks.control.take(), row, view.is_menu(row), widths, clock);
            if let Some(reset) = &mut tracks.reset {
                reset.frame(clock);
                if !reset.moving() {
                    tracks.reset = None;
                }
            }
        }
    }

    pub fn reset(&mut self, row: RowId, ms: f32) {
        self.0.entry(row).or_default().reset = Some(Transition::new([0.], [1.], ms));
    }

    /// A refused change brings its reset button back at once.
    pub fn cancel_resets(&mut self) {
        for tracks in self.0.values_mut() {
            tracks.reset = None;
        }
    }

    pub fn switch(&self, row: RowId) -> Option<f32> {
        match self.0.get(&row)?.control {
            Some(Track::Switch(position)) => Some(position.shown()[0]),
            _ => None,
        }
    }

    pub fn segment(&self, row: RowId) -> Option<[f32; 2]> {
        match self.0.get(&row)?.control {
            Some(Track::Segments(_, fill)) => Some(fill.shown()),
            _ => None,
        }
    }

    /// Progress of a departing reset button.
    pub fn departing(&self, row: RowId) -> Option<f32> {
        Some(self.0.get(&row)?.reset.as_ref()?.shown()[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::preferences::{
        Access, Catalog, Destination, Event, LineSpacing, Panel, Settings, Target, ThemeChoice,
        fixture,
    };
    use std::time::{Duration, Instant};

    fn widths(view: &Presentation<'_>) -> Widths {
        Widths::measure(paint::visible_rows(view), |label| label.len() as f32 * 7.)
    }

    fn step(rows: &mut Rows, panel: &Panel, clock: &Clock) {
        let view = panel.present();
        rows.advance(&view, &widths(&view), clock);
    }

    fn switches(panel: &Panel) -> Vec<RowId> {
        paint::visible_rows(&panel.present())
            .filter(|row| matches!(row.control, Control::Switch { .. }))
            .map(|row| row.id)
            .collect()
    }

    #[test]
    fn each_switch_moves_alone_and_an_unrelated_save_changes_nothing() {
        let start = Instant::now();
        let at = |ms| Clock::new(start + Duration::from_millis(ms), false);
        let off = Settings::default();
        let on = Settings {
            folders_first: true,
            ..off
        };
        let mut panel = Panel::new(fixture::catalog_for(off));
        let [group, outline] = switches(&panel)[..] else {
            panic!("two switches")
        };
        let mut rows = Rows::default();
        step(&mut rows, &panel, &at(0));
        panel.replace(fixture::catalog_for(on));
        step(&mut rows, &panel, &at(10));
        assert_eq!(rows.switch(group), Some(0.));
        step(&mut rows, &panel, &at(43));
        let moving = rows.switch(group).expect("switch");
        assert!(moving > 0. && moving < 1.);
        assert_eq!(rows.switch(outline), Some(0.));

        // A save elsewhere neither restarts nor finishes the movement.
        panel.replace(fixture::catalog_for(Settings {
            line_spacing: LineSpacing::Relaxed,
            ..on
        }));
        step(&mut rows, &panel, &at(43));
        assert_eq!(rows.switch(group), Some(moving));

        // The reverse starts where the thumb was last seen.
        panel.replace(fixture::catalog_for(off));
        step(&mut rows, &panel, &at(90));
        assert_eq!(rows.switch(group), Some(moving));
        let reduced = Clock::new(start + Duration::from_millis(95), true);
        step(&mut rows, &panel, &reduced);
        assert_eq!(rows.switch(group), Some(0.));
        assert!(!reduced.needs_frame());
    }

    #[test]
    fn segments_keep_position_and_width_when_interrupted() {
        let start = Instant::now();
        let at = |ms| Clock::new(start + Duration::from_millis(ms), false);
        let catalog = |theme| {
            Catalog::new(
                Settings {
                    theme,
                    ..Settings::default()
                },
                Access::Editable,
            )
        };
        let mut panel = Panel::new(catalog(ThemeChoice::FollowSystem));
        let theme = paint::visible_rows(&panel.present())
            .next()
            .expect("theme")
            .id;
        let mut rows = Rows::default();
        step(&mut rows, &panel, &at(0));
        let first = rows.segment(theme).expect("fill");
        panel.replace(catalog(ThemeChoice::Dark));
        step(&mut rows, &panel, &at(1));
        assert_eq!(rows.segment(theme), Some(first));
        step(&mut rows, &panel, &at(17));
        let shown = rows.segment(theme).expect("fill");
        assert!(shown[0] > first[0] && shown[1] < first[1]);
        panel.replace(catalog(ThemeChoice::Light));
        step(&mut rows, &panel, &at(33));
        assert_eq!(rows.segment(theme), Some(shown));
        let end = at(600);
        step(&mut rows, &panel, &end);
        assert!(!end.needs_frame());
        let light = rows.segment(theme).expect("fill");
        let system = first[1];
        assert_eq!(light, [system, 5. * 7. + OPTION_CHROME]);

        // New glyph widths, as after a display change, are not a selection.
        let view = panel.present();
        let wider = Widths::measure(paint::visible_rows(&view), |label| label.len() as f32 * 8.);
        let clock = at(616);
        rows.advance(&view, &wider, &clock);
        assert!(!clock.needs_frame());
        assert_eq!(rows.segment(theme), Some([6. * 8. + 24., 5. * 8. + 24.]));
    }

    #[test]
    fn a_row_that_left_returns_settled_and_a_failed_reset_returns_its_button() {
        let start = Instant::now();
        let at = |ms| Clock::new(start + Duration::from_millis(ms), false);
        let mut panel = Panel::new(fixture::catalog_for(Settings::default()));
        let example = panel.present().selected;
        let group = switches(&panel)[0];
        let mut rows = Rows::default();
        step(&mut rows, &panel, &at(0));
        rows.reset(group, 240.);
        step(&mut rows, &panel, &at(0));
        step(&mut rows, &panel, &at(16));
        assert!(rows.departing(group).is_some_and(|t| t > 0. && t < 1.));
        rows.cancel_resets();
        assert_eq!(rows.departing(group), None);

        let go = |panel: &mut Panel, page: Destination| {
            let offer = panel.present().offer(Target::Page(page)).expect("page");
            panel.dispatch(&offer, Event::Activate);
        };
        go(&mut panel, Destination::Changed);
        step(&mut rows, &panel, &at(20));
        assert_eq!(rows.switch(group), None);
        panel.replace(fixture::catalog_for(Settings {
            folders_first: true,
            ..Settings::default()
        }));
        go(&mut panel, example);
        let clock = at(40);
        step(&mut rows, &panel, &clock);
        assert_eq!(rows.switch(group), Some(1.));
        assert!(!clock.needs_frame());
    }
}
