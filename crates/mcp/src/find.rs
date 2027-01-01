//! An independent, passive search. Only the initiating grant may collect hits.
use super::{Client, Refusal};
use pell_actions::{
    Snapshot,
    command::{FindPort, FindWork, SearchResult},
};
use pell_contracts::{Command, Document, FIND_SEARCH, FIND_STEP};
use std::sync::Arc;

/// Both the captured work and the worker reply stay opaque to request handlers.
pub struct Search<T> {
    owner: Arc<()>,
    inner: T,
}

impl<W: FindWork> Search<W> {
    /// Run off the input thread. A cancelled search has no delivery.
    pub fn run(
        self,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Option<Search<W::Delivery>>, Refusal> {
        let reply = self.inner.run(cancelled).map_err(Refusal::Rejected)?;
        Ok(reply.map(|inner| Search {
            owner: self.owner,
            inner,
        }))
    }
}

impl<P: FindPort + ?Sized> Client<'_, P> {
    pub fn find_search(
        &self,
        expected: Snapshot,
        query: &str,
        case: P::Case,
    ) -> Result<Search<P::Work>, Refusal> {
        self.authorize(FIND_SEARCH)?;
        let inner = self
            .port
            .find_search(expected, query, case)
            .map_err(Refusal::Rejected)?;
        Ok(Search {
            owner: Arc::clone(&self.grant.identity),
            inner,
        })
    }

    pub fn deliver_find(
        &self,
        delivery: Search<<P::Work as FindWork>::Delivery>,
    ) -> Result<SearchResult, Refusal> {
        let delivery = self.authorize_delivery(FIND_SEARCH, delivery)?;
        self.port.deliver_find(delivery).map_err(Refusal::Rejected)
    }

    /// Consume a completed scan for one lookup without revealing the match.
    pub fn find_step(
        &self,
        delivery: Search<<P::Work as FindWork>::Delivery>,
        from: &P::Position,
        direction: P::Direction,
        wrap: bool,
    ) -> Result<Option<P::Step>, Refusal> {
        let delivery = self.authorize_delivery(FIND_STEP, delivery)?;
        self.port
            .find_step(delivery, from, direction, wrap)
            .map_err(Refusal::Rejected)
    }

    fn authorize_delivery<T>(
        &self,
        command: Command<Document>,
        delivery: Search<T>,
    ) -> Result<T, Refusal> {
        if !Arc::ptr_eq(&self.grant.identity, &delivery.owner) {
            return Err(Refusal::Denied);
        }
        self.authorize(command)?;
        Ok(delivery.inner)
    }
}
