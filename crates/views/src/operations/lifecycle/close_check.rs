//! Close reads share a process limit and one deadline per attempt. Results remain
//! private until the entire attempt can be captured in one window update.
use super::next_generation;
use crate::{
    operations::{OpenId, worker_step},
    presentation::files::{CloseBinding, DiskVersion, Files, Standing},
    window::{Screen, WindowSessions},
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

const READER_LIMIT: usize = 4;
pub(super) const CHECK_BUDGET: Duration = Duration::from_secs(2);
static READERS: AtomicUsize = AtomicUsize::new(0);

struct Slot;

impl Slot {
    fn take() -> Option<Self> {
        READERS
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < READER_LIMIT).then_some(n + 1)
            })
            .ok()
            .map(|_| Self)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        READERS.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CloseScope {
    Tab,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseRefusal {
    Opening,
    Saving,
    Composing(OpenId),
    Question(OpenId),
    Changed,
}

/// Schedule a timer for this deadline even if the worker never replies.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CloseCheck {
    id: u64,
    deadline: Instant,
}

impl CloseCheck {
    pub(crate) fn attempt(self) -> u64 {
        self.id
    }

    pub fn deadline(self) -> Instant {
        self.deadline
    }
}

#[must_use]
pub enum ClosePoll {
    Work(CloseWork),
    Wait,
    /// The questions and final validation are already captured.
    Ready,
    Stale,
}

#[must_use]
pub struct CloseWork {
    check: CloseCheck,
    owner: OpenId,
    path: PathBuf,
    held: DiskVersion,
    // The worker alone owns this slot, including after Cancel or timeout.
    _slot: Slot,
}

#[must_use]
pub struct CloseReply {
    check: CloseCheck,
    owner: OpenId,
    standing: Standing,
}

impl CloseWork {
    pub fn execute(self, files: Files) -> CloseReply {
        CloseReply {
            check: self.check,
            owner: self.owner,
            standing: worker_step(|| files.checked.recheck(&self.path, &self.held))
                .unwrap_or(Standing::Unknown),
        }
    }
}

struct Tab {
    owner: OpenId,
    binding: Option<CloseBinding>,
    // Unfinished reads, including those still in the queue, fail closed.
    result: Option<Standing>,
}

pub(crate) struct Checking {
    check: CloseCheck,
    scope: CloseScope,
    origin: Option<OpenId>,
    tabs: Vec<Tab>,
    next: usize,
    running: Vec<usize>,
    announced: bool,
}

impl Checking {
    fn matches(&self, window: &WindowSessions) -> bool {
        self.origin == window.active_id()
            && window.can_check(self.scope).is_ok()
            && self.tabs.len() == window.count()
            && self
                .tabs
                .iter()
                .zip(window.items())
                .all(|(tab, (id, screen))| {
                    id == tab.owner
                        && match (&tab.binding, screen) {
                            (Some(binding), Screen::Example(p)) => binding.matches(p, id),
                            (None, _) => true,
                            _ => false,
                        }
                })
    }
}

impl WindowSessions {
    fn can_check(&self, scope: CloseScope) -> Result<(), CloseRefusal> {
        if self.is_terminal() {
            return Err(CloseRefusal::Changed);
        }
        if self.writer().is_some() {
            return Err(CloseRefusal::Saving);
        }
        if scope == CloseScope::Tab && self.opening() {
            return Err(CloseRefusal::Opening);
        }
        if self.workspace.is_closing()
            || match scope {
                CloseScope::Window => self.pending_review().is_some(),
                CloseScope::Tab => self.active_id().is_none_or(|id| self.holds_review(id)),
            }
        {
            return Err(CloseRefusal::Changed);
        }
        Ok(())
    }

    /// Call after the host's close gates. Cancel on host-only activity,
    /// such as opening a picker before a job reaches the window.
    /// Schedule the deadline timer immediately, then poll for work.
    pub fn begin_close_check(
        &mut self,
        scope: CloseScope,
        now: Instant,
    ) -> Result<CloseCheck, CloseRefusal> {
        if self.checking.is_some() {
            return Err(CloseRefusal::Changed);
        }
        self.can_check(scope)?;
        self.cancel_table_move();
        let origin = self.active_id();
        let check = CloseCheck {
            id: next_generation(),
            deadline: now + CHECK_BUDGET,
        };
        let mut tabs = Vec::with_capacity(self.count());
        for (owner, screen) in self.workspace.items() {
            let mut binding = None;
            let mut result = None;
            if (scope == CloseScope::Window || Some(owner) == origin)
                && let Screen::Example(p) = screen
                && p.is_editable()
            {
                binding = Some(p.close_binding(owner)?);
                if !p.needs_confirmation() && p.destination().is_some() {
                    result = Some(Standing::Unknown);
                }
            }
            tabs.push(Tab {
                owner,
                binding,
                result,
            });
        }
        // Retire generations once at admission. Only system paths survive cancellation.
        if scope == CloseScope::Window {
            self.workspace.abandon_opens_for_window_close();
            self.retire_queued_listed_reads();
            self.retire_system_reads();
        }
        self.window_returned();
        for tab in &tabs {
            if tab.result.is_some() {
                self.rechecks.retire(tab.owner);
            }
        }
        self.checking = Some(Checking {
            check,
            scope,
            origin,
            tabs,
            next: 0,
            running: Vec::new(),
            announced: false,
        });
        self.close_notice = None;
        self.start_checkpoints(
            check,
            if scope == CloseScope::Tab {
                origin
            } else {
                None
            },
        );
        Ok(check)
    }

    // An old timer or foreign reply must not retire a newer attempt.
    fn live_check(&mut self, check: CloseCheck) -> bool {
        let Some(attempt) = &self.checking else {
            return false;
        };
        if attempt.check != check {
            return false;
        }
        if !attempt.matches(self) {
            self.cancel_close_check();
            return false;
        }
        true
    }

    /// Return the current notice and whether to announce it this time.
    pub fn close_wait_notice(
        &mut self,
        check: CloseCheck,
        now: Instant,
    ) -> Option<(&'static str, bool)> {
        let attempt = self.checking.as_mut().filter(|a| a.check == check)?;
        if now < check.deadline - CHECK_BUDGET + Duration::from_millis(150) || now >= check.deadline
        {
            return None;
        }
        let reading = !attempt.running.is_empty()
            || attempt.tabs[attempt.next..]
                .iter()
                .any(|t| t.result.is_some());
        let label = if reading {
            crate::en::file::CHECKING_FILES
        } else {
            crate::en::file::SAVING_RECOVERY
        };
        Some((label, !std::mem::replace(&mut attempt.announced, true)))
    }

    /// Keep polling while work is available. On Wait, resume after a reply
    /// or on the independent deadline timer. Ready and Stale end polling.
    pub fn poll_close_check(&mut self, check: CloseCheck, now: Instant) -> ClosePoll {
        if !self.live_check(check) {
            return ClosePoll::Stale;
        }
        let securing = self.poll_checkpoints(now >= check.deadline);
        let attempt = self.checking.as_mut().expect("live check");
        if now < check.deadline {
            while let Some(tab) = attempt.tabs.get(attempt.next) {
                if tab.result.is_some()
                    && let Some((path, held)) = tab.binding.as_ref().and_then(CloseBinding::held)
                {
                    let Some(slot) = Slot::take() else { break };
                    attempt.running.push(attempt.next);
                    attempt.next += 1;
                    return ClosePoll::Work(CloseWork {
                        check,
                        owner: tab.owner,
                        path: path.to_owned(),
                        held: held.clone(),
                        _slot: slot,
                    });
                }
                attempt.next += 1;
            }
            if securing || !attempt.running.is_empty() {
                return ClosePoll::Wait;
            }
        }
        let attempt = self.checking.take().expect("validated attempt");
        // Save As can rebind a note and clear its warnings. Keep this
        // attempt's original findings independently of the current path.
        self.withhold_copies(attempt.tabs.iter().filter_map(|tab| {
            matches!(
                tab.result,
                Some(Standing::Missing | Standing::Changed | Standing::Unknown)
            )
            .then_some(tab.owner)
        }));
        for (tab, (_, screen)) in attempt.tabs.into_iter().zip(self.workspace.iter_mut()) {
            if let (Some(result), Screen::Example(p)) = (tab.result, screen) {
                p.apply_close_check(result);
            }
        }
        match attempt.scope {
            CloseScope::Window => self.begin_window_close(),
            CloseScope::Tab => self.begin_tab_close(),
        }
        ClosePoll::Ready
    }

    /// A reply only fills its own slot. Poll again to advance or time out.
    pub fn deliver_close_check(&mut self, reply: CloseReply, now: Instant) -> bool {
        if !self.live_check(reply.check) || now >= reply.check.deadline {
            return false;
        }
        let attempt = self.checking.as_mut().expect("live attempt");
        let Some(slot) = attempt
            .running
            .iter()
            .position(|&i| attempt.tabs[i].owner == reply.owner)
        else {
            return false;
        };
        let index = attempt.running.swap_remove(slot);
        attempt.tabs[index].result = Some(reply.standing);
        true
    }
}

#[cfg(test)]
fn table_files() -> Files {
    use crate::{
        presentation::{Inspection, files::CheckedFiles},
        surface::Builtin,
    };
    use pell_actions::files::{Fixture, Script};
    use pell_format_core::Format;
    use pell_format_tabular::Delimited;
    const CSV: &str = "name,size\na,1\nb,2\n";
    Files {
        formats: &[Builtin::Delimited(&Delimited {
            format: Format {
                id: "csv",
                extensions: &["csv"],
            },
            delimiter: b',',
            quote: Some(b'"'),
            alternates: b";",
        })],
        inspect: |_| {
            Inspection::scripted(Script::new(CSV.len() as u64, |_, _| {
                Ok(CSV.as_bytes().to_vec())
            }))
        },
        checked: CheckedFiles::Fixture(Fixture {
            probe: |_| Ok(DiskVersion::fixture(CSV, 1)),
            same_destination: |_, _| unreachable!(),
            same_object: |_, _| unreachable!(),
            create: |_, _| unreachable!(),
            replace: |_, _, _| unreachable!(),
        }),
    }
}

#[test]
fn duplicate_close_reply_cannot_replace_the_first_result() {
    let files = table_files();
    let mut w = WindowSessions::new(files.open("note.csv".into()).expect("table").into());
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let ClosePoll::Work(read) = w.poll_close_check(check, now) else {
        panic!("read")
    };
    let reply = read.execute(files);
    let duplicate = CloseReply {
        check,
        owner: reply.owner,
        standing: Standing::Missing,
    };
    assert!(w.deliver_close_check(reply, now));
    assert!(!w.deliver_close_check(duplicate, now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Ready));
    assert_eq!(w.finish_close(), crate::CloseStep::Window);
}

#[test]
fn pending_table_input_retires_close_before_any_bytes_change() {
    use crate::presentation::{TableEdit, files::CheckedFiles};
    let mut files = table_files();
    let mut w = WindowSessions::new(files.open("note.csv".into()).expect("table").into());
    let mut grid = w.active_table_mut().expect("grid");
    grid.set_selected(Some((1, 0)));
    let key = grid.surface_key();
    let now = Instant::now();
    let check = w.begin_close_check(CloseScope::Window, now).expect("close");
    let ClosePoll::Work(read) = w.poll_close_check(check, now) else {
        panic!("read")
    };
    let CheckedFiles::Fixture(ref mut fixture) = files.checked else {
        unreachable!()
    };
    fixture.probe = |_| Err(std::io::ErrorKind::NotFound.into());
    let late = read.execute(files);
    let _edit = w
        .start_table_edit(key, TableEdit::Replace("edited".into()))
        .expect("edit");
    assert!(!w.deliver_close_check(late, now));
    assert!(matches!(w.poll_close_check(check, now), ClosePoll::Stale));
    assert!(!w.active().expect("unchanged").needs_confirmation());
}
