//! The names of Pell's icons. Definitions of tools, files and states refer to
//! these. The kit draws them, and nothing here knows what they look like.

macro_rules! icons {
    ($($(#[$note:meta])* $name:ident,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($(#[$note])* $name,)+
        }

        impl Icon {
            pub const ALL: &[Self] = &[$(Self::$name,)+];
        }
    };
}

icons! {
    // Files and navigation.
    Sidebar,
    SidebarFull,
    SidebarRestore,
    Folder,
    FolderOpen,
    FolderBrowse,
    FolderEnter,
    FolderWarning,
    FolderNew,
    Search,
    Sort,
    Link,
    Unavailable,
    MoveTo,
    CopyPath,
    CopyRelativePath,
    Reveal,
    CollapseAll,
    ShowInFiles,
    // Kinds of file.
    File,
    FileOther,
    Table,
    Data,
    Log,
    Config,
    Code,
    Image,
    // A file's commands and states.
    NewNote,
    OpenFile,
    Save,
    SaveAs,
    FileDetails,
    FileMarked,
    FileChanged,
    FileMissing,
    Copy,
    Replace,
    Lock,
    Disk,
    // Text and its views.
    Undo,
    Redo,
    Edit,
    EditCopy,
    Source,
    NoteView,
    Outline,
    TextDetails,
    Wrap,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Results,
    // Table tools.
    HeaderRow,
    PinColumns,
    TotalRow,
    CompactSpacing,
    SortRows,
    SortAscending,
    SortDescending,
    Filter,
    RowsAndColumns,
    CellCut,
    CellCopy,
    CellPaste,
    CellClear,
    AddAbove,
    AddBelow,
    AddLeft,
    AddRight,
    TableDelete,
    RenameColumn,
    ColumnSort,
    ColumnWidth,
    FitColumn,
    ResetWidth,
    FileOrder,
    OrderUp,
    OrderDown,
    Narrower,
    Wider,
    // What can be written in Markdown.
    Heading,
    Bold,
    Italic,
    Strike,
    Highlight,
    Quote,
    List,
    Task,
    Columns,
    // Places in the window.
    Actions,
    Tabs,
    Recent,
    Back,
    More,
    Pin,
    Unpin,
    Light,
    Dark,
    Home,
    Space,
    Branch,
    Settings,
    Permission,
    // Decisions and status.
    Trash,
    Leave,
    Warning,
    Info,
    Saved,
    Compare,
    Restore,
    Reset,
    Retry,
    Loading,
    // Small controls.
    ChevronDown,
    ChevronUp,
    ChevronRight,
    ChevronLeft,
    Close,
    Check,
    Plus,
    Minus,
    /// Unsaved edits, beside a name.
    Dot,
    Attention,
    Selection,
}

impl Icon {
    /// Drawn and tested, but for features Pell does not have. No control may
    /// show one until its feature exists.
    pub const UNUSED: [Self; 11] = [
        Self::Home,
        Self::FolderNew,
        Self::Permission,
        Self::Image,
        Self::Attention,
        Self::MoveTo,
        Self::CopyPath,
        Self::CopyRelativePath,
        Self::Reveal,
        Self::CollapseAll,
        Self::ShowInFiles,
    ];
}
