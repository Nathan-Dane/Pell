use super::*;

impl Menu {
    pub(super) fn actions(&self) -> impl Iterator<Item = (usize, Action)> + '_ {
        self.lines.iter().enumerate().flat_map(move |(i, line)| {
            let actions = match line {
                Line::Command(a) => std::slice::from_ref(a),
                _ => line.actions(self.reset),
            };
            actions.iter().map(move |&a| (i, a))
        })
    }

    pub(super) fn order(&self, g: &Grid<'_, '_>) -> Option<Action> {
        match g.order().and_then(|o| o.sort) {
            None => Some(FileOrder),
            Some((c, _)) if c != self.target.col => None,
            Some((_, Direction::Ascending)) => Some(Ascending),
            Some((_, Direction::Descending)) => Some(Descending),
        }
    }

    pub(super) fn stops(&self, g: &Grid<'_, '_>) -> Vec<Action> {
        self.actions()
            .map(|(_, a)| a)
            .filter(|&a| {
                (!SORTS.contains(&a) || a == self.order(g).unwrap_or(FileOrder))
                    && self.reason(a, g).is_none()
            })
            .collect()
    }

    pub(super) fn reason(&self, a: Action, g: &Grid<'_, '_>) -> Option<&'static str> {
        if a == Minus && self.size <= 40. {
            return Some(text::MIN_WIDTH);
        }
        if a == Plus && self.size >= self.limit {
            return Some(text::MAX_WIDTH);
        }
        if matches!(a, Copy | Width | Plus | Minus | Reset | Fit | ResetAll) {
            return None;
        }
        if SORTS.contains(&a) {
            return (g.index().state() != pell_views::surface::table::TableState::Complete)
                .then_some(text::READ_ONLY);
        }
        if !self.editable || g.edits_locked() {
            return Some(text::READ_ONLY);
        }
        if matches!(a, Cut | Clear) && !self.target.filled {
            return Some(text::EMPTY);
        }
        if matches!(a, Above | DeleteRow) && g.header() && self.target.row == Some(0) {
            return Some(text::HEADER);
        }
        if a == DeleteRow && g.index().records() == 1 {
            return Some(text::ONLY_ROW);
        }
        if a == DeleteColumn && g.index().columns() == 1 {
            return Some(text::ONLY_COLUMN);
        }
        if a.deletion() && self.impact.is_none() {
            return Some(text::CHECKING);
        }
        None
    }

    pub(super) fn counts(&self, a: Action) -> (usize, usize) {
        let n = self.impact.unwrap_or_default();
        if a == DeleteRow {
            (n.row, 0)
        } else {
            (n.column, n.hidden)
        }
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
        self.lines = self.target.lines(self.editable, g.header(), sized);
        self.confirm = None;
    }
}
