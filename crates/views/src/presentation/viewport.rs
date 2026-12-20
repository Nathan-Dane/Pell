use super::{Anchor, Presenter, Rejection, Snapshot, SourceCapture, Zoom};

/// Native geometry survives a revision, but must be restored on reattachment.
#[derive(Clone, Copy)]
pub struct SourceBinding(Snapshot, u64);

impl SourceBinding {
    pub(super) fn new((snapshot, binding): (Snapshot, u64)) -> Self {
        Self(snapshot, binding)
    }

    pub(super) fn snapshot(self) -> Snapshot {
        self.0
    }

    pub fn same_binding(self, other: Self) -> bool {
        self.0.same_session(other.0) && self.1 == other.1
    }
}

impl Presenter {
    pub fn zoom_source(&mut self, input: &SourceCapture, zoom: Zoom) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        let session = &editor.session.actions;
        let pane = &mut editor.pane.source;
        let mut viewport = pane.viewport(session)?;
        viewport.zoom = zoom;
        pane.set_viewport(session, viewport)
    }

    /// The displayed row must be in committed byte coordinates.
    pub fn remember_source_row(
        &mut self,
        input: &SourceCapture,
        reading: Anchor,
    ) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        if editor.pane.composition.is_some() {
            return Err(Rejection::Stale);
        }
        let session = &editor.session.actions;
        let pane = &mut editor.pane.source;
        let mut viewport = pane.viewport(session)?;
        viewport.reading = reading;
        pane.set_viewport(session, viewport)
    }
}
