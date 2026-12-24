//! Several deliveries can finish before the next paint. Keep one card and
//! bound the number of names retained for its accessible description.
use crate::frame::FileNotice;
use pell_views::{operations::FileLifecycle, presentation::files::labels};

#[derive(Default)]
pub(crate) struct Notices {
    card: Option<FileNotice>,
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

    pub(super) fn start_job(&mut self, flow: &FileLifecycle) {
        // Save and Save As inside Close continue the same decision.
        if flow.decision().is_none_or(|d| d.is_replacement()) {
            self.replace(None);
        }
    }

    /// Automatic tab changes keep pending messages unless mounting the
    /// tab itself raised a new one.
    pub(crate) fn restore_after_mount(&mut self, previous: Self) {
        if self.card.is_none() {
            *self = previous;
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
fn cancel_close_restores_a_refusal_before_paint_and_keeps_other_failures() {
    let mut notices = Notices::default();
    notices.refuse();
    let pending = std::mem::take(&mut notices);
    notices.replace(None);
    notices.restore_after_mount(pending);
    assert!(notices.as_ref().is_some());
    assert!(notices.refused);

    notices.failed("missing".into(), labels::OPEN_FAILED);
    assert_eq!(notices.names, ["missing"]);
    assert_eq!(
        notices.reason(labels::OPEN_FAILED),
        labels::OPEN_FAILED_AND_REFUSED
    );
    notices.replace(None);
    assert!(notices.as_ref().is_none());
    assert!(!notices.refused);
}
