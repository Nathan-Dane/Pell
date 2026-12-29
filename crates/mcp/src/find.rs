//! An independent, passive search. Only the initiating grant may collect hits.
use super::{Client, Refusal};
use pell_actions::{
    Snapshot,
    command::{FIND_SEARCH, FindPort, FindWork, SearchResult},
};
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
        if !Arc::ptr_eq(&self.grant.identity, &delivery.owner) {
            return Err(Refusal::Denied);
        }
        self.authorize(FIND_SEARCH)?;
        self.port
            .deliver_find(delivery.inner)
            .map_err(Refusal::Rejected)
    }
}
