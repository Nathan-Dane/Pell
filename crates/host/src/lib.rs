//! Sequence one interaction at a time. A renderer receives only WindowPort.
//! The window's owner takes a typed binding once, checks it against live
//! authority and returns the outcome before another event can proceed.
use pell_interface::{
    Event, Frame, FrameId, Id, Interaction, Invalid, Settlement, Surface, Transition, Update,
    Window, WindowPort,
};

pub fn mount<A: Copy + 'static, I: 'static>(
    surface: Surface<A, I>,
) -> Result<Box<dyn Window<A, I>>, Invalid> {
    Ok(Box::new(Host {
        interaction: Interaction::new(surface)?,
        pending: None,
        dismissed: false,
    }))
}

struct Pending<A> {
    request: Option<A>,
    adjustment: Option<Id>,
}

struct Host<A, I> {
    interaction: Interaction<A, I>,
    pending: Option<Pending<A>>,
    dismissed: bool,
}

impl<A: Copy, I> WindowPort<I> for Host<A, I> {
    fn frame(&self) -> &Frame<I> {
        self.interaction.frame()
    }

    fn input(&mut self, frame: FrameId, event: Event<'_>) -> Update {
        if self.dismissed || self.pending.is_some() {
            return Update::Ignored;
        }
        let (request, adjustment) = match self.interaction.reduce(frame, event) {
            Transition::Render(update) => {
                self.dismissed = update == Update::Dismiss;
                return update;
            }
            Transition::Invoke(action) => (action, None),
            Transition::Adjust(id, action) => (action, Some(id)),
        };
        self.pending = Some(Pending {
            request: Some(request),
            adjustment,
        });
        Update::Requested
    }
}

impl<A: Copy, I> Window<A, I> for Host<A, I> {
    fn take_request(&mut self) -> Option<A> {
        self.pending.as_mut()?.request.take()
    }

    fn settle(&mut self, result: Settlement) -> Update {
        let Some(pending) = self.pending.take_if(|p| p.request.is_none()) else {
            return Update::Ignored;
        };
        let update = self.interaction.settle(pending.adjustment, result);
        self.dismissed = update == Update::Dismiss;
        update
    }

    fn replace(&mut self, surface: Surface<A, I>) -> Result<Update, Invalid> {
        if self.dismissed || self.pending.is_some() {
            return Ok(Update::Ignored);
        }
        self.interaction.replace(surface)
    }
}
