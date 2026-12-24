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
        if viewport.zoom != zoom {
            viewport.zoom = zoom;
            pane.set_viewport(session, viewport)?;
            editor.pane.settings = editor
                .pane
                .settings
                .checked_add(1)
                .expect("settings exhausted");
        }
        Ok(())
    }

    /// Validate the frame before adopting native geometry, even when the reading
    /// anchor stays put. Rows in preedit have no committed byte coordinates.
    pub fn adopt_source_frame(
        &mut self,
        input: &SourceCapture,
        reading: Anchor,
    ) -> Result<(), Rejection> {
        let editor = self.checked_editor(input)?;
        let viewport = editor.pane.source.viewport(&editor.session.actions)?;
        if viewport != input.viewport() {
            return Err(Rejection::Stale);
        }
        if input.is_marked() || viewport.reading == reading {
            return Ok(());
        }
        self.remember_source_row(input, reading)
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
