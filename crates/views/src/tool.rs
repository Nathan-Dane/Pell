//! What each command in Pell is called and which icon stands for it. Headers,
//! menus, Files, dialogs and the gallery all take both from here.
//!
//! A tool is what a person sees, not what runs. Two tools can run the same
//! action, such as All actions and the way back to it, and keep their own icons.
use crate::{
    en::{self, file},
    icon::Icon,
    presentation::{
        gallery::{
            en::{self as gallery, patterns as decision},
            git::en as git,
            tree::en as tree,
        },
        gallery_documents as documents, gallery_find as find,
        gallery_library::en as library,
        gallery_markdown as markdown,
    },
};

macro_rules! tools {
    ($($(#[$note:meta])* $name:ident => $label:expr, $icon:ident;)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Tool {
            $($(#[$note])* $name,)+
        }

        impl Tool {
            pub const ALL: &[Self] = &[$(Self::$name,)+];

            /// The usual visible name. A control can show a longer one.
            pub fn label(self) -> &'static str {
                match self {
                    $(Self::$name => $label,)+
                }
            }

            pub fn icon(self) -> Icon {
                match self {
                    $(Self::$name => Icon::$icon,)+
                }
            }
        }
    };
}

tools! {
    // The header.
    Files => file::FILES, Sidebar;
    Start => file::START, Plus;
    More => file::MORE, More;
    Settings => en::preferences::SETTINGS, Settings;
    CloseTab => file::CLOSE_TAB, Close;
    // A file's commands.
    New => file::NEW, NewNote;
    Open => file::OPEN, OpenFile;
    Save => file::SAVE_CURRENT, Save;
    SaveAs => file::SAVE, SaveAs;
    FileDetails => file::DETAILS, FileDetails;
    Compare => file::COMPARE, Compare;
    ReplaceFile => file::REPLACE_FILE, Replace;
    Discard => en::DISCARD, Trash;
    // Places a menu leads to.
    AllActions => file::ALL_ACTIONS, Actions;
    /// The way back to All actions from a page it led to.
    BackToActions => file::ALL_ACTIONS, Back;
    Back => file::BACK, Back;
    OpenTabs => file::OPEN_TABS, Tabs;
    UnsavedTabs => file::RECOVER_DRAFTS, FileMarked;
    Recent => file::RECENT, Recent;
    Outline => file::DOCUMENT_OVERVIEW, Outline;
    /// Looks for headings again when Document overview could not list them.
    TryAgain => file::TRY_AGAIN, Retry;
    DocumentDetails => file::DOCUMENT_DETAILS, TextDetails;
    // The text.
    Undo => en::UNDO, Undo;
    Redo => en::REDO, Redo;
    ViewSource => en::VIEW_SOURCE, Source;
    ViewNote => en::VIEW_NOTE, NoteView;
    ViewTable => en::VIEW_TABLE, Table;
    EditCopy => en::EDIT_COPY, EditCopy;
    PreviousPage => en::PREVIOUS, ChevronLeft;
    NextPage => en::NEXT, ChevronRight;
    // The table.
    HeaderRow => en::table_tools::HEADER, HeaderRow;
    PinColumns => en::table_tools::PIN, PinColumns;
    TotalRow => en::table_tools::structure::TOTAL_ROW, TotalRow;
    CompactSpacing => en::table_tools::COMPACT, CompactSpacing;
    SortRows => en::table_tools::SORT, SortRows;
    FilterRows => en::table_tools::FILTER, Filter;
    // The Files sidebar.
    PreviousLocation => file::PREVIOUS_LOCATION, Back;
    SearchFiles => file::SEARCH_FILES, Search;
    ClearSearch => file::CLEAR_SEARCH, Close;
    Sort => file::SORT, Sort;
    BrowseFolders => file::BROWSE_FOLDERS, FolderBrowse;
    /// The folder picker, below the folders that Browse folders lists.
    OpenFolder => file::OPEN_FOLDER, FolderBrowse;
    BrowseFolder => file::BROWSE_FOLDER, FolderEnter;
    FolderOptions => file::FOLDER_OPTIONS, More;
    FullSidebar => file::FULL_SIDEBAR, SidebarFull;
    RestoreSidebar => file::RESTORE_SIDEBAR, SidebarRestore;
    // Only the gallery offers these so far.
    OpenDocument => library::OPEN, OpenFile;
    Pin => library::PIN, Pin;
    Unpin => library::UNPIN, Unpin;
    FileOptions => library::FILE_OPTIONS, More;
    SwitchSpace => documents::SWITCH_SPACE, Space;
    Reconnect => tree::RECONNECT, Link;
    Git => git::TITLE, Branch;
    Commit => git::COMMIT, Check;
    Find => find::FIND, Search;
    PreviousMatch => find::PREVIOUS, ChevronUp;
    NextMatch => find::NEXT, ChevronDown;
    FileMatches => find::FILE_MATCHES, List;
    AllResults => find::ALL_RESULTS, Results;
    CloseFind => find::CLOSE, Close;
    CloseResults => find::CLOSE_RESULTS, Close;
    CloseFiles => documents::DISMISS_FILES, Close;
    WrapLines => documents::WRAP_LINES, Wrap;
    ZoomIn => documents::ZOOM_IN, ZoomIn;
    ZoomOut => documents::ZOOM_OUT, ZoomOut;
    ResetZoom => documents::RESET_ZOOM, ZoomReset;
    Light => gallery::LIGHT, Light;
    Dark => gallery::DARK, Dark;
    SaveCopy => decision::SAVE_COPY, Copy;
    RestoreCopy => decision::RESTORE, Restore;
    Retry => decision::RETRY, Retry;
    // Writing Markdown, which Pell has no controls for yet.
    Heading => markdown::HEADING, Heading;
    Bold => markdown::BOLD, Bold;
    Italic => markdown::ITALIC, Italic;
    Strike => markdown::STRIKE, Strike;
    Highlight => markdown::HIGHLIGHT, Highlight;
    Quote => markdown::QUOTE, Quote;
    List => markdown::LIST, List;
    Task => markdown::TASK, Task;
    Link => markdown::LINK, Link;
    Table => markdown::TABLE, Table;
    Columns => markdown::COLUMNS, Columns;
}

impl Tool {
    /// The tools for writing Markdown, in the order a toolbar shows them.
    pub const MARKDOWN: [Self; 11] = [
        Self::Heading,
        Self::Bold,
        Self::Italic,
        Self::Strike,
        Self::Highlight,
        Self::Quote,
        Self::List,
        Self::Task,
        Self::Link,
        Self::Table,
        Self::Columns,
    ];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_actions_keep_separate_icons() {
        assert_eq!(Tool::AllActions.label(), Tool::BackToActions.label());
        assert_eq!(Tool::AllActions.icon(), Icon::Actions);
        assert_eq!(Tool::BackToActions.icon(), Icon::Back);
        // Trying again opens the same page as Document overview does.
        assert_ne!(Tool::TryAgain.label(), Tool::Outline.label());
        assert_ne!(Tool::TryAgain.icon(), Tool::Outline.icon());
        assert_ne!(Tool::Retry.icon(), Tool::Outline.icon());
        // Replacing a file is not the same as throwing something away.
        assert_ne!(Tool::ReplaceFile.icon(), Tool::Discard.icon());
        // Only files use these. A folder has its own.
        assert_eq!(Tool::Open.icon(), Icon::OpenFile);
        assert_eq!(Tool::OpenFolder.icon(), Icon::FolderBrowse);
        assert_eq!(Tool::Files.icon(), Icon::Sidebar);
    }

    #[test]
    fn markdown_tools_can_be_told_apart() {
        for (index, tool) in Tool::MARKDOWN.into_iter().enumerate() {
            for other in &Tool::MARKDOWN[..index] {
                assert_ne!(tool.label(), other.label());
                assert_ne!(tool.icon(), other.icon());
            }
        }
        // These show the same things as they do beside files.
        assert_eq!(Tool::Link.icon(), Icon::Link);
        assert_eq!(Tool::Table.icon(), Icon::Table);
    }

    #[test]
    fn tools_have_names_and_no_icon_kept_for_later() {
        for tool in Tool::ALL {
            assert!(!tool.label().is_empty(), "{tool:?}");
            assert!(!Icon::UNUSED.contains(&tool.icon()), "{tool:?}");
        }
    }
}
