use pell_contracts::{Access, Command, Visit, files::Refusal};
use std::sync::{Arc, Weak};

/// Live facts sampled by the window owner. They confer no authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Ready,
    Held,
    Unknown,
}

/// One outstanding occurrence. Dropping the call ends its lifetime even
/// when the menu disappears without an explicit dismissal event.
#[derive(Default)]
pub(crate) struct ViewLease(Weak<()>);

pub(crate) struct Ticket(Arc<()>);

impl ViewLease {
    pub(crate) fn issue(&mut self) -> Ticket {
        let occurrence = Arc::new(());
        self.0 = Arc::downgrade(&occurrence);
        Ticket(occurrence)
    }

    pub(crate) fn consume(
        &mut self,
        ticket: Ticket,
        command: Command<Visit>,
        input: Input,
    ) -> Result<(), Refusal> {
        // A foreign release cannot invalidate the owner's current binding.
        if !self.0.ptr_eq(&Arc::downgrade(&ticket.0))
            || command.definition().access != [Access::View]
        {
            return Err(Refusal::Denied);
        }
        *self = Self::default();
        match input {
            Input::Ready => Ok(()),
            Input::Held | Input::Unknown => Err(Refusal::Busy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_contracts::{COLLAPSE_ALL, OPEN_LISTED};

    #[test]
    fn a_matching_ticket_cannot_cross_access_classes_or_be_replayed() {
        let mut lease = ViewLease::default();
        let wrong = lease.issue();
        assert_eq!(
            lease.consume(wrong, OPEN_LISTED, Input::Ready),
            Err(Refusal::Denied)
        );
        let ticket = lease.issue();
        // Simulate duplicated delivery below the non-Clone public API.
        let duplicate = Ticket(Arc::clone(&ticket.0));
        assert_eq!(lease.consume(ticket, COLLAPSE_ALL, Input::Ready), Ok(()));
        assert_eq!(
            lease.consume(duplicate, COLLAPSE_ALL, Input::Ready),
            Err(Refusal::Denied)
        );
    }
}
