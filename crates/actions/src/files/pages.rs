#[cfg(feature = "test-support")]
use super::source::Script;
use super::source::{HeldWindows, Opening};
use pell_storage::inspection::{Failure, Reader as StorageReader, Span};
use pell_storage::listing::ListedFile as StorageListedFile;
use std::path::PathBuf;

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
    pub fn copy_body(&self, prefix: &[u8]) -> Option<&str> {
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

/// One cursor per inspection. Open lazily on the background worker and
/// keep the handle across pages so a changed source can be detected.
pub struct PageReader {
    source: Option<Source>,
    reader: Option<HeldWindows>,
}

enum Source {
    Path(PathBuf),
    #[cfg(feature = "test-support")]
    Script(Script),
    /// An open file. Its path is never used to reach it again.
    Pinned(StorageListedFile),
}

impl Source {
    fn open(&self) -> Result<StorageReader, Failure> {
        match self {
            Self::Path(path) => StorageReader::open(path),
            Self::Pinned(file) => file.reader(),
            #[cfg(feature = "test-support")]
            Self::Script(script) => script.open(),
        }
    }
}

impl PageReader {
    pub fn new(path: PathBuf) -> Self {
        Self::from_source(Source::Path(path))
    }

    pub(crate) fn pinned(file: StorageListedFile) -> Self {
        Self::from_source(Source::Pinned(file))
    }

    fn from_source(source: Source) -> Self {
        Self {
            source: Some(source),
            reader: None,
        }
    }

    #[cfg(feature = "test-support")]
    pub fn scripted(script: Script) -> Self {
        Self::from_source(Source::Script(script))
    }

    pub fn current(&self) -> Option<&HeldWindows> {
        self.reader.as_ref()
    }

    pub fn held(&mut self) -> Result<HeldWindows, ReadError> {
        if let Some(reader) = &self.reader {
            return Ok(reader.clone());
        }
        let reader = HeldWindows::new(
            self.source
                .as_ref()
                .expect("unopened source")
                .open()
                .map_err(classify)?,
        );
        self.source = None;
        self.reader = Some(reader.clone());
        Ok(reader)
    }

    pub fn opening(&mut self) -> Result<Opening, ReadError> {
        self.held()?.opening()
    }

    pub fn page(&mut self, index: u64) -> Result<SourcePage, ReadError> {
        let page = self.held()?.reader.page(index).map_err(classify)?;
        let mut spans = Vec::new();
        let mut offset = 0;
        for (start, span) in page.spans() {
            if spans.is_empty() {
                offset = start;
            }
            match (span, spans.last_mut()) {
                (Span::Text(text), _) => spans.push(SourceSpan::Text(text.into())),
                (Span::Raw(bytes), Some(SourceSpan::Raw(run))) => run.extend_from_slice(bytes),
                (Span::Raw(bytes), _) => spans.push(SourceSpan::Raw(bytes.into())),
            }
        }
        Ok(SourcePage {
            editable: page.editable_copy(),
            offset,
            spans,
            more: page.next_offset().is_some(),
        })
    }
}

pub(super) fn classify(error: Failure) -> ReadError {
    match error {
        Failure::Unsupported => ReadError::Unsupported,
        Failure::Changed => ReadError::Changed,
        Failure::Io(_) => ReadError::Failed,
    }
}
