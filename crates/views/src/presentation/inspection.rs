use super::{
    Action, Control, FileFacts, Intent, Presenter, en, file_facts,
    files::{FileDetails, ReadOnlyReason},
};
use crate::surface::{Builtin, ContentReasons, Display, DisplayReason, Raw, Shown, first, resolve};
use crate::surface::{ByteRow, ContentKey, SurfaceKey, rows};
use crate::surface::{
    settle,
    table::{GridState, Table, TablePane},
};
use crate::tool::Tool;
use pell_actions::OpenId;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

pub use pell_actions::files::{ReadError, SourcePage, SourceSpan};

type ResultPage = Result<SourcePage, ReadError>;
enum Read {
    Native(pell_actions::files::PageReader),
    Custom(Box<dyn FnMut(u64) -> ResultPage + Send>),
}

struct Reader {
    source: Read,
    formats: &'static [Builtin],
    shown: Option<Shown>,
    table: Option<Box<Table>>,
    identity: Option<ContentKey>,
}

/// Move the dedicated reader to the executor and back. No shared cursor,
/// blocking lock, or native callback in the presentation.
pub struct ReadEffect {
    ticket: u64,
    index: u64,
    read: Box<Reader>,
    opening_path: Option<PathBuf>,
}

type InspectedPage = (SourcePage, Option<Presenter>);

pub struct Delivery(ReadEffect, Result<InspectedPage, ReadError>, ContentReasons);

impl ReadEffect {
    pub fn execute(mut self) -> Delivery {
        let mut content = ContentReasons::default();
        let initial = self.read.shown.is_none();
        let formats = self.read.formats;
        let fallback = |content: ContentReasons| {
            if content.raw.is_some() {
                Shown::BYTES
            } else {
                Shown::text(
                    self.opening_path
                        .as_deref()
                        .and_then(|path| resolve(path, formats)),
                )
            }
        };
        let result = match &mut self.read.source {
            Read::Native(reader) if initial => reader.held().and_then(|held| {
                let identity = ContentKey::File(held.generation());
                self.read.identity = Some(identity);
                let opening = held.opening()?;
                let (signature, reasons) = first(&opening, formats);
                content = reasons;
                if let Some(binary) = signature {
                    self.read.shown = Some(Shown {
                        display: Display::Table,
                        recognized: Some(binary),
                        offered: &[Display::Table, Display::Bytes],
                        reason: None,
                    });
                    return Ok(SourcePage {
                        editable: None,
                        offset: 0,
                        spans: vec![SourceSpan::Raw(opening.window.bytes.to_vec())],
                        more: opening.window.more,
                    });
                }
                // Page zero can see beyond the logical window to resolve a split
                // character. Only the opening itself decides the display.
                let (shown, table) = settle(fallback(content), &opening, self.ticket, identity)
                    .map_err(|_| ReadError::Failed)?;
                self.read.shown = Some(shown);
                self.read.table = table;
                reader.page(0)
            }),
            Read::Native(reader) => reader.page(self.index),
            Read::Custom(read) => read(self.index),
        }
        .map(|mut page| {
            if content.raw.is_none()
                && page
                    .spans
                    .iter()
                    .any(|span| matches!(span, SourceSpan::Raw(_)))
            {
                content.raw = Some(Raw::Bytes);
            }
            // Custom readers supply only spans. Later pages can restrict
            // editing without changing the original display or recognition.
            self.read.shown.get_or_insert_with(|| fallback(content));
            let copy = page.editable.take().and_then(|(prefix, body)| {
                if !initial || content.raw.is_some() || content.oversized {
                    return None;
                }
                let displayed = page.copy_body(prefix)?;
                Presenter::admit_copy(prefix, body, displayed)
            });
            (page, copy)
        });
        Delivery(self, result, content)
    }
}

pub struct Inspection {
    held: Option<pell_actions::files::HeldWindows>,
    ticket: u64,
    index: u64,
    read: Option<Box<Reader>>,
    result: Option<Result<InspectedPage, ReadError>>,
    content: ContentReasons,
    path: Option<PathBuf>,
    /// Set only when complete text could not open for editing.
    reason: Option<ReadOnlyReason>,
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

/// The offset just past the page, measured from its original bytes.
fn page_end(page: &SourcePage) -> u64 {
    let len: usize = page
        .spans
        .iter()
        .map(|span| match span {
            SourceSpan::Text(text) => text.len(),
            SourceSpan::Raw(bytes) => bytes.len(),
        })
        .sum();
    page.offset + len as u64
}

impl Inspection {
    pub(super) fn from_reader(reader: pell_actions::files::PageReader) -> Self {
        Self::with_reader(Read::Native(reader))
    }

    pub fn from_path(path: PathBuf) -> Self {
        let source_path = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
        let reader = pell_actions::files::PageReader::new(path);
        Self::with_reader(Read::Native(reader)).with_path(source_path)
    }

    #[cfg(test)]
    pub(crate) fn with_display_reason(mut self, reason: DisplayReason) -> Self {
        self.read
            .as_mut()
            .expect("reader")
            .shown
            .as_mut()
            .expect("loaded")
            .reason = Some(reason);
        self
    }

    #[cfg(test)]
    pub(crate) fn scripted(script: pell_actions::files::Script) -> Self {
        Self::with_reader(Read::Native(pell_actions::files::PageReader::scripted(
            script,
        )))
    }

    /// Scope retained control state to the page that received the press.
    pub fn page_id(&self) -> u64 {
        self.ticket
    }

    pub fn new_note(&self) -> Control {
        Control::tool(
            "new-inspection",
            Tool::Start,
            Some(Action::NewInspection(self.ticket)),
        )
    }
    pub fn accepts_new(&self, Intent(action): Intent) -> bool {
        matches!(action,Action::NewInspection(ticket) if ticket==self.ticket)
    }
    pub fn new(read: impl FnMut(u64) -> ResultPage + Send + 'static) -> Self {
        Self::with_reader(Read::Custom(Box::new(read)))
    }

    fn with_reader(read: Read) -> Self {
        let ticket = ticket();
        Self {
            held: None,
            ticket,
            index: 0,
            read: Some(Box::new(Reader {
                formats: &[],
                shown: None,
                table: None,
                identity: matches!(read, Read::Custom(_)).then_some(ContentKey::Custom(ticket)),
                source: read,
            })),
            result: None,
            content: ContentReasons::default(),
            path: None,
            reason: None,
        }
    }

    pub(super) fn with_reason(mut self, reason: ReadOnlyReason) -> Self {
        self.reason = Some(reason);
        self
    }

    pub fn with_path(mut self, path: PathBuf) -> Self {
        self.path = Some(path);
        self
    }

    pub fn file_details(&self) -> Option<FileDetails<'_>> {
        let mut details = FileDetails::inspection(self.path.as_deref()?);
        details.reader = self.held.as_ref();
        Some(details)
    }

    // A filename hint in the page UI never changes recognition of raw bytes.
    fn extension_hint(&self) -> Option<&'static str> {
        let shown = self.shown()?;
        let entry = match shown.display {
            Display::Text => shown.recognized?,
            Display::Bytes => resolve(self.path.as_deref()?, self.read.as_ref()?.formats)?,
            Display::Table => return None,
        };
        entry.extension_label()
    }

    /// Size and encoding describe the page. Content restrictions survive paging.
    pub fn file_facts(&self) -> FileFacts {
        use en::facts as labels;
        let format = match (self.extension_hint(), self.shown()) {
            (Some(id), _) => labels::extension_only(id),
            (_, Some(shown)) if shown.display != Display::Bytes => {
                file_facts::format(shown.recognized, Some(shown))
            }
            _ => labels::UNKNOWN.into(),
        };
        let Some(Ok((page, copy))) = &self.result else {
            return file_facts::facts(
                format,
                labels::UNKNOWN,
                labels::UNKNOWN.into(),
                labels::SOURCE,
            );
        };
        let raw = page
            .spans
            .iter()
            .any(|span| matches!(span, SourceSpan::Raw(_)));
        let complete = self.index == 0 && !page.more;
        // One page can prove the encoding only when it holds the whole file.
        let encoding = if complete && !raw {
            file_facts::utf8(matches!(page.spans.first(),
                Some(SourceSpan::Text(text)) if text.starts_with('\u{feff}')))
        } else {
            labels::UNKNOWN
        };
        let end = page_end(page);
        let size = if page.spans.is_empty() && !complete {
            labels::UNKNOWN.into()
        } else if page.more {
            labels::more_than(end)
        } else {
            labels::size(end, false)
        };
        let writing = if copy.is_some() {
            self.reason
                .map_or(labels::SOURCE_COPY, ReadOnlyReason::label)
                .to_owned()
        } else if self.content.raw.is_some() || self.content.oversized {
            labels::content(self.content, raw)
        } else {
            labels::SOURCE_INCOMPLETE.to_owned()
        };
        file_facts::facts(format, encoding, size, writing)
    }

    pub fn access_reason(&self) -> Option<ReadOnlyReason> {
        self.reason
    }

    pub fn table(&self, open: OpenId) -> Option<GridState<'_, &TablePane>> {
        self.read
            .as_ref()?
            .table
            .as_ref()?
            .grid(self.surface_key(open)?)
    }

    pub fn table_mut(&mut self, open: OpenId) -> Option<GridState<'_, &mut TablePane>> {
        let surface = self.surface_key(open)?;
        self.read.as_mut()?.table.as_mut()?.grid_mut(surface)
    }

    pub(super) fn take_table(&mut self) -> Option<Box<Table>> {
        self.read.as_mut()?.table.take()
    }

    pub fn shown(&self) -> Option<Shown> {
        self.load_result().ok()?;
        self.read.as_ref()?.shown
    }

    /// Pending and failed reads have no usable surface.
    pub fn surface_key(&self, open: OpenId) -> Option<SurfaceKey> {
        Some(SurfaceKey {
            open,
            content: self.read.as_ref()?.identity?,
            display: self.shown()?.display,
            settings: self
                .read
                .as_ref()?
                .table
                .as_ref()
                .map_or(0, |t| t.settings(0)),
            generation: self.ticket,
        })
    }

    /// Page-relative, half-open row range at 8 or 16 bytes per row.
    /// Later pages can contain raw bytes even when the file opened as text.
    /// An empty range returns no rows. A stale key or invalid page or width
    /// returns None.
    pub fn byte_rows(
        &self,
        open: OpenId,
        key: SurfaceKey,
        columns: usize,
        visible: std::ops::Range<usize>,
    ) -> Option<Vec<ByteRow<'_>>> {
        if self.surface_key(open)? != key {
            return None;
        }
        let (page, _) = self.result.as_ref()?.as_ref().ok()?;
        rows(page, columns, visible)
    }

    pub fn content_reasons(&self) -> ContentReasons {
        self.content
    }

    pub fn with_formats(mut self, formats: &'static [Builtin]) -> Self {
        if let Some(reader) = &mut self.read {
            reader.formats = formats;
        }
        self
    }

    pub fn take_read(&mut self) -> Option<ReadEffect> {
        if self.result.is_some() {
            return None;
        }
        let read = self.read.take()?;
        Some(ReadEffect {
            ticket: self.ticket,
            index: self.index,
            opening_path: if read.shown.is_none() {
                self.path.clone()
            } else {
                None
            },
            read,
        })
    }

    pub fn deliver(&mut self, Delivery(effect, result, content): Delivery) -> bool {
        if effect.ticket != self.ticket {
            return false;
        }
        if result.is_ok() {
            self.content.raw = self.content.raw.or(content.raw);
            self.content.oversized |= content.oversized;
        }
        if let Read::Native(reader) = &effect.read.source {
            self.held = reader.current().cloned();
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
            if let Some(table) = self.read.as_mut().and_then(|read| read.table.as_mut()) {
                table.cancel_order();
            }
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
        self.held = None;
        self.path = None;
        Some(presenter)
    }

    pub(super) fn editable_matches(&self, bytes: &str) -> bool {
        matches!(&self.result, Some(Ok((_, Some(presenter))))
            if presenter.draft_matches(bytes))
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
                let hint = if spans.iter().all(|span| matches!(span, SourceSpan::Text(_))) {
                    self.extension_hint()
                } else {
                    None
                };
                en::range(page.offset, page_end(page) - 1, hint)
            }
        };
        let button = |id, tool, target: Option<u64>| {
            Control::tool(
                id,
                tool,
                target.map(|index| Action::Page {
                    ticket: self.ticket,
                    index,
                }),
            )
        };
        let display_reason = self.shown().and_then(|shown| shown.reason);
        let reason = match &self.result {
            Some(Err(_)) => None,
            Some(Ok(_)) if display_reason == Some(DisplayReason::Ambiguous) => {
                Some(en::INSPECTION_AMBIGUOUS)
            }
            Some(Ok((_, Some(_)))) => Some(en::INSPECTION_REASON),
            Some(Ok((page, _))) if page.more || self.index > 0 => Some(en::INSPECTION_PAGED),
            Some(Ok(_)) if display_reason == Some(DisplayReason::UnsafeBytes) => {
                Some(en::INSPECTION_RAW)
            }
            Some(Ok(_)) => Some(en::INSPECTION_RESTRICTED),
            None => Some(en::INSPECTION_REASON),
        };
        InspectionView {
            edit_copy: self.result.as_ref().and_then(|result| {
                result.as_ref().ok()?.1.as_ref()?;
                Some((
                    Control::tool(
                        "edit-copy",
                        Tool::EditCopy,
                        Some(Action::EditCopy(self.ticket)),
                    ),
                    en::INSPECTION_COPY,
                ))
            }),
            title: en::READ_ONLY,
            reason,
            navigation: [
                button("previous", Tool::PreviousPage, previous),
                button("next", Tool::NextPage, next),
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
