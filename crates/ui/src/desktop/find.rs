//! One window episode, independent of the native state parked with each tab.
use super::{Host, Screen, WindowSessions};
use gpui::{Context, prelude::*};
use pell_views::{
    presentation::{
        Direction, Rejection,
        find::{Capture, Find, FindReply, Mode, Step},
    },
    surface::{Display, SurfaceKey, table::IndexKey},
    window::find::{Delivery, Work},
};
use std::{
    rc::Rc,
    sync::{Arc, Weak},
};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    surface: SurfaceKey,
    index: Option<IndexKey>,
}

impl Target {
    fn active(sessions: &WindowSessions) -> Option<Self> {
        if sessions.is_terminal() {
            return None;
        }
        let open = sessions.active_id()?;
        let screen = sessions.active()?;
        let surface = match screen {
            Screen::Example(p) => p.surface_key(open)?,
            Screen::Inspection(i) => i.surface_key(open)?,
        };
        let index = match surface.display {
            Display::Table => Some(screen.table(open)?.index_key()),
            Display::Text => None,
            Display::Bytes => return None,
        };
        Some(Self { surface, index })
    }

    fn capture(self, sessions: &WindowSessions) -> Option<Capture> {
        if Self::active(sessions)? != self {
            return None;
        }
        let screen = sessions.active()?;
        match (self.surface.display, screen) {
            (Display::Text, Screen::Example(p)) => p.source_capture()?.find_capture().ok(),
            (Display::Table, _) => Some(screen.table(self.surface.open)?.find_capture()),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    episode: Option<Box<Episode>>,
    // Even dismissal cannot free the slot until the worker actually returns.
    running: Option<Weak<()>>,
    terminal: bool,
}

struct Episode {
    find: Find,
    scan: Option<Scan>,
}

struct Scan {
    target: Target,
    // Each submission, including every remount, replaces this generation.
    // Only the foreground owns it. Dropping the window also cancels the job.
    generation: Arc<()>,
    pending: Option<Work<()>>,
    reply: Option<Rc<FindReply>>,
}

struct Job {
    generation: Weak<()>,
    work: Work<()>,
}

impl Job {
    fn run(self) -> Option<Delivery<()>> {
        self.work
            .run(|| self.generation.strong_count() == 0)
            .ok()
            .flatten()
    }
}

impl State {
    pub(super) fn dismiss(&mut self) {
        self.episode = None;
    }

    pub(super) fn close_window(&mut self) {
        self.terminal = true;
        self.dismiss();
    }

    /// Invoke on every mount, even on return, and after a content or projection
    /// change. A rebuilding grid or marked source waits for the next ready event.
    pub(super) fn rescan(&mut self, sessions: &WindowSessions) {
        if self.terminal || sessions.is_terminal() || sessions.active_id().is_none() {
            self.dismiss();
            return;
        }
        self.interrupt();
        if let Some(episode) = self.episode.as_mut() {
            let _ = episode.request(sessions, Mode::Passive);
        }
    }

    /// Capture the origin and input here, even if an older job is still running.
    pub(super) fn submit(
        &mut self,
        sessions: &WindowSessions,
        query: &str,
    ) -> Result<(), Rejection> {
        if self.terminal || sessions.is_terminal() || sessions.active_id().is_none() {
            self.dismiss();
            return Err(Rejection::Stale);
        }
        let episode = match &mut self.episode {
            Some(episode) => {
                episode.find.set_query(query)?;
                episode
            }
            slot @ None => slot.insert(Box::new(Episode {
                find: Find::open(query)?,
                scan: None,
            })),
        };
        episode.request(sessions, Mode::Query)
    }

    pub(super) fn interrupt(&mut self) {
        if let Some(episode) = self.episode.as_mut() {
            episode.find.interrupt();
        }
    }

    fn begin(&mut self, sessions: &WindowSessions) -> Option<Job> {
        if self.running.is_some() {
            return None;
        }
        let scan = self.episode.as_mut()?.scan.as_mut()?;
        let work = scan.pending.take()?;
        scan.target.capture(sessions)?;
        let generation = Arc::downgrade(&scan.generation);
        self.running = Some(generation.clone());
        Some(Job { generation, work })
    }

    fn finish(
        &mut self,
        sessions: &WindowSessions,
        delivery: Option<Delivery<()>>,
    ) -> Option<&mut Episode> {
        // The worker may have finished just before cancellation. Only its
        // original scan can still own this generation, even after A → B → A.
        self.running.take()?.upgrade()?;
        let delivery = delivery?;
        let episode = self.episode.as_deref_mut()?;
        let scan = episode.scan.as_mut()?;
        if Target::active(sessions)? != scan.target {
            return None;
        }
        // Views checks the ticket, binding, index and unmarked live capture.
        let reply = sessions.deliver_find_scan(delivery, &episode.find).ok()?;
        scan.reply = Some(Rc::new(reply));
        Some(episode)
    }

    pub(super) fn current(&self, sessions: &WindowSessions) -> Option<(&Find, &Rc<FindReply>)> {
        let episode = self.episode.as_ref()?;
        let (reply, _) = episode.validated(sessions)?;
        Some((&episode.find, reply))
    }

    pub(super) fn manual(
        &mut self,
        sessions: &WindowSessions,
        direction: Direction,
    ) -> Option<Step> {
        // A step while scanning must also spend the pending automatic jump.
        let episode = self.episode.as_mut()?;
        let Some((reply, live)) = episode.validated(sessions) else {
            self.interrupt();
            return None;
        };
        let reply = Rc::clone(reply);
        reply.manual(&mut episode.find, &live, direction).ok()?
    }
}

impl Episode {
    fn request(&mut self, sessions: &WindowSessions, mode: Mode) -> Result<(), Rejection> {
        self.scan = None;
        if self.find.query().is_empty() {
            return Ok(());
        }
        let target = Target::active(sessions).ok_or(Rejection::Unavailable)?;
        let surface = target.surface;
        let work = sessions.find_scan(surface.open, surface.content, &mut self.find, mode)?;
        self.scan = Some(Scan {
            target,
            generation: Arc::new(()),
            pending: Some(work),
            reply: None,
        });
        Ok(())
    }

    fn validated(&self, sessions: &WindowSessions) -> Option<(&Rc<FindReply>, Capture)> {
        let scan = self.scan.as_ref()?;
        let reply = scan.reply.as_ref()?;
        let live = scan.target.capture(sessions)?;
        reply.matches(&self.find, &live).then_some((reply, live))
    }

    /// Only the synchronous delivery handler may attempt this, after checking
    /// native blockers and unfinished input. Never queue a jump for later.
    fn automatic(&mut self, sessions: &WindowSessions) -> Option<Step> {
        let (reply, live) = self.validated(sessions)?;
        let reply = Rc::clone(reply);
        reply.automatic(&mut self.find, &live).ok()?
    }
}

impl Host {
    pub(super) fn drive_find(&mut self, cx: &mut Context<Self>) {
        let Some(job) = self.tabs.find.begin(&self.sessions) else {
            return;
        };
        let pending = cx.background_spawn(async move { job.run() });
        cx.spawn(async move |host, cx| {
            let delivery = pending.await;
            let _ = host.update(cx, |host, cx| {
                if host.tabs.find.finish(&host.sessions, delivery).is_some() {
                    cx.notify();
                }
                host.drive_find(cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::{
        CloseStep,
        operations::CloseScope,
        presentation::{Presenter, find::Hit, gallery_table::small_session},
    };

    fn note() -> Screen {
        let mut p = Presenter::untitled();
        p.replace_source(&p.source_capture().expect("source"), "ab ab")
            .expect("insert");
        Screen::Example(p)
    }

    fn start(state: &mut State, sessions: &WindowSessions, query: &str) -> Job {
        state.submit(sessions, query).expect("query");
        state.begin(sessions).expect("worker")
    }

    #[test]
    fn only_latest_submission_can_publish_or_spend_the_guard() {
        let sessions = WindowSessions::new(note());
        let mut state = State::default();
        let late = start(&mut state, &sessions, "ab").run().expect("scan");
        for query in ["a", "missing", "ab"] {
            state.submit(&sessions, query).expect("replacement");
            assert!(state.begin(&sessions).is_none());
        }
        assert!(state.finish(&sessions, Some(late)).is_none());
        assert!(state.current(&sessions).is_none());
        let latest = state.begin(&sessions).expect("latest").run();
        let episode = state.finish(&sessions, latest).expect("accepted");
        assert_eq!(
            episode.automatic(&sessions).expect("jump").hit,
            Hit::Text(0..2)
        );
        assert!(episode.automatic(&sessions).is_none());
        assert!(state.begin(&sessions).is_none());
        assert_eq!(state.current(&sessions).expect("ready").0.query(), "ab");
    }

    #[test]
    fn dismissal_cancels_but_reopening_waits_for_the_actual_worker() {
        let sessions = WindowSessions::new(note());
        let mut state = State::default();
        state.rescan(&sessions);
        assert!(state.episode.is_none());
        let old = start(&mut state, &sessions, "a");
        state.submit(&sessions, "b").expect("pending");
        state.dismiss();
        assert_eq!(old.generation.strong_count(), 0);
        state.submit(&sessions, "a").expect("reopen");
        assert!(state.begin(&sessions).is_none());
        assert!(old.run().is_none());
        assert!(state.finish(&sessions, None).is_none());
        let running = state.begin(&sessions).expect("reopened");
        state.submit(&sessions, "").expect("clear");
        assert!(running.run().is_none());
        assert!(state.finish(&sessions, None).is_none());
        assert!(state.begin(&sessions).is_none());
        assert!(state.current(&sessions).is_none());
    }

    #[test]
    fn returning_to_the_same_mount_requires_a_fresh_passive_scan() {
        let mut sessions = WindowSessions::new(note());
        let a = sessions.active_id().expect("first");
        let b = sessions.add_background(note());
        let mut state = State::default();
        let old = start(&mut state, &sessions, "ab").run();
        for id in [b, a] {
            assert!(sessions.activate(id));
            state.rescan(&sessions);
            assert!(state.begin(&sessions).is_none());
        }
        assert!(state.finish(&sessions, old).is_none());
        let fresh = state.begin(&sessions).expect("return").run();
        let episode = state.finish(&sessions, fresh).expect("passive");
        assert!(episode.automatic(&sessions).is_none());
        assert_eq!(
            state
                .manual(&sessions, Direction::Previous)
                .expect("step")
                .hit,
            Hit::Text(3..5)
        );
    }

    #[test]
    fn pending_query_samples_selection_before_the_worker_slot_opens() {
        let mut sessions = WindowSessions::new(note());
        let mut state = State::default();
        let old = start(&mut state, &sessions, "a");
        state.submit(&sessions, "ab").expect("pending");
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            panic!("editor")
        };
        p.select_source_utf16(&p.source_capture().expect("source"), 2..2)
            .expect("move caret");
        assert!(state.finish(&sessions, old.run()).is_none());
        let latest = state.begin(&sessions).expect("latest").run();
        let episode = state.finish(&sessions, latest).expect("hits");
        assert!(episode.automatic(&sessions).is_none());
        assert_eq!(
            state.manual(&sessions, Direction::Next).expect("step").hit,
            Hit::Text(3..5)
        );
    }

    #[test]
    fn manual_input_spends_a_pending_jump_and_edits_retire_hits() {
        let mut sessions = WindowSessions::new(note());
        let mut state = State::default();
        let job = start(&mut state, &sessions, "a");
        assert!(state.manual(&sessions, Direction::Next).is_none());
        let episode = state.finish(&sessions, job.run()).expect("accepted");
        assert!(episode.automatic(&sessions).is_none());
        assert!(state.current(&sessions).is_some());
        let Some(Screen::Example(p)) = sessions.active_mut() else {
            panic!("editor")
        };
        p.replace_source(&p.source_capture().expect("source"), "a")
            .expect("edit");
        assert!(state.current(&sessions).is_none());
        state.rescan(&sessions);
        let fresh = state.begin(&sessions).expect("edited input").run();
        let episode = state.finish(&sessions, fresh).expect("updated");
        assert!(episode.automatic(&sessions).is_none());
    }

    #[test]
    fn replacement_and_changed_projection_hide_completed_hits() {
        let mut sessions = WindowSessions::new(note());
        let mut state = State::default();
        let complete = start(&mut state, &sessions, "a").run();
        assert!(state.finish(&sessions, complete).is_some());
        sessions.replace_active(note());
        assert!(state.current(&sessions).is_none());
        assert!(state.manual(&sessions, Direction::Next).is_none());

        let mut table = small_session();
        let late = start(&mut state, &table, "a").run();
        table.active_table_mut().expect("grid").set_compact(true);
        assert!(state.finish(&table, late).is_none());
        state.rescan(&table);
        let fresh = state.begin(&table).expect("new projection").run();
        assert!(state.finish(&table, fresh).is_some());
        table.active_table_mut().expect("grid").set_compact(false);
        assert!(state.current(&table).is_none());
    }

    #[test]
    fn last_tab_and_window_commit_both_retire_pending_and_in_flight_work() {
        for scope in [CloseScope::Tab, CloseScope::Window] {
            let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
            let mut state = State::default();
            let late = start(&mut state, &sessions, "a").run();
            state.submit(&sessions, "b").expect("pending");
            crate::close::checked_close(&mut sessions, scope);
            match sessions.finish_close() {
                CloseStep::Window => state.close_window(),
                CloseStep::Removed(_) => state.rescan(&sessions),
                _ => panic!("expected committed close"),
            }
            assert!(state.episode.is_none());
            assert!(state.finish(&sessions, late).is_none());
            assert!(state.begin(&sessions).is_none());
            assert!(state.submit(&sessions, "c").is_err());
        }
    }
}
