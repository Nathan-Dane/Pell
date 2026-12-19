pub const TITLE: &str = "Pell Gallery";
pub const CONTROLS: &str = "Controls";
pub const HELP: &str = "Tab to move focus. Press Space or Enter to activate a control.";
pub const LIGHT: &str = "Light";
pub const DARK: &str = "Dark";
pub const ISLAND: &str = "Command island";
pub const CHECKBOX: &str = "Task";
pub const TASK: &str = "Bring the film camera";
pub const DISCARD: &str = "Discard example changes";

pub mod documents {
    use super::super::documents::{DocumentId, Row, Sample};

    pub const OPEN_DOCUMENTS: &str = "Open documents";
    pub const EMPTY: &str = "No open documents";
    pub const DISCARD_WARNING: &str = "This example document has unsaved changes.";
    pub const DISCARD_AND_CLOSE: &str = "Discard example changes and close";

    pub fn sample_label(sample: Sample) -> &'static str {
        match sample {
            Sample::Single => "One document",
            Sample::Many => "Many documents",
        }
    }

    pub fn row_name(row: Row) -> String {
        let target = target_name(row);
        if row.modified {
            format!("{target}, modified")
        } else {
            target
        }
    }

    pub fn close_label(row: Row) -> String {
        format!("Close {}", target_name(row))
    }

    pub fn move_earlier_label(row: Row) -> String {
        format!("Move {} earlier", target_name(row))
    }

    pub fn move_later_label(row: Row) -> String {
        format!("Move {} later", target_name(row))
    }

    fn target_name(row: Row) -> String {
        let Row { title, parent, .. } = row;
        format!("{title}, {parent}")
    }

    const NOTES: &str = "Field notes.md";
    const HARBOR: &str = "Harbor station";
    const ISLAND: &str = "Island station";

    pub const ROWS: [Row; 6] = [
        Row {
            id: DocumentId::HarborNotes,
            title: NOTES,
            parent: HARBOR,
            modified: false,
        },
        Row {
            id: DocumentId::IslandNotes,
            title: NOTES,
            parent: ISLAND,
            modified: true,
        },
        Row {
            id: DocumentId::Survey,
            title: "North shore field notes and observations from the winter seabird survey.md",
            parent: ISLAND,
            modified: false,
        },
        Row {
            id: DocumentId::TideLog,
            title: "December tide log.csv",
            parent: HARBOR,
            modified: false,
        },
        Row {
            id: DocumentId::Checklist,
            title: "Equipment checklist.md",
            parent: HARBOR,
            modified: true,
        },
        Row {
            id: DocumentId::Inventory,
            title: "Island station winter equipment and supplies inventory.tsv",
            parent: ISLAND,
            modified: false,
        },
    ];
}

pub mod patterns {
    use super::super::patterns::{DraftId, RecoveryDraft, Sample};

    pub fn launcher(sample: Sample) -> &'static str {
        match sample {
            Sample::Conflict => "File conflict",
            Sample::SaveFailed => "Save As failure",
            Sample::Recovery => "Recover drafts",
            Sample::Empty => "No drafts",
            Sample::Unreadable => "Unreadable draft",
        }
    }

    pub const NAME: &str =
        "North shore field notes and observations from the winter seabird survey.md";
    pub const DRAFTS: [RecoveryDraft; 3] = [
        RecoveryDraft {
            id: DraftId::Harbor,
            name: NAME,
            origin: "Harbor station",
            modified: "Modified December 8, 09:42",
        },
        RecoveryDraft {
            id: DraftId::Island,
            name: NAME,
            origin: "Island station",
            modified: "Modified December 8, 08:15",
        },
        RecoveryDraft {
            id: DraftId::Untitled,
            name: "Untitled",
            origin: "Never saved",
            modified: "Modified December 7, 17:20",
        },
    ];

    pub const UNSAVED: &str =
        "The file changed on disk. Your note has unsaved edits. Save a copy to keep both versions.";
    pub const COMPARE: &str = "Compare";
    pub const DISK: &str = "On disk · Modified December 8, 09:40 · Twelve gulls";
    pub const NOTE: &str = "Unsaved note · Edited December 8, 09:42 · Fifteen gulls";
    pub const SAVE_COPY: &str = "Save a copy…";
    pub const SAVE_FAILED: &str =
        "Could not save a copy. The folder is read-only. Your edits are still here.";
    pub const RETRY: &str = "Retry";
    pub const RETRY_SAVE: &str = "Retry saving a copy";
    pub const KEEP_EDITING: &str = "Cancel and keep editing";
    pub const BACK: &str = "Back";
    pub const RECOVERY: &str = "Draft recovery";
    pub const DRAFTS_NOTICE: &str =
        "Restore a draft as a new copy. The original file stays unchanged.";
    pub const EMPTY: &str = "There are no drafts to recover.";
    pub const NONE_READABLE: &str = "No other drafts are available.";
    pub const UNREADABLE: &str = "Could not read the lighthouse draft. It is still in recovery.";
    pub const RETRY_READ: &str = "Retry reading the lighthouse draft";
    pub const RESTORE: &str = "Restore as copy";
    pub const RESTORED: &str = "Restored as an unsaved copy";
    pub const COPY_NOTICE: &str = "The original draft is still available in recovery.";
    pub const DISCARD_TITLE: &str = "Discard this recovery draft?";
    pub const DISCARD_WARNING: &str =
        "This removes the draft from recovery. The original file stays unchanged.";
    pub const DISCARD: &str = "Discard…";
    pub const DONE: &str = "Done";
    pub const CLOSE: &str = "Close";

    pub fn draft_action(label: &str, draft: RecoveryDraft) -> String {
        format!(
            "{label} — {}, {}, {}",
            draft.name, draft.origin, draft.modified
        )
    }
}
