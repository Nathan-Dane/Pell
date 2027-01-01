use pell_contracts::{Access, Command, Definition, Visit, files::Refusal};
use std::sync::{Arc, Weak};

/// Live facts sampled by the window owner. They confer no authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Ready,
    Held,
    Unknown,
}

/// One outstanding mount. Dropping all its bindings ends its lifetime even
/// when the menu disappears without an explicit dismissal event.
#[derive(Default)]
pub(crate) struct ViewLease(Weak<()>);

pub(crate) struct Ticket(Arc<()>, Definition);

impl ViewLease {
    pub(crate) fn issue(&mut self, command: Command<Visit>) -> Ticket {
        let occurrence = Arc::new(());
        self.0 = Arc::downgrade(&occurrence);
        Ticket(occurrence, command.definition())
    }

    pub(crate) fn pair(
        &mut self,
        first: Command<Visit>,
        second: Command<Visit>,
    ) -> (Ticket, Ticket) {
        let first = self.issue(first);
        let second = Ticket(Arc::clone(&first.0), second.definition());
        (first, second)
    }

    pub(crate) fn consume(
        &mut self,
        ticket: Ticket,
        command: Command<Visit>,
        required: &[Access],
        input: Input,
    ) -> Result<(), Refusal> {
        // A foreign release cannot invalidate the owner's current binding.
        if !self.0.ptr_eq(&Arc::downgrade(&ticket.0))
            || ticket.1 != command.definition()
            || ticket.1.access != required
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
        let wrong = lease.issue(COLLAPSE_ALL);
        assert_eq!(
            lease.consume(wrong, OPEN_LISTED, &[Access::Open], Input::Ready),
            Err(Refusal::Denied)
        );
        let ticket = lease.issue(COLLAPSE_ALL);
        // Simulate duplicated delivery below the non-Clone public API.
        let duplicate = Ticket(Arc::clone(&ticket.0), ticket.1);
        assert_eq!(
            lease.consume(ticket, COLLAPSE_ALL, &[Access::View], Input::Ready),
            Ok(())
        );
        assert_eq!(
            lease.consume(duplicate, COLLAPSE_ALL, &[Access::View], Input::Ready),
            Err(Refusal::Denied)
        );
    }
}
