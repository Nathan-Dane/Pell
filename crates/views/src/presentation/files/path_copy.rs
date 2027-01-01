//! Feedback for an admitted path copy. The host discards stale replies before
//! reporting delivery. No path or clipboard contents enter the message.
use super::labels;
use crate::presentation::ClipboardReply;

pub enum Event<'a> {
    Nontext,
    Busy,
    Delivered {
        relative: bool,
        reply: Option<&'a ClipboardReply>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feedback {
    News(&'static str),
    Warning(&'static str),
}

impl Event<'_> {
    pub fn feedback(self) -> Feedback {
        match self {
            Self::Nontext => Feedback::Warning(labels::PATH_NOT_TEXT),
            Self::Delivered {
                relative,
                reply: Some(ClipboardReply::Written(_)),
            } => Feedback::News(if relative {
                labels::RELATIVE_PATH_COPIED
            } else {
                labels::PATH_COPIED
            }),
            Self::Busy | Self::Delivered { .. } => Feedback::Warning(labels::PATH_COPY_FAILED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nontext_and_busy_refusals_keep_their_distinct_warnings() {
        assert_eq!(
            Event::Nontext.feedback(),
            Feedback::Warning(labels::PATH_NOT_TEXT)
        );
        assert_eq!(
            Event::Busy.feedback(),
            Feedback::Warning(labels::PATH_COPY_FAILED)
        );
    }

    #[test]
    fn confirmed_writes_announce_the_requested_path_kind() {
        let written = ClipboardReply::Written("sample".into());
        for (relative, label) in [
            (false, labels::PATH_COPIED),
            (true, labels::RELATIVE_PATH_COPIED),
        ] {
            let event = Event::Delivered {
                relative,
                reply: Some(&written),
            };
            assert_eq!(event.feedback(), Feedback::News(label));
        }
    }

    #[test]
    fn every_other_current_reply_warns_for_both_path_kinds() {
        for reply in [
            None,
            Some(ClipboardReply::Read("sample".into())),
            Some(ClipboardReply::TooLarge),
            Some(ClipboardReply::Failed),
            Some(ClipboardReply::Unavailable),
            Some(ClipboardReply::Busy),
        ] {
            for relative in [false, true] {
                let event = Event::Delivered {
                    relative,
                    reply: reply.as_ref(),
                };
                assert_eq!(
                    event.feedback(),
                    Feedback::Warning(labels::PATH_COPY_FAILED)
                );
            }
        }
    }
}
