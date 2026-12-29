//! Several deliveries can finish before the next paint. Keep one card and
//! bound the number of names retained for its accessible description.
use crate::frame::FileNotice;
use pell_views::{
    operations::{FileLifecycle, OpenId},
    presentation::files::labels,
};

#[derive(Default)]
pub(crate) struct Notices {
    card: Option<FileNotice>,
    save_owner: Option<OpenId>,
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

    pub(crate) fn save(&mut self, owner: OpenId, card: FileNotice) {
        self.replace(Some(card));
        self.save_owner = Some(owner);
    }

    pub(super) fn saved(&mut self, owner: OpenId, warning: Option<FileNotice>) {
        if self.card.is_some() && self.save_owner != Some(owner) {
            return;
        }
        match warning {
            Some(card) => self.save(owner, card),
            None => self.replace(None),
        }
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
        self.save_owner = None;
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

#[test]
fn own_success_retires_a_save_notice_or_keeps_an_earlier_warning() {
    let owner = OpenId::new();
    let mut notices = Notices::default();
    notices.save(owner, labels::DENIED.into());
    notices.saved(owner, None);
    assert!(notices.as_ref().is_none());
    assert_eq!(notices.save_owner, None);
    notices.saved(owner, Some(labels::SAVED_UNCLEAR.into()));
    assert!(notices.as_ref().is_some());
    assert_eq!(notices.save_owner, Some(owner));
    notices.replace(None);
    assert_eq!(notices.save_owner, None);
}

#[test]
fn another_tabs_success_leaves_the_save_notice_alone() {
    let owner = OpenId::new();
    let other = OpenId::new();
    let mut notices = Notices::default();
    notices.save(owner, labels::DENIED.into());
    for warning in [None, Some(labels::SAVED_UNCLEAR.into())] {
        notices.saved(other, warning);
        assert!(notices.as_ref().is_some());
        assert_eq!(notices.save_owner, Some(owner));
    }
}

#[test]
fn success_preserves_an_open_notice_even_with_an_earlier_warning() {
    let mut notices = Notices::default();
    notices.failed("missing".into(), labels::OPEN_FAILED);
    for warning in [None, Some(labels::SAVED_UNCLEAR.into())] {
        notices.saved(OpenId::new(), warning);
        assert_eq!(notices.names, ["missing"]);
        assert!(notices.as_ref().is_some());
        assert_eq!(notices.save_owner, None);
    }
}

#[test]
fn open_failure_takes_over_a_save_notice_and_forgets_its_owner() {
    let owner = OpenId::new();
    let mut notices = Notices::default();
    notices.save(owner, labels::DENIED.into());
    notices.failed("missing".into(), labels::OPEN_FAILED);
    assert_eq!(notices.save_owner, None);
    notices.saved(owner, None);
    assert_eq!(notices.names, ["missing"]);
    assert!(notices.as_ref().is_some());
    notices.save(owner, labels::DENIED.into());
    notices.refuse();
    assert_eq!(notices.save_owner, None);
    assert!(notices.names.is_empty());
}
