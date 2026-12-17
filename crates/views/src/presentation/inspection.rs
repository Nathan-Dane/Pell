use super::{Action, Control, Intent, State, en};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, PartialEq, Eq)]
pub enum SourceSpan {
    Text(String),
    Raw(Vec<u8>),
}

pub struct SourcePage {
    pub offset: u64,
    pub spans: Vec<SourceSpan>,
    pub more: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    Unsupported,
    Changed,
    Failed,
}

type ResultPage = Result<SourcePage, ReadError>;
type Read = Box<dyn FnMut(u64) -> ResultPage + Send>;

/// Move the dedicated reader to the executor and back. No shared cursor,
/// blocking lock, or native callback in the presentation.
pub struct ReadEffect {
    ticket: u64,
    index: u64,
    read: Read,
}

pub struct Delivery(ReadEffect, ResultPage);

impl ReadEffect {
    pub fn execute(mut self) -> Delivery {
        let result = (self.read)(self.index);
        Delivery(self, result)
    }
}

pub struct Inspection {
    ticket: u64,
    index: u64,
    read: Option<Read>,
    result: Option<ResultPage>,
    extension_hint: Option<&'static str>,
}

pub struct InspectionView<'a> {
    pub title: &'static str,
    pub navigation: [Control; 2],
    pub status: String,
    pub spans: &'a [SourceSpan],
    pub text_label: &'static str,
    pub mixed_label: &'static str,
    pub raw_label: &'static str,
}

fn ticket() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .expect("inspection identifiers exhausted")
}

impl Inspection {
    pub fn new(read: impl FnMut(u64) -> ResultPage + Send + 'static) -> Self {
        Self {
            ticket: ticket(),
            index: 0,
            read: Some(Box::new(read)),
            result: None,
            extension_hint: None,
        }
    }

    pub fn with_extension_hint(mut self, hint: Option<&'static str>) -> Self {
        self.extension_hint = hint;
        self
    }

    pub fn take_read(&mut self) -> Option<ReadEffect> {
        if self.result.is_some() {
            return None;
        }
        Some(ReadEffect {
            ticket: self.ticket,
            index: self.index,
            read: self.read.take()?,
        })
    }

    pub fn deliver(&mut self, Delivery(effect, result): Delivery) -> bool {
        if effect.ticket != self.ticket {
            return false;
        }
        self.read = Some(effect.read);
        self.result = Some(result);
        true
    }

    pub fn activate(&mut self, Intent(action): Intent) {
        if let Action::Page {
            ticket: current,
            index,
        } = action
            && current == self.ticket
        {
            self.ticket = ticket();
            self.index = index;
            self.result = None;
        }
    }

    pub fn present(&self) -> InspectionView<'_> {
        let mut spans: &[SourceSpan] = &[];
        let mut previous = None;
        let mut next = None;
        let status = match &self.result {
            None => en::LOADING.into(),
            Some(Err(ReadError::Unsupported)) => en::UNSUPPORTED.into(),
            Some(Err(ReadError::Changed)) => en::CHANGED.into(),
            Some(Err(ReadError::Failed)) => en::READ_ERROR.into(),
            Some(Ok(page)) if page.spans.is_empty() => en::EMPTY.into(),
            Some(Ok(page)) => {
                spans = &page.spans;
                previous = self.index.checked_sub(1);
                if page.more {
                    next = self.index.checked_add(1);
                }
                let len = spans
                    .iter()
                    .map(|span| match span {
                        SourceSpan::Text(text) => text.len(),
                        SourceSpan::Raw(bytes) => bytes.len(),
                    })
                    .sum::<usize>();
                let hint = self
                    .extension_hint
                    .filter(|_| spans.iter().all(|span| matches!(span, SourceSpan::Text(_))));
                en::range(page.offset, page.offset + len as u64 - 1, hint)
            }
        };
        let button = |id, label, target: Option<u64>| {
            Control::new(
                id,
                label,
                State::Normal,
                target.map(|index| Action::Page {
                    ticket: self.ticket,
                    index,
                }),
            )
        };
        InspectionView {
            title: en::READ_ONLY,
            navigation: [
                button("previous", en::PREVIOUS, previous),
                button("next", en::NEXT, next),
            ],
            status,
            spans,
            text_label: en::TEXT,
            raw_label: en::RAW,
            mixed_label: en::MIXED,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obsolete_delivery_and_navigation_cannot_replace_the_current_page() {
        let mut old = Inspection::new(|_| Err(ReadError::Failed));
        let stale = old.take_read().expect("initial").execute();
        let mut current = Inspection::new(|index| {
            Ok(SourcePage {
                offset: index * 4096,
                spans: vec![SourceSpan::Text("x".into())],
                more: index == 0,
            })
        });
        let first = current.take_read().expect("initial").execute();
        assert!(!current.deliver(stale));
        assert_eq!(current.present().status, en::LOADING);
        assert!(current.take_read().is_none());
        assert!(current.deliver(first));
        let next = current.present().navigation[1].activation.expect("next");
        current.activate(next);
        assert!(current.present().spans.is_empty());
        let second = current.take_read().expect("next").execute();
        assert!(current.deliver(second));
        current.activate(next);
        assert!(current.take_read().is_none());
        assert!(current.present().navigation[0].activation.is_some());
        assert!(current.present().navigation[1].activation.is_none());
    }
}
