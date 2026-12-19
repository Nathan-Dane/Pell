use super::{Action, Control, Intent, Presenter, State, en, files::FileDetails};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, PartialEq, Eq)]
pub enum SourceSpan {
    Text(String),
    Raw(Vec<u8>),
}

pub struct SourcePage {
    /// Detached prefix and body admitted by the reader for this exact page.
    pub editable: Option<(&'static [u8], String)>,
    pub offset: u64,
    pub spans: Vec<SourceSpan>,
    pub more: bool,
}

impl SourcePage {
    fn copy_body(&self, prefix: &[u8]) -> Option<&str> {
        if self.more || self.offset != 0 {
            return None;
        }
        let text: &str = match self.spans.as_slice() {
            [] => "",
            [SourceSpan::Text(text)] => text,
            _ => return None,
        };
        match text.strip_prefix('\u{feff}') {
            Some(rest) => (prefix == "\u{feff}".as_bytes()).then_some(rest),
            None => prefix.is_empty().then_some(text),
        }
    }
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

type InspectedPage = (SourcePage, Option<Presenter>);

pub struct Delivery(ReadEffect, Result<InspectedPage, ReadError>);

impl ReadEffect {
    pub fn execute(mut self) -> Delivery {
        let result = (self.read)(self.index).map(|mut page| {
            let copy = page.editable.take().and_then(|(prefix, body)| {
                if self.index != 0 {
                    return None;
                }
                let displayed = page.copy_body(prefix)?;
                Presenter::admit_copy(prefix, body, displayed)
            });
            (page, copy)
        });
        Delivery(self, result)
    }
}

pub struct Inspection {
    ticket: u64,
    index: u64,
    read: Option<Read>,
    result: Option<Result<InspectedPage, ReadError>>,
    extension_hint: Option<&'static str>,
    path: Option<PathBuf>,
}

pub struct InspectionView<'a> {
    pub edit_copy: Option<(Control, &'static str)>,
    pub title: &'static str,
    pub reason: Option<&'static str>,
    pub navigation: [Control; 2],
    pub status: String,
    pub failed: bool,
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
    /// Scope retained control state to the page that received the press.
    pub fn page_id(&self) -> u64 {
        self.ticket
    }

    pub fn new_note(&self) -> Control {
        Control::new(
            "new-inspection",
            super::en::NEW,
            State::Normal,
            Some(Action::NewInspection(self.ticket)),
        )
    }
    pub fn accepts_new(&self, Intent(action): Intent) -> bool {
        matches!(action,Action::NewInspection(ticket) if ticket==self.ticket)
    }
    pub fn new(read: impl FnMut(u64) -> ResultPage + Send + 'static) -> Self {
        Self {
            ticket: ticket(),
            index: 0,
            read: Some(Box::new(read)),
            result: None,
            extension_hint: None,
            path: None,
        }
    }

    pub fn with_path(mut self, path: PathBuf) -> Self {
        self.path = Some(path);
        self
    }

    pub fn file_details(&self) -> Option<FileDetails<'_>> {
        self.path.as_deref().map(FileDetails::inspection)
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

    /// Consume the offer once and drop the reader, including its path and handle.
    pub fn promote(&mut self, Intent(action): Intent) -> Option<Presenter> {
        let Action::EditCopy(current) = action else {
            return None;
        };
        if current != self.ticket {
            return None;
        }
        let (_, copy) = self.result.as_mut()?.as_mut().ok()?;
        let presenter = copy.take()?;
        self.ticket = ticket();
        self.read = None;
        self.path = None;
        Some(presenter)
    }

    pub(super) fn editable_matches(&self, bytes: &str) -> bool {
        matches!(&self.result, Some(Ok((_, Some(presenter))))
            if presenter.draft().is_some_and(|draft| draft.text() == bytes))
    }

    pub(super) fn load_result(&self) -> Result<(), ReadError> {
        match self.result {
            Some(Ok(_)) => Ok(()),
            Some(Err(ReadError::Unsupported)) => Err(ReadError::Unsupported),
            Some(Err(ReadError::Changed)) => Err(ReadError::Changed),
            _ => Err(ReadError::Failed),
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
            Some(Ok((page, _))) if page.spans.is_empty() => en::EMPTY.into(),
            Some(Ok((page, _))) => {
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
        let reason = match &self.result {
            Some(Err(_)) => None,
            Some(Ok((_, Some(_)))) => Some(en::INSPECTION_REASON),
            Some(Ok((page, _))) if page.more || self.index > 0 => Some(en::INSPECTION_PAGED),
            Some(Ok((page, _)))
                if page
                    .spans
                    .iter()
                    .any(|span| matches!(span, SourceSpan::Raw(_))) =>
            {
                Some(en::INSPECTION_RAW)
            }
            Some(Ok(_)) => Some(en::INSPECTION_RESTRICTED),
            None => Some(en::INSPECTION_REASON),
        };
        InspectionView {
            edit_copy: self.result.as_ref().and_then(|result| {
                result.as_ref().ok()?.1.as_ref()?;
                Some((
                    Control::new(
                        "edit-copy",
                        en::EDIT_COPY,
                        State::Normal,
                        Some(Action::EditCopy(self.ticket)),
                    ),
                    en::INSPECTION_COPY,
                ))
            }),
            title: en::READ_ONLY,
            reason,
            navigation: [
                button("previous", en::PREVIOUS, previous),
                button("next", en::NEXT, next),
            ],
            status,
            failed: matches!(self.result, Some(Err(_))),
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
    use pell_actions::EDITABLE_LIMIT;

    #[test]
    fn named_inspection_retains_escaped_identity_through_read_failure() {
        let parent = PathBuf::from("parent");
        let path = parent.join("note\u{202E}.txt");
        let mut inspection = Inspection::new(|_| Err(ReadError::Changed)).with_path(path.clone());
        let loading = inspection.present();
        assert_eq!(loading.status, en::LOADING);
        assert!(!loading.failed);

        let result = inspection.take_read().expect("initial read").execute();
        assert!(inspection.deliver(result));
        let view = inspection.present();
        assert_eq!(view.title, en::READ_ONLY);
        assert_eq!(view.status, en::CHANGED);
        assert_eq!(view.reason, None);
        assert!(view.failed);
        assert!(view.edit_copy.is_none());
        assert!(
            view.navigation
                .iter()
                .all(|action| action.activation.is_none())
        );

        let details = inspection.file_details().expect("source identity");
        assert_eq!(details.identity.name, r"\!note\u{202E}.txt");
        assert_eq!(details.origin().as_deref(), Some("parent"));
        assert_eq!(details.state(), en::READ_ONLY);
        assert_eq!(
            details.destination_label(),
            super::super::CloseRequest::native_label(path.as_os_str())
        );
    }

    #[test]
    fn matching_text_and_copy_payload_with_controls_stays_read_only() {
        let text = "a\u{85}b";
        let mut inspection = Inspection::new(move |_| {
            Ok(SourcePage {
                editable: Some((&[], text.into())),
                offset: 0,
                spans: vec![SourceSpan::Text(text.into())],
                more: false,
            })
        });
        let page = inspection.take_read().expect("initial").execute();
        assert!(inspection.deliver(page));
        let view = inspection.present();
        assert!(view.edit_copy.is_none());
        assert_eq!(view.spans, &[SourceSpan::Text(text.into())]);
    }

    #[test]
    fn copy_admission_counts_the_bom_even_on_a_complete_page() {
        let bom = "\u{feff}";
        for extra in [0, 1] {
            let mut inspection = Inspection::new(move |_| {
                let body = "a".repeat(EDITABLE_LIMIT - bom.len() + extra);
                Ok(SourcePage {
                    offset: 0,
                    spans: vec![SourceSpan::Text(format!("{bom}{body}"))],
                    editable: Some((bom.as_bytes(), body)),
                    more: false,
                })
            });
            let page = inspection.take_read().expect("initial").execute();
            assert!(inspection.deliver(page));
            assert_eq!(inspection.present().edit_copy.is_some(), extra == 0);
        }
    }

    #[test]
    fn obsolete_delivery_and_navigation_cannot_replace_the_current_page() {
        let mut old = Inspection::new(|_| Err(ReadError::Failed));
        let stale = old.take_read().expect("initial").execute();
        let mut current = Inspection::new(|index| {
            Ok(SourcePage {
                editable: Some((&[], "x".into())),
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
        assert!(current.present().edit_copy.is_none());
        let next = current.present().navigation[1].activation.expect("next");
        current.activate(next);
        assert!(current.present().spans.is_empty());
        let second = current.take_read().expect("next").execute();
        assert!(current.deliver(second));
        assert!(current.present().edit_copy.is_none());
        current.activate(next);
        assert!(current.take_read().is_none());
        assert!(current.present().navigation[0].activation.is_some());
        assert!(current.present().navigation[1].activation.is_none());
    }
}
