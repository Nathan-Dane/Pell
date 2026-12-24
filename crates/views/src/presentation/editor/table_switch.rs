use super::{Editor, PaneView, Selection};
use crate::{
    source::{Affinity, Anchor},
    surface::Display,
};

impl Editor {
    pub(in crate::presentation) fn can_switch(&self, display: Display) -> bool {
        match display {
            Display::Text => self.pane.view != PaneView::SOURCE,
            Display::Table => self.pane.view == PaneView::SOURCE && self.pane.table.is_some(),
            Display::Bytes => false,
        }
    }

    pub(super) fn switch_table(&mut self, view: PaneView) {
        self.retire_binding();
        self.pane.message = None;
        self.pane.order_cleared = false;
        self.pane.view = view;
        if view == PaneView::SOURCE {
            self.show_source();
            self.pane.refresh_target();
        } else {
            self.follow_source();
        }
    }

    fn show_source(&mut self) {
        let actions = &self.session.actions;
        let prefix = self.session.prefix().len();
        let table = self.pane.table.as_mut().expect("table pane");
        let source = &mut self.pane.source;
        if table.source_unchanged() {
            return;
        }
        if let Some(range) = table.source_range().expect("indexed record") {
            let anchor = |offset: u64| Anchor {
                byte: (offset as usize)
                    .checked_sub(prefix)
                    .expect("field follows the file prefix"),
                affinity: Affinity::After,
            };
            let selection = Selection {
                anchor: anchor(range.start),
                head: anchor(range.end),
            };
            source
                .select(actions, selection)
                .expect("indexed field belongs to this snapshot");
            let mut viewport = source.viewport(actions).expect("current source");
            viewport.reading = selection.anchor;
            source.set_viewport(actions, viewport).expect("field start");
        } else {
            // A missing cell has no bytes. Never leave another field selected
            // for replacement on its behalf.
            source
                .select(actions, Selection::caret(source.selection().head))
                .expect("current caret");
        }
        let (anchor, head) = file_selection(source.selection(), prefix);
        table.remember_source(anchor, head);
    }

    pub(in crate::presentation) fn follow_source(&mut self) {
        let (anchor, head) =
            file_selection(self.pane.source.selection(), self.session.prefix().len());
        let table = self.pane.table.as_mut().expect("table pane");
        self.pane.order_cleared = table.follow_source(anchor, head).expect("indexed record");
    }
}

fn file_selection(selection: Selection, prefix: usize) -> (u64, u64) {
    let file = |anchor: Anchor| (anchor.byte + prefix) as u64;
    (file(selection.anchor), file(selection.head))
}
