use super::*;
use pell_views::presentation::table_tools::menu::Availability;

impl Menu {
    pub(super) fn actions(&self) -> impl Iterator<Item = (usize, Action)> + '_ {
        self.lines
            .iter()
            .enumerate()
            .flat_map(move |(i, line)| line.actions(self.reset).iter().map(move |&a| (i, a)))
    }

    fn availability(&self) -> Availability<'_> {
        Availability {
            target: &self.target,
            editable: self.editable,
            impact: self.impact,
            minimum: self.size <= 40.,
            maximum: self.size >= self.limit,
        }
    }

    pub(super) fn order(&self, g: &Grid<'_, '_>) -> Option<Action> {
        let sort: Option<(usize, Direction)> = g.order().and_then(|o| o.sort);
        self.target.order(sort)
    }

    pub(super) fn stops(&self, g: &Grid<'_, '_>) -> Vec<Action> {
        self.availability().stops(g, self.actions().map(|(_, a)| a))
    }

    pub(super) fn reason(&self, a: Action, g: &Grid<'_, '_>) -> Option<&'static str> {
        self.availability().reason(a, g)
    }

    pub(super) fn counts(&self, a: Action) -> (usize, usize) {
        a.counts(self.impact)
    }

    pub(super) fn focus(&mut self, a: Action, w: &mut Window, cx: &mut Context<Host>) {
        if self.cursor != Some(a) {
            self.confirm = None;
        }
        self.cursor = Some(a);
        self.hover = None;
        w.focus(&self.handles[a as usize], cx);
        if let Some((i, _)) = self.actions().find(|&(_, item)| item == a) {
            self.scroll.scroll_to_item(i);
        }
    }

    pub(super) fn refresh(&mut self, g: &Grid<'_, '_>, size: f32, limit: f32) {
        self.size = size;
        self.limit = limit;
        self.reset = g
            .column_widths()
            .get(self.target.col)
            .is_some_and(Option::is_some);
        let sized = g.column_widths().iter().flatten().take(2).count();
        self.lines = self
            .target
            .lines(self.editable, g.header(), sized)
            .into_iter()
            .map(Line::from)
            .collect();
        self.confirm = None;
    }
}
