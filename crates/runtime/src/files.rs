//! Each window owns one Files menu lease. Only folder operations need a visit.
use crate::gate::{Ticket, ViewLease};
use pell_contracts::{Access, COLLAPSE_ALL, REFRESH, Visit, Window};
use std::sync::Weak;

pub use crate::gate::Input;
pub use pell_contracts::definitions::REFRESH as REFRESH_FILES;
pub use pell_contracts::files::{CollapseSummary, Refusal, SidebarAction, SidebarMode};

/// Keep this private to the window. A different host cannot issue calls for it.
#[derive(Default)]
pub struct MenuHost {
    lease: ViewLease,
}

pub use MenuHost as CollapseHost;

/// A change in the available actions retires an old press. A width change
/// while Full leaves Restore available and does not freeze its destination.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SortTarget {
    pub mount: u64,
    pub mode: SidebarMode,
    pub picked: bool,
}

#[must_use]
pub struct ResizeSidebar(Ticket<Window>, SortTarget);

pub struct SortBindings {
    pub resize: ResizeSidebar,
    pub options: Option<FolderOptions>,
}

/// Move this into the mounted occurrence. Never reconstruct it at release.
#[must_use]
pub struct CollapseAll(Ticket<Visit>, Target);

#[must_use]
pub struct Refresh(Ticket<Visit>, Target);

pub struct FolderOptions {
    pub refresh: Refresh,
    pub collapse: CollapseAll,
}

impl FolderOptions {
    fn new(refresh: Ticket<Visit>, target: Target) -> Self {
        let collapse = refresh.sibling(COLLAPSE_ALL);
        Self {
            refresh: Refresh(refresh, target.clone()),
            collapse: CollapseAll(collapse, target),
        }
    }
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

impl MenuHost {
    /// Capture the whole Sort menu once, even when no folder is open.
    pub fn bind_sort(
        &mut self,
        target: SortTarget,
        folder: Option<(u32, Weak<()>)>,
    ) -> Option<SortBindings> {
        self.revoke();
        if target.picked != folder.is_some() {
            return None;
        }
        let ticket = self.lease.issue(target.mode.size_action()?.command());
        let options = folder.map(|(visit, listing)| {
            FolderOptions::new(
                ticket.sibling(REFRESH),
                Target {
                    visit,
                    listing,
                    mount: target.mount,
                },
            )
        });
        Some(SortBindings {
            resize: ResizeSidebar(ticket, target),
            options,
        })
    }

    /// Admit the explicit action before dismissal. The window applies it once
    /// after restoring focus, using its current fit and remembered dock width.
    pub fn admit_resize(
        &mut self,
        call: ResizeSidebar,
        action: SidebarAction,
        live: SortTarget,
        input: Input,
    ) -> Result<SidebarAction, Refusal> {
        self.lease
            .consume(call.0, action.command(), &[Access::View], input)?;
        if call.1 != live {
            return Err(Refusal::Stale);
        }
        Ok(action)
    }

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
        FolderOptions::new(self.lease.issue(REFRESH), target)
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

    const DOCK: SortTarget = SortTarget {
        mount: 1,
        mode: SidebarMode::Dock,
        picked: false,
    };

    #[test]
    fn sort_size_is_bound_to_the_window_without_a_folder() {
        let mut host = MenuHost::default();
        for (mode, action) in [
            (SidebarMode::Dock, SidebarAction::Full),
            (SidebarMode::Sheet, SidebarAction::Full),
            (SidebarMode::Full, SidebarAction::Restore),
        ] {
            let target = SortTarget { mode, ..DOCK };
            let sort = host.bind_sort(target, None).expect("visible sidebar");
            assert!(sort.options.is_none());
            assert_eq!(
                host.admit_resize(sort.resize, action, target, Input::Ready),
                Ok(action)
            );
        }
        let hidden = SortTarget {
            mode: SidebarMode::Hidden,
            ..DOCK
        };
        assert!(host.bind_sort(hidden, None).is_none());
    }

    #[test]
    fn sort_rechecks_authority_before_holds_and_live_membership() {
        let mut host = MenuHost::default();
        let bind = |host: &mut MenuHost| host.bind_sort(DOCK, None).expect("dock").resize;
        let foreign = bind(&mut MenuHost::default());
        let replaced = bind(&mut host);
        let live = bind(&mut host);
        let moved = SortTarget { mount: 2, ..DOCK };
        let full = SidebarAction::Full;
        for old in [foreign, replaced] {
            assert_eq!(
                host.admit_resize(old, full, moved, Input::Held),
                Err(Refusal::Denied)
            );
        }
        assert_eq!(host.admit_resize(live, full, DOCK, Input::Ready), Ok(full));
        for input in [Input::Held, Input::Unknown] {
            let held = bind(&mut host);
            assert_eq!(
                host.admit_resize(held, full, moved, input),
                Err(Refusal::Busy)
            );
        }
        for live in [
            moved,
            SortTarget {
                picked: true,
                ..DOCK
            },
            SortTarget {
                mode: SidebarMode::Sheet,
                ..DOCK
            },
            SortTarget {
                mode: SidebarMode::Hidden,
                ..DOCK
            },
            SortTarget {
                mode: SidebarMode::Full,
                ..DOCK
            },
        ] {
            let stale = bind(&mut host);
            assert_eq!(
                host.admit_resize(stale, full, live, Input::Ready),
                Err(Refusal::Stale)
            );
        }
    }

    #[test]
    fn sort_releases_retire_window_and_visit_siblings_together() {
        let mut host = MenuHost::default();
        let owner = Arc::new(());
        let listing = || Arc::downgrade(&owner);
        let target = SortTarget {
            picked: true,
            ..DOCK
        };
        let bind = |host: &mut MenuHost| {
            let sort = host
                .bind_sort(target, Some((3, listing())))
                .expect("picked");
            (sort.resize, sort.options.expect("options"))
        };
        let full = SidebarAction::Full;
        for (action, result) in [
            (full, Ok(full)),
            (SidebarAction::Restore, Err(Refusal::Denied)),
        ] {
            let (resize, options) = bind(&mut host);
            assert_eq!(
                host.admit_resize(resize, action, target, Input::Ready),
                result
            );
            assert_eq!(
                host.admit_refresh(options.refresh, Some(3), listing(), 1, Input::Ready),
                Err(Refusal::Denied)
            );
            assert_eq!(
                host.admit(options.collapse, Some(3), listing(), 1, Input::Ready),
                Err(Refusal::Denied)
            );
        }
        let (resize, options) = bind(&mut host);
        assert_eq!(
            host.admit(options.collapse, Some(3), listing(), 1, Input::Ready),
            Ok(())
        );
        assert_eq!(
            host.admit_resize(resize, full, target, Input::Ready),
            Err(Refusal::Denied)
        );
    }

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
