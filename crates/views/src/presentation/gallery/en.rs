pub const TITLE: &str = "Pell Gallery";
pub const CONTROLS: &str = "Controls";
pub const HELP: &str = "Tab to move focus. Press Space or Enter to activate a control.";
pub const LIGHT: &str = "Light";
pub const DARK: &str = "Dark";
pub const ISLAND: &str = "Command island";
pub const CHECKBOX: &str = "Task";
pub const TASK: &str = "Bring the film camera";
pub const DISCARD: &str = "Discard example changes";

pub mod large {
    pub const SAMPLE: &str = "Large";
    pub const CANCEL: &str = "Cancel search";
    pub const RESTART: &str = "Restart search";
    pub const RETURN_TO_TEXT: &str = "Return to text";

    pub fn raw_position(anchor: usize) -> String {
        format!("Byte offset {anchor:#06X}")
    }
}

pub mod documents {
    use super::super::documents::{DocumentId, Row, Sample};
    use super::super::find::Landmark;
    use super::super::patterns::recovery;

    const HARBOR_HEADING: &str = "Harbor walk · December 12";
    const ISLAND_HEADING: &str = "Island station · December 12";
    const SURVEY_HEADING: &str = "Winter seabird survey";

    pub fn outline(id: DocumentId) -> &'static [Landmark] {
        match id {
            DocumentId::HarborNotes => &[Landmark {
                offset: 0,
                label: HARBOR_HEADING,
            }],
            DocumentId::IslandNotes => &[Landmark {
                offset: 0,
                label: ISLAND_HEADING,
            }],
            DocumentId::Survey => &[Landmark {
                offset: 0,
                label: SURVEY_HEADING,
            }],
            _ => &[],
        }
    }

    pub const OPEN_DOCUMENTS: &str = "Open documents";
    pub fn open_documents_title(count: usize) -> String {
        format!("{OPEN_DOCUMENTS} ({count})")
    }
    pub const OPEN_TABS: &str = "Open tabs";
    pub const WORKSPACE: &str = "Workspace";
    pub const FILES: &str = "Files";
    pub fn files_title(count: usize) -> String {
        format!("{FILES} ({count})")
    }
    pub const DISMISS_FILES: &str = "Close Files";
    pub const RESIZE_FILES: &str = "Files panel width";
    pub const DISMISS_OVERFLOW: &str = "Close open documents list";
    pub const RESET: &str = "Reset documents";
    pub const EMPTY: &str = "No open documents";
    pub const DISCARD_TITLE: &str = "Close modified document?";
    pub const DISCARD_WARNING: &str = "This example document has unsaved changes.";
    pub const DISCARD_AND_CLOSE: &str = "Discard example changes and close";
    pub const RECOVERED: &str = "Recovered";
    pub const RESTORE_NOTICE: &str = "Unsaved copy · Original draft retained";
    pub const SIMULATE_RECOVERED_EDIT: &str = "Simulate edit to recovered copy";

    pub fn modified_parent(row: Row) -> String {
        if let Some(draft) = row.recovery() {
            format!("{RECOVERED} · {} · {}", draft.origin, draft.modified)
        } else {
            format!("{} · Modified", row.parent)
        }
    }

    pub fn body(id: DocumentId) -> &'static str {
        match id {
            DocumentId::HarborNotes => {
                "Harbor walk · December 12\n\nThe wind eased before sunrise. Fifteen gulls gathered on the outer breakwater and moved into the harbor as the tide turned.\n\nOn the next walk, check whether the marker beside the slipway is still visible at high water."
            }
            DocumentId::IslandNotes => {
                "Island station · December 12\n\nThe north path is passable to the first lookout. Ice covers the steps beyond the fence. Take the west route when carrying the tripod.\n\nAsk the afternoon team to check the spare battery."
            }
            DocumentId::Survey => {
                "Winter seabird survey\n\n07:40 · North point · 15 gulls and 2 cormorants\n08:05 · West inlet · 6 eiders\n08:25 · Lighthouse path · No sightings\n\nRepeat the north point count at the next low tide."
            }
            DocumentId::TideLog => {
                "Date,Time,Level (m),Direction\nDecember 12,06:15,0.42,Rising\nDecember 12,09:30,1.67,Rising\nDecember 12,12:05,1.12,Falling"
            }
            DocumentId::Checklist => {
                "Equipment for the morning count\n\n✓ Charge the field radio\n✓ Pack the tide chart\n• Dry the tripod feet\n• Replace the torch batteries"
            }
            DocumentId::Inventory => {
                "Item\tCount\tLocation\nField radio\t2\tCharging shelf\nSpare batteries\t8\tDrawer B\nRain gauge\t1\tWeather cabinet"
            }
            DocumentId::Recovered(id) => recovery::revision(id.draft(), false),
        }
    }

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
        if let Some(draft) = row.recovery() {
            format!("{title}, {RECOVERED}, {}, {}", draft.origin, draft.modified)
        } else {
            format!("{title}, {parent}")
        }
    }

    const NOTES: &str = "Field notes and observations from the December coastal survey.md";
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
    pub const STAGE_SAVES: &str = "Stage saves";
    pub const IMMEDIATE_SAVES: &str = "Use immediate saves";
    pub const SAVING_COPY: &str = "Saving copy…";
    pub const ADVANCE_EDIT: &str = "Advance edit";
    pub const FINISH_SAVE: &str = "Finish save";
    pub const GALLERY_SIMULATION: &str = "Gallery simulation";

    pub fn copy_saved(name: &str) -> String {
        format!("Copy saved as {name}.")
    }

    pub fn copy_saved_with_newer_edits(name: &str) -> String {
        format!("Copy saved as {name}. Newer edits are unsaved.")
    }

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
