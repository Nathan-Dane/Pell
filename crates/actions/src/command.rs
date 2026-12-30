//! Stable command identities and the authority a host must check.
use crate::{Edit, EditOutcome, OpenId, Rejection, Snapshot};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    Read,
    View,
    Edit,
    Open,
    Save,
    Drafts,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Definition {
    pub id: &'static str,
    /// All listed permissions are required.
    pub access: &'static [Access],
    pub purpose: &'static str,
}

/// Committed UTF-8 text without the file prefix or any composition.
#[derive(Debug, Eq, PartialEq)]
pub struct DocumentText {
    pub snapshot: Snapshot,
    pub text: String,
}

/// A short-lived binding to one open item. No selection or focus authority.
pub trait DocumentPort {
    fn open(&self) -> OpenId;
    fn snapshot(&self) -> Option<Snapshot>;
    fn read(&self) -> Result<DocumentText, Rejection>;
    fn edit(&mut self, expected: Snapshot, edit: Edit<'_>) -> Result<EditOutcome, Rejection>;
}

pub const FIND_SEARCH: Definition = Definition {
    id: "find.search",
    access: &[Access::Read],
    purpose: "Find literal text in Source or the displayed table cells.",
};

pub const FIND_STEP: Definition = Definition {
    id: "find.step",
    access: &[Access::Read],
    purpose: "Return the next or previous match without changing the selection.",
};

#[derive(Debug, Eq, PartialEq)]
pub enum Hits {
    /// UTF-8 byte ranges in the original text.
    Text(Vec<std::ops::Range<usize>>),
    /// File record and column, in display order.
    Cells(Vec<(usize, usize)>),
}

#[derive(Debug, Eq, PartialEq)]
pub struct SearchResult {
    pub snapshot: Snapshot,
    pub hits: Hits,
    pub hidden_rows: usize,
}

/// The worker cannot inspect the window or approve its own results.
pub trait FindWork: Send + 'static {
    type Delivery: Send + 'static;
    fn run(self, cancelled: impl FnMut() -> bool) -> Result<Option<Self::Delivery>, Rejection>;
}

pub trait FindPort: DocumentPort {
    type Case;
    type Work: FindWork;
    type Position;
    type Direction;
    type Step;

    fn find_search(
        &self,
        expected: Snapshot,
        query: &str,
        case: Self::Case,
    ) -> Result<Self::Work, Rejection>;
    fn deliver_find(
        &self,
        delivery: <Self::Work as FindWork>::Delivery,
    ) -> Result<SearchResult, Rejection>;
    fn find_step(
        &self,
        delivery: <Self::Work as FindWork>::Delivery,
        from: &Self::Position,
        direction: Self::Direction,
        wrap: bool,
    ) -> Result<Option<Self::Step>, Rejection>;
}

pub const FILES_LIST: Definition = Definition {
    id: "files.list",
    access: &[Access::Open],
    purpose: "List displayed rows at the granted folder location.",
};

pub const OPEN_LISTED: Definition = Definition {
    id: "files.open_listed",
    access: &[Access::Open],
    purpose: "Open a displayed file or return its existing tab.",
};

pub struct ListedPage<T, S> {
    pub rows: Vec<ListedRow<T, S>>,
    /// The next displayed position, even if every row in this page retired.
    pub next_offset: Option<usize>,
}

/// Only the owner can interpret the row token. The name is never a path input.
#[derive(Debug)]
pub struct ListedRow<T, S> {
    pub id: u64,
    pub target: T,
    pub name: String,
    pub kind: crate::browse::EntryKind,
    pub folder: Option<S>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenFailure {
    Cancelled,
    Unavailable,
    Busy,
    Stale,
    Gone,
    EarlierVersion,
    Ambiguous,
    Unverified,
    Unsupported,
    Changed,
    Read,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListedOpen {
    pub open: OpenId,
    pub already_open: bool,
}

/// The host retains a copy until the last ownership recheck.
#[derive(Clone)]
pub struct OpenRequest {
    pub id: u64,
    result: std::sync::Arc<std::sync::OnceLock<Result<ListedOpen, OpenFailure>>>,
}

impl OpenRequest {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            result: Default::default(),
        }
    }

    pub fn finish(self, result: Result<ListedOpen, OpenFailure>) {
        self.result
            .set(result)
            .expect("one terminal result per open");
    }

    pub fn outcome(&self) -> Result<Option<ListedOpen>, OpenFailure> {
        self.result.get().copied().transpose()
    }
}

/// Bound to one window. Each visit, including Back, gets a fresh identity.
pub trait FilesPort {
    type Target;
    type FolderState;

    fn visit(&self) -> Option<u32>;
    fn list(&self, range: std::ops::Range<usize>) -> ListedPage<Self::Target, Self::FolderState>;
    fn start(&mut self, target: Self::Target) -> Result<OpenRequest, OpenFailure>;
}
