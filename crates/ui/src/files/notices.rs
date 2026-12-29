//! Several deliveries can finish before the next paint. Keep one card and
//! bound the number of names retained for its accessible description.
use crate::{desktop::Mount, frame::FileNotice};
use pell_views::{
    operations::{FileLifecycle, FilePhase, OpenId},
    presentation::CloseRequest,
    presentation::files::labels,
    window::WindowSessions,
};

#[derive(Default)]
pub(crate) struct Notices {
    card: Option<FileNotice>,
    save: Option<(OpenId, u64)>,
    names: Vec<String>,
    omitted: usize,
    refused: bool,
}

impl Notices {
    pub(crate) fn as_ref(&self) -> Option<&FileNotice> {
        self.card.as_ref()
    }

    pub(crate) fn replace(&mut self, card: Option<FileNotice>) {
        *self = Self {
            card,
            ..Default::default()
        };
    }

    pub(super) fn covers(&self, owner: OpenId, attempt: u64) -> bool {
        self.save == Some((owner, attempt))
    }

    pub(crate) fn remove_save(&mut self, owner: OpenId) {
        if self.save.is_some_and(|(id, _)| id == owner) {
            self.replace(None);
        }
    }

    pub(super) fn transient(&mut self, sessions: &WindowSessions) {
        if let Some(owner) = sessions.active_id() {
            self.remove_save(owner);
        }
    }

    pub(crate) fn mounted(&mut self, sessions: &WindowSessions, reason: Mount) {
        if let Some(owner) = sessions.active_id() {
            // The comparison takes over before the host consumes its lifecycle.
            if sessions.holds_review(owner) {
                self.remove_save(owner);
                return;
            }
            if matches!(reason, Mount::Choose)
                && let Some(record) = sessions.recorded_save(owner)
            {
                self.publish(sessions, owner, record.id);
                return;
            }
        }
        reason.finish(self);
    }

    /// A single card can be occupied by an Open or another tab. The tab's
    /// own feedback stays available independently of this announcement.
    pub(crate) fn publish(&mut self, sessions: &WindowSessions, owner: OpenId, attempt: u64) {
        self.remove_save(owner);
        if self.card.is_some() {
            return;
        }
        let (name, reason) =
            if let Some(record) = sessions.recorded_save(owner).filter(|r| r.id == attempt) {
                (record.notice_name(), record.message())
            } else if let Some(flow) = sessions.parked_review(owner)
                && flow.generation() == attempt
                && let FilePhase::Failed {
                    kind,
                    path: Some(path),
                    error,
                } = flow.phase()
            {
                (
                    CloseRequest::native_label(path.as_os_str()),
                    super::failure(*kind, *error),
                )
            } else {
                return;
            };
        self.card = Some(FileNotice::named(name, reason));
        self.save = Some((owner, attempt));
    }

    pub(super) fn start_job(&mut self, flow: &FileLifecycle) {
        // A child save continues the decision that covered the notice.
        if flow.decision().is_none() {
            self.replace(None);
        }
    }

    pub(super) fn refuse(&mut self) {
        self.refused = true;
        self.update(labels::OPEN_REFUSED);
    }

    pub(super) fn failed(&mut self, name: String, reason: &'static str) {
        if self.names.len() < 3 {
            self.names.push(name);
        } else {
            self.omitted = self.omitted.saturating_add(1);
        }
        self.update(reason);
    }

    fn reason(&self, single: &'static str) -> &'static str {
        match (self.names.len(), self.refused) {
            (0, true) => labels::OPEN_REFUSED,
            (_, true) => labels::OPEN_FAILED_AND_REFUSED,
            (1, false) => single,
            _ => labels::OPEN_MULTIPLE_FAILED,
        }
    }

    fn update(&mut self, single: &'static str) {
        self.save = None;
        let reason = self.reason(single);
        self.card = Some(if self.names.is_empty() {
            reason.into()
        } else {
            FileNotice::named(labels::failed_names(&self.names, self.omitted), reason)
        });
    }
}

#[test]
fn notice_retains_names_and_refusals_in_either_order_until_dismissed() {
    for early in [true, false] {
        let mut notices = Notices::default();
        if early {
            notices.refuse();
        }
        notices.failed("first".into(), labels::OPEN_FAILED);
        notices.failed("second".into(), labels::OPEN_FAILED);
        if !early {
            notices.refuse();
        }
        assert_eq!(
            notices.reason(labels::OPEN_FAILED),
            labels::OPEN_FAILED_AND_REFUSED
        );
        assert_eq!(
            labels::failed_names(&notices.names, notices.omitted),
            "first, second"
        );
        for i in 0..100 {
            notices.failed(i.to_string(), labels::OPEN_FAILED);
        }
        assert_eq!(
            labels::failed_names(&notices.names, notices.omitted),
            "first, second, 0 and 99 more"
        );
        notices.replace(None);
        assert!(notices.as_ref().is_none());
        notices.failed("next".into(), labels::OPEN_FAILED);
        assert_eq!(notices.reason(labels::OPEN_FAILED), labels::OPEN_FAILED);
        assert_eq!(notices.names, ["next"]);
    }
}

#[test]
fn automatic_mount_keeps_a_refusal_before_paint_and_independent_failures() {
    let mut notices = Notices::default();
    notices.refuse();
    for reason in [Mount::Automatic, Mount::CancelClose] {
        reason.finish(&mut notices);
        assert!(notices.as_ref().is_some());
        assert!(notices.refused);
    }
    notices.failed("missing".into(), labels::OPEN_FAILED);
    assert_eq!(notices.names, ["missing"]);
    assert_eq!(
        notices.reason(labels::OPEN_FAILED),
        labels::OPEN_FAILED_AND_REFUSED
    );
    Mount::Choose.finish(&mut notices);
    Mount::Automatic.finish(&mut notices);
    assert!(notices.as_ref().is_none());
    assert!(!notices.refused);
}

#[cfg(test)]
mod saves {
    use super::*;
    use pell_views::{
        operations::{FileCompletion, FileError, FileKind, PickerCompletion, SaveCause},
        presentation::{Presenter, files::Files},
        window::Screen,
    };
    use std::{fs, path::PathBuf};

    fn write(
        sessions: &mut WindowSessions,
        notices: &mut Notices,
        error: Option<FileError>,
    ) -> u64 {
        // Relative destinations are rejected before publication. Successful
        // writes use a fresh path with a real checked version for conflict tests.
        let path = if error.is_some() {
            PathBuf::from("a/Note")
        } else {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            std::env::temp_dir()
                .canonicalize()
                .expect("temp")
                .join(format!("pell-notice-{}-{unique}", std::process::id()))
        };
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, sessions.file_source())
            .expect("picker");
        let Some(PickerCompletion::Job(job)) = flow.picked(
            picker,
            sessions.file_source(),
            Ok::<_, ()>(Some(path.clone())),
        ) else {
            panic!("write")
        };
        let work = sessions.start_write(&mut flow, job).expect("admitted");
        let owner = sessions.writer().expect("owner");
        let unrelated = notices.card.is_some() && notices.save.map(|s| s.0) != Some(owner);
        notices.remove_save(owner);
        assert_eq!(notices.as_ref().is_some(), unrelated);
        let mut delivery = work.execute(Files::native(&[]));
        if let Some(error) = error {
            delivery = delivery.with_write_failure(error);
        }
        let (_, result) = sessions
            .deliver_write(&mut flow, delivery)
            .expect("receipt");
        assert_eq!(matches!(result, FileCompletion::Saved), error.is_none());
        if error.is_none() {
            fs::remove_file(path).expect("remove test copy");
        }
        notices.publish(sessions, owner, flow.generation());
        flow.generation()
    }

    #[test]
    fn admission_success_removal_and_activation_respect_the_owner() {
        for unrelated in [false, true] {
            let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
            let owner = sessions.active_id().expect("tab");
            let mut notices = Notices::default();
            if unrelated {
                notices.failed("missing".into(), labels::OPEN_FAILED);
            }
            let id = write(&mut sessions, &mut notices, Some(FileError::Denied));
            assert_eq!(notices.covers(owner, id), !unrelated);
            assert!(!notices.covers(owner, id + 1));
            notices.remove_save(owner);
            assert_eq!(notices.as_ref().is_some(), unrelated);
            notices.publish(&sessions, owner, id);
            assert_eq!(notices.covers(owner, id), !unrelated);
            write(&mut sessions, &mut notices, None);
            assert_eq!(notices.as_ref().is_some(), unrelated);
            assert!(notices.save.is_none());
            assert_eq!(notices.names.len(), usize::from(unrelated));
        }
    }

    #[test]
    fn another_tabs_save_preserves_the_card_until_an_open_takes_over() {
        let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
        let owner = sessions.active_id().expect("tab");
        let mut notices = Notices::default();
        let id = write(&mut sessions, &mut notices, Some(FileError::Denied));
        let other = sessions.add(Screen::Example(Presenter::untitled()));
        let other_id = write(&mut sessions, &mut notices, Some(FileError::Denied));
        assert!(notices.covers(owner, id));
        assert!(!notices.covers(other, other_id));
        write(&mut sessions, &mut notices, None);
        notices.transient(&sessions);
        assert!(notices.covers(owner, id));
        notices.failed("missing".into(), labels::OPEN_FAILED);
        assert!(notices.save.is_none());
        notices.remove_save(owner);
        assert_eq!(notices.names, ["missing"]);
        notices.replace(None);
        notices.publish(&sessions, owner, id);
        notices.refuse();
        assert_eq!(notices.save, None);
        assert!(notices.refused);
    }

    #[test]
    fn stale_picker_and_mounted_conflict_retire_only_their_own_card() {
        for unrelated in [false, true] {
            for mount in [Mount::Choose, Mount::Automatic] {
                let mut sessions = WindowSessions::new(Screen::Example(Presenter::untitled()));
                let owner = sessions.active_id().expect("owner");
                let mut notices = Notices::default();
                write(
                    &mut sessions,
                    &mut notices,
                    Some(FileError::Unclear(SaveCause::NoSpace)),
                );
                if unrelated {
                    notices.failed("missing".into(), labels::OPEN_FAILED);
                }
                let saved = write(&mut sessions, &mut notices, None);
                assert_eq!(
                    sessions.recorded_save(owner).expect("warning").message(),
                    labels::SAVED_UNCLEAR
                );
                assert_eq!(notices.covers(owner, saved), !unrelated);
                let mut flow = FileLifecycle::default();
                flow.open_menu();
                let picker = flow
                    .start_picker(FileKind::SaveAs, sessions.file_source())
                    .expect("picker");
                let Some(Screen::Example(p)) = sessions.active_mut() else {
                    panic!("editor")
                };
                p.insert_source(&p.source_input().expect("input"), None, "later")
                    .expect("edit");
                assert!(matches!(
                    flow.picked(
                        picker,
                        sessions.file_source(),
                        Ok::<_, ()>(Some("late".into()))
                    ),
                    Some(PickerCompletion::Failed)
                ));
                assert!(matches!(
                    flow.phase(),
                    FilePhase::Failed {
                        error: FileError::Stale,
                        ..
                    }
                ));
                let Some(Screen::Example(p)) = sessions.active() else {
                    panic!("editor")
                };
                assert!(flow.save_feedback(p, None).is_none());
                notices.transient(&sessions);
                flow.dismiss();
                assert_eq!(notices.as_ref().is_some(), unrelated);
                assert!(!notices.covers(owner, saved));
                assert_eq!(flow.save_feedback(p, None).expect("warning").id, saved);

                // The test copy was removed after saving, so Save needs review.
                let save = flow.start_save(sessions.file_source()).expect("save");
                let work = sessions.start_write(&mut flow, save).expect("write");
                let attempt = flow.generation();
                sessions.add(Screen::Example(Presenter::untitled()));
                let (_, result) = sessions
                    .deliver_write(&mut flow, work.execute(Files::native(&[])))
                    .expect("delivery");
                assert!(matches!(result, FileCompletion::Failed));
                assert!(sessions.holds_review(owner));
                notices.publish(&sessions, owner, attempt);
                assert_eq!(notices.covers(owner, attempt), !unrelated);
                assert!(sessions.activate(owner));
                notices.mounted(&sessions, mount);
                assert!(sessions.take_review(owner).is_some());
                assert_eq!(notices.as_ref().is_some(), unrelated);
                assert!(notices.save.is_none());
                assert_eq!(notices.names.len(), usize::from(unrelated));
            }
        }
    }
}
