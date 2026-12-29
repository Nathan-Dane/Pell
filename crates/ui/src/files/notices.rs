//! Several deliveries can finish before the next paint. Keep one card and
//! bound the number of names retained for its accessible description.
use crate::frame::FileNotice;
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
    use crate::desktop::Mount;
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
        operations::{FileCompletion, FileKind, PickerCompletion},
        presentation::{
            Presenter,
            files::{CheckedFiles, Files},
        },
        window::Screen,
    };

    fn write(sessions: &mut WindowSessions, notices: &mut Notices, denied: bool) -> u64 {
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, sessions.file_source())
            .expect("picker");
        let Some(PickerCompletion::Job(job)) = flow.picked(
            picker,
            sessions.file_source(),
            Ok::<_, ()>(Some("a/Note".into())),
        ) else {
            panic!("write")
        };
        let work = sessions.start_write(&mut flow, job).expect("admitted");
        let owner = sessions.writer().expect("owner");
        let unrelated = notices.card.is_some() && notices.save.map(|s| s.0) != Some(owner);
        notices.remove_save(owner);
        assert_eq!(notices.as_ref().is_some(), unrelated);
        let mut files = Files::native(&[]);
        files.checked = if denied {
            CheckedFiles::CreateOnly(|_, _| Err(std::io::ErrorKind::PermissionDenied.into()))
        } else {
            CheckedFiles::CreateOnly(|_, _| Ok(()))
        };
        let (_, result) = sessions
            .deliver_write(&mut flow, work.execute(files))
            .expect("receipt");
        assert_eq!(matches!(result, FileCompletion::Saved), !denied);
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
            let id = write(&mut sessions, &mut notices, true);
            assert_eq!(notices.covers(owner, id), !unrelated);
            assert!(!notices.covers(owner, id + 1));
            notices.remove_save(owner);
            assert_eq!(notices.as_ref().is_some(), unrelated);
            notices.publish(&sessions, owner, id);
            assert_eq!(notices.covers(owner, id), !unrelated);
            write(&mut sessions, &mut notices, false);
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
        let id = write(&mut sessions, &mut notices, true);
        let other = sessions.add(Screen::Example(Presenter::untitled()));
        let other_id = write(&mut sessions, &mut notices, true);
        assert!(notices.covers(owner, id));
        assert!(!notices.covers(other, other_id));
        write(&mut sessions, &mut notices, false);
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
}
