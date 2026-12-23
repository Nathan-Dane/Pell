//! Heading scans for the active document. A window runs one at a time, only on
//! request. [Located] is the result any heading navigation should share.
use super::Screen;
use pell_views::{
    operations::OpenId,
    presentation::{
        Rejection,
        desktop::{Heading, Outline, OutlineLimits, OutlineSnapshot},
    },
    window::WindowSessions,
};
use std::sync::{Arc, Weak};

pub(super) const LIMITS: OutlineLimits = OutlineLimits {
    max_headings: 1000,
    max_label_bytes: 256,
};

/// The headings of one open document at one revision.
pub(super) struct Located {
    owner: OpenId,
    outline: Outline,
}

impl Located {
    fn current(&self, sessions: &WindowSessions) -> bool {
        sessions.active_id() == Some(self.owner)
            && matches!(sessions.active(), Some(Screen::Example(presenter))
                if presenter.source_capture().is_some_and(|source| self.outline.matches(&source)))
    }

    pub(super) fn headings(&self) -> &[Heading] {
        self.outline.headings()
    }

    pub(super) fn omitted(&self) -> bool {
        self.outline.omitted_headings()
    }

    /// Move the caret to a heading. Another tab, view or revision refuses.
    pub(super) fn jump(&self, row: usize, sessions: &mut WindowSessions) -> Result<(), Rejection> {
        if sessions.active_id() != Some(self.owner) {
            return Err(Rejection::Stale);
        }
        let Some(Screen::Example(presenter)) = sessions.active_mut() else {
            return Err(Rejection::Stale);
        };
        let source = presenter.source_capture().ok_or(Rejection::Stale)?;
        self.outline.jump(row, presenter, &source)
    }
}

/// Why there is nothing to scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Gap {
    /// The visible view has no source text.
    NoSource,
    /// The text could not be retained or read now.
    Busy,
}

/// Retain the active document's committed text without copying it.
pub(super) fn capture(sessions: &WindowSessions) -> Result<(OpenId, OutlineSnapshot), Gap> {
    let (Some(owner), Some(Screen::Example(presenter))) = (sessions.active_id(), sessions.active())
    else {
        return Err(Gap::NoSource);
    };
    match presenter.outline_snapshot() {
        Ok(snapshot) => Ok((owner, snapshot)),
        Err(Rejection::Stale) => Err(Gap::NoSource),
        Err(_) => Err(Gap::Busy),
    }
}

/// One request from one menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Request {
    generation: u64,
    menu: u64,
}

/// A scan in the background and the document it reads.
#[derive(Clone, Copy)]
pub(super) struct Job {
    request: Request,
    owner: OpenId,
}

/// Held by the worker. It also ends when the window closes.
pub(super) struct Cancel(Weak<()>);

impl Cancel {
    pub(super) fn cancelled(&self) -> bool {
        self.0.strong_count() == 0
    }
}

/// A cancelled scan keeps its place until it returns, so scans never overlap.
/// Requests made meanwhile leave only the latest one waiting.
#[derive(Default)]
pub(super) struct Scans {
    generation: u64,
    wanted: Option<Request>,
    running: bool,
    /// Dropping this tells the worker to stop.
    live: Option<Arc<()>>,
}

impl Scans {
    pub(super) fn request(&mut self, menu: u64) {
        self.cancel();
        self.generation += 1;
        self.wanted = Some(Request {
            generation: self.generation,
            menu,
        });
    }

    pub(super) fn cancel(&mut self) {
        self.wanted = None;
        self.live = None;
    }

    /// Whether a request can start now. Capture the text only after this.
    pub(super) fn ready(&self) -> bool {
        self.wanted.is_some() && !self.running
    }

    pub(super) fn begin(&mut self, owner: OpenId) -> Option<(Job, Cancel)> {
        if self.running {
            return None;
        }
        let request = self.wanted?;
        let live = Arc::new(());
        let cancel = Cancel(Arc::downgrade(&live));
        self.live = Some(live);
        self.running = true;
        Some((Job { request, owner }, cancel))
    }

    /// Accept a reply only for the latest request, the menu that made it and
    /// the text still showing. None leaves an open menu to ask again.
    pub(super) fn deliver(
        &mut self,
        job: Job,
        reply: Result<Option<Outline>, Rejection>,
        menu: u64,
        sessions: &WindowSessions,
    ) -> Option<Result<Located, Gap>> {
        self.running = false;
        if self.wanted != Some(job.request) || job.request.menu != menu {
            return None;
        }
        self.cancel();
        match reply {
            Ok(outline) => {
                let found = Located {
                    owner: job.owner,
                    outline: outline?,
                };
                found.current(sessions).then_some(Ok(found))
            }
            Err(_) => Some(Err(Gap::Busy)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_views::presentation::{Inspection, Presenter, SourceCommand};

    const TEXT: &str = "intro\n# One\n## Two\n";

    fn edit(sessions: &mut WindowSessions, text: &str) {
        let Some(Screen::Example(presenter)) = sessions.active_mut() else {
            panic!("editor")
        };
        let source = presenter.source_capture().expect("source");
        presenter.replace_source(&source, text).expect("edit");
    }

    fn caret(sessions: &WindowSessions) -> std::ops::Range<usize> {
        let Some(Screen::Example(presenter)) = sessions.active() else {
            panic!("editor")
        };
        presenter.source_capture().expect("source").selected()
    }

    fn note() -> WindowSessions {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        edit(&mut sessions, TEXT);
        sessions
    }

    type Finished = (Job, Result<Option<Outline>, Rejection>);

    fn run(scans: &mut Scans, sessions: &WindowSessions) -> Finished {
        assert!(scans.ready());
        let (owner, snapshot) = capture(sessions).expect("snapshot");
        let (job, cancel) = scans.begin(owner).expect("job");
        (job, snapshot.scan(LIMITS, || cancel.cancelled()))
    }

    fn found(sessions: &WindowSessions) -> Located {
        let mut scans = Scans::default();
        scans.request(1);
        let (job, reply) = run(&mut scans, sessions);
        match scans.deliver(job, reply, 1, sessions) {
            Some(Ok(found)) => found,
            _ => panic!("current result"),
        }
    }

    #[test]
    fn repeated_requests_wait_for_one_cancelled_scan() {
        let sessions = note();
        let mut scans = Scans::default();
        scans.request(1);
        let (owner, snapshot) = capture(&sessions).expect("snapshot");
        let (job, cancel) = scans.begin(owner).expect("first job");
        assert!(!cancel.cancelled());
        for menu in 2..5 {
            scans.request(menu);
            assert!(cancel.cancelled());
            assert!(!scans.ready());
            assert!(scans.begin(owner).is_none());
        }
        let reply = snapshot.scan(LIMITS, || cancel.cancelled());
        assert!(matches!(reply, Ok(None)));
        assert!(scans.deliver(job, reply, 4, &sessions).is_none());
        // Only the last request is left.
        let (job, reply) = run(&mut scans, &sessions);
        let result = scans.deliver(job, reply, 4, &sessions);
        assert!(matches!(result, Some(Ok(found)) if found.headings().len() == 2));
        assert!(!scans.ready());
    }

    #[test]
    fn a_dismissed_or_closed_window_cancels_its_scan() {
        let sessions = note();
        let owner = sessions.active_id().expect("owner");
        let mut scans = Scans::default();
        scans.request(1);
        let (_, cancel) = scans.begin(owner).expect("job");
        scans.cancel();
        assert!(cancel.cancelled() && !scans.ready());

        let mut scans = Scans::default();
        scans.request(1);
        let (_, cancel) = scans.begin(owner).expect("job");
        drop(scans);
        assert!(cancel.cancelled());
    }

    #[test]
    fn a_finished_scan_needs_its_own_request_menu_text_and_tab() {
        // The scan finished before anything changed, so only delivery can refuse.
        let refused = |menu, change: fn(&mut Scans, &mut WindowSessions)| {
            let mut sessions = note();
            let mut scans = Scans::default();
            scans.request(1);
            let (job, reply) = run(&mut scans, &sessions);
            assert!(matches!(reply, Ok(Some(_))));
            change(&mut scans, &mut sessions);
            scans.deliver(job, reply, menu, &sessions).is_none()
        };
        assert!(!refused(1, |_, _| {}));
        assert!(refused(2, |_, _| {}));
        assert!(refused(1, |scans, _| scans.cancel()));
        // The same menu asked again.
        assert!(refused(1, |scans, _| scans.request(1)));
        assert!(refused(1, |_, sessions| edit(sessions, "!")));
        assert!(refused(1, |_, sessions| {
            sessions.add(Screen::Example(Presenter::untitled()));
        }));
    }

    #[test]
    fn a_refused_reply_reports_busy_and_allows_another_request() {
        let sessions = note();
        let mut scans = Scans::default();
        scans.request(1);
        let (job, _) = run(&mut scans, &sessions);
        let result = scans.deliver(job, Err(Rejection::Busy), 1, &sessions);
        assert!(matches!(result, Some(Err(Gap::Busy))));
        scans.request(2);
        assert!(scans.ready());
    }

    #[test]
    fn a_jump_moves_only_the_caret_of_the_tab_it_was_listed_for() {
        let mut sessions = note();
        let first = sessions.active_id().expect("first tab");
        let result = found(&sessions);
        assert_eq!(result.headings()[1].depth, 2);
        result.jump(1, &mut sessions).expect("jump");
        let second_heading = TEXT.find("##").expect("heading");
        assert_eq!(caret(&sessions), second_heading..second_heading);

        // A second tab with the same text is still another document.
        sessions.add(Screen::Example(Presenter::untitled()));
        edit(&mut sessions, TEXT);
        let before = caret(&sessions);
        assert_eq!(result.jump(0, &mut sessions), Err(Rejection::Stale));
        assert_eq!(caret(&sessions), before);

        assert!(sessions.activate(first));
        result.jump(0, &mut sessions).expect("same revision");
        // One Undo still reverses the only edit, so jumps added no history.
        let Some(Screen::Example(presenter)) = sessions.active_mut() else {
            panic!("editor")
        };
        let source = presenter.source_capture().expect("source");
        presenter
            .source_command(&source, SourceCommand::Undo)
            .expect("undo");
        assert!(presenter.source_input().expect("source").text.is_empty());
        assert_eq!(result.jump(0, &mut sessions), Err(Rejection::Stale));
    }

    #[test]
    fn views_without_source_text_are_not_scanned() {
        let reader = Inspection::new(|_| unreachable!("capture reads nothing"));
        let sessions = WindowSessions::new(Screen::Inspection(reader));
        assert_eq!(capture(&sessions).err(), Some(Gap::NoSource));
        let mut presenter = Presenter::source_fixture();
        let note = presenter.present().view_destination().expect("note view");
        presenter.activate(note.activation.expect("switch"));
        let sessions = WindowSessions::new(Screen::Example(presenter));
        assert_eq!(capture(&sessions).err(), Some(Gap::NoSource));
    }

    #[test]
    fn long_documents_report_what_was_left_out() {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        edit(&mut sessions, &"# a\n".repeat(LIMITS.max_headings));
        let result = found(&sessions);
        assert_eq!(result.headings().len(), LIMITS.max_headings);
        assert!(!result.omitted());
        edit(&mut sessions, "# a\n");
        let result = found(&sessions);
        assert_eq!(result.headings().len(), LIMITS.max_headings);
        assert!(result.omitted());
    }
}
