//! Shared command identities. A registered command names an operation and
//! its target scope. Only the client can check a live grant for that target.
use std::marker::PhantomData;

pub mod files;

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

/// Document grants also cover passive Find on that document.
#[derive(Clone, Copy, Debug)]
pub enum Document {}

/// A folder visit ends even when Back returns to the same folder.
#[derive(Clone, Copy, Debug)]
pub enum Visit {}

/// Window view changes do not require a document or a folder visit.
#[derive(Clone, Copy, Debug)]
pub enum Window {}

/// Only this registry can pair a definition with a scope.
///
/// ```compile_fail
/// use pell_contracts::{Command, Document, FILES_LIST};
/// let _: Command<Document> = FILES_LIST;
/// ```
///
/// ```compile_fail
/// use pell_contracts::{Command, Visit, FULL};
/// let _: Command<Visit> = FULL;
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Command<Scope> {
    definition: Definition,
    scope: PhantomData<Scope>,
}

impl<Scope> Command<Scope> {
    pub const fn definition(self) -> Definition {
        self.definition
    }
}

// Declare each operation once. Discovery preserves declaration order.
// Existing Actions callers still consume the untyped constants.
macro_rules! registry {
    ($($name:ident: $scope:ty, $id:literal, $access:ident $(+ $also:ident)*, $purpose:literal;)+) => {
        $(
            pub const $name: Command<$scope> = Command {
                definition: Definition {
                    id: $id,
                    access: &[Access::$access $(, Access::$also)*],
                    purpose: $purpose,
                },
                scope: PhantomData,
            };
        )+

        pub mod definitions {
            $(pub const $name: super::Definition = super::$name.definition();)+
        }

        pub static COMMANDS: &[Definition] = &[$($name.definition()),+];
    };
}

registry! {
    DOCUMENT_READ: Document, "document.read", Read,
        "Read committed text and its snapshot.";
    DOCUMENT_REPLACE: Document, "document.replace", Edit,
        "Replace a UTF-8 byte range in the document.";
    DOCUMENT_UNDO: Document, "document.undo", Edit,
        "Undo the last document edit.";
    DOCUMENT_REDO: Document, "document.redo", Edit,
        "Redo the last undone document edit.";
    FIND_SEARCH: Document, "find.search", Read,
        "Find literal text in Source or the displayed table cells.";
    FIND_STEP: Document, "find.step", Read,
        "Return the next or previous match without changing the selection.";
    FILES_LIST: Visit, "files.list", Open,
        "List displayed rows at the granted folder location.";
    OPEN_LISTED: Visit, "files.open_listed", Open,
        "Open a displayed file or return its existing tab.";
    COLLAPSE_ALL: Visit, "files.collapse_all", View,
        "Collapse all expanded folders in the current visit.";
    REFRESH: Visit, "files.refresh", Open + View,
        "Refresh the folder listings in the current visit.";
    FULL: Window, "files.full", View,
        "Expand the Files sidebar across the window.";
    RESTORE: Window, "files.restore", View,
        "Restore the Files sidebar to the dock or sheet that fits the window.";
}
