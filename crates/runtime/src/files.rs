//! The window binds a menu occurrence to the visit and listing it displayed.
//! Only the owning window can admit it, synchronously before browser mutation.
use crate::gate::{Ticket, ViewLease};
use pell_contracts::{Access, COLLAPSE_ALL, REFRESH};
use std::sync::Weak;

pub use crate::gate::Input;
pub use pell_contracts::definitions::REFRESH as REFRESH_FILES;
pub use pell_contracts::files::{CollapseSummary, Refusal};

/// Keep this private to the window. A different host cannot issue calls for it.
#[derive(Default)]
pub struct CollapseHost {
    lease: ViewLease,
}

/// Move this into the mounted occurrence. Never reconstruct it at release.
#[must_use]
pub struct CollapseAll(Ticket, Target);

#[must_use]
pub struct Refresh(Ticket, Target);

pub struct FolderOptions {
    pub refresh: Refresh,
    pub collapse: CollapseAll,
}

#[derive(Clone)]
struct Target {
    visit: u32,
    listing: Weak<()>,
    mount: u64,
}

impl Target {
    fn check(self, visit: Option<u32>, listing: Weak<()>, mount: u64) -> Result<(), Refusal> {
        if visit != Some(self.visit)
            || mount != self.mount
            || !listing.ptr_eq(&self.listing)
            || listing.upgrade().is_none()
        {
            return Err(Refusal::Stale);
        }
        Ok(())
    }
}

impl CollapseHost {
    pub fn bind(&mut self, visit: u32, listing: Weak<()>, mount: u64) -> CollapseAll {
        CollapseAll(
            self.lease.issue(COLLAPSE_ALL),
            Target {
                visit,
                listing,
                mount,
            },
        )
    }

    /// The two siblings share one lifetime. The first release retires both.
    pub fn bind_options(&mut self, visit: u32, listing: Weak<()>, mount: u64) -> FolderOptions {
        let target = Target {
            visit,
            listing,
            mount,
        };
        let (refresh, collapse) = self.lease.pair(REFRESH, COLLAPSE_ALL);
        FolderOptions {
            refresh: Refresh(refresh, target.clone()),
            collapse: CollapseAll(collapse, target),
        }
    }

    pub fn admit_refresh(
        &mut self,
        call: Refresh,
        visit: Option<u32>,
        listing: Weak<()>,
        mount: u64,
        input: Input,
    ) -> Result<(), Refusal> {
        self.lease
            .consume(call.0, REFRESH, &[Access::Open, Access::View], input)?;
        call.1.check(visit, listing, mount)
    }

    pub fn revoke(&mut self) {
        self.lease = ViewLease::default();
    }

    /// Sample live state under the same exclusive borrow used for apply.
    /// Refusals must leave pending Show and Move work alone.
    pub fn admit(
        &mut self,
        call: CollapseAll,
        visit: Option<u32>,
        listing: Weak<()>,
        mount: u64,
        input: Input,
    ) -> Result<(), Refusal> {
        self.lease
            .consume(call.0, COLLAPSE_ALL, &[Access::View], input)?;
        call.1.check(visit, listing, mount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn only_one_sibling_can_act_regardless_of_release_order() {
        let mut host = CollapseHost::default();
        let owner = Arc::new(());
        let listing = || Arc::downgrade(&owner);
        let first = host.bind_options(1, listing(), 2);
        assert_eq!(
            host.admit_refresh(first.refresh, Some(1), listing(), 2, Input::Ready),
            Ok(())
        );
        assert_eq!(
            host.admit(first.collapse, Some(1), listing(), 2, Input::Ready),
            Err(Refusal::Denied)
        );
        let next = host.bind_options(1, listing(), 3);
        assert_eq!(
            host.admit(next.collapse, Some(1), listing(), 3, Input::Ready),
            Ok(())
        );
        assert_eq!(
            host.admit_refresh(next.refresh, Some(1), listing(), 3, Input::Ready),
            Err(Refusal::Denied)
        );
    }

    #[test]
    fn authority_precedes_input_and_target_checks_without_displacing_a_live_call() {
        let mut host = CollapseHost::default();
        let mut other = CollapseHost::default();
        let owner = Arc::new(());
        let listing = || Arc::downgrade(&owner);
        let foreign = other.bind(1, listing(), 2);
        let revoked = host.bind(1, listing(), 2);
        host.revoke();
        assert_eq!(
            host.admit(revoked, Some(1), listing(), 2, Input::Ready),
            Err(Refusal::Denied)
        );
        let replaced = host.bind(1, listing(), 2);
        let current = host.bind(1, listing(), 2);
        for invalid in [foreign, replaced] {
            assert_eq!(
                host.admit(invalid, None, Weak::new(), 3, Input::Unknown),
                Err(Refusal::Denied)
            );
        }
        assert_eq!(
            host.admit(current, Some(1), listing(), 2, Input::Ready),
            Ok(())
        );
    }

    #[test]
    fn visit_listing_mount_and_input_are_checked_again_at_invocation() {
        let mut host = CollapseHost::default();
        let owner = Arc::new(());
        let fresh = Arc::new(());
        let listing = || Arc::downgrade(&owner);
        for (visit, generation, mount) in [
            (None, listing(), 2),
            (Some(3), listing(), 2),
            (Some(1), Arc::downgrade(&fresh), 2),
            (Some(1), listing(), 3),
        ] {
            let call = host.bind(1, listing(), 2);
            assert_eq!(
                host.admit(call, visit, generation, mount, Input::Ready),
                Err(Refusal::Stale)
            );
        }
        for input in [Input::Held, Input::Unknown] {
            let call = host.bind(1, listing(), 2);
            assert_eq!(
                host.admit(call, Some(1), listing(), 2, input),
                Err(Refusal::Busy)
            );
        }
        let retired = listing();
        let call = host.bind(1, listing(), 2);
        drop(owner);
        assert_eq!(
            host.admit(call, Some(1), retired, 2, Input::Ready),
            Err(Refusal::Stale)
        );
    }
}
