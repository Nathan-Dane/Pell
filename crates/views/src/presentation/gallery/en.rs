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
    use super::super::patterns::RecoveryDraft;

    const HARBOR_HEADING: &str = "Harbor walk · December 12";
    const ISLAND_HEADING: &str = "Island station · December 12";
    const SURVEY: &str = concat!(
        "Winter seabird survey\n\n",
        "07:40 · North point · 15 gulls and 2 cormorants\n",
        "08:05 · West inlet · 6 eiders\n",
        "08:25 · Lighthouse path · No sightings\n\n",
        "North point\n\n",
        "The count began at first light with a clear view across the harbor. ",
        "Most of the gulls stood on the outer rocks, facing the wind.\n\n",
        "Gulls\n\n",
        "Thirteen adults and two young birds. They left the rocks together when ",
        "the ferry passed and came back within ten minutes.\n\n",
        "Cormorants\n\n",
        "Both birds dried their wings on the marker beside the slipway. ",
        "Neither one dived while the tide was falling.\n\n",
        "West inlet\n\n",
        "Six eiders kept close to the shore, where the water was calm. ",
        "Ice along the edge made the last stretch of the path slow.\n\n",
        "Lighthouse path\n\n",
        "No birds in twenty minutes. Fog hid the far end of the path, so the ",
        "count there is less certain than the others.\n\n",
        "Next count\n\n",
        "Repeat the north point count at the next low tide. ",
        "Bring the spare battery and start from the west side."
    );

    const SURVEY_OUTLINE: [Landmark; 7] = [
        heading(SURVEY, "Winter seabird survey", 1),
        heading(SURVEY, "North point", 2),
        heading(SURVEY, "Gulls", 3),
        heading(SURVEY, "Cormorants", 3),
        heading(SURVEY, "West inlet", 2),
        heading(SURVEY, "Lighthouse path", 2),
        heading(SURVEY, "Next count", 2),
    ];

    /// Find a heading that has a line of its own.
    const fn heading(text: &str, label: &'static str, depth: usize) -> Landmark {
        let (text, line) = (text.as_bytes(), label.as_bytes());
        let mut offset = 0;
        while offset + line.len() < text.len() {
            let starts = offset == 0 || text[offset - 1] == b'\n';
            if starts && text[offset + line.len()] == b'\n' {
                let mut same = 0;
                while same < line.len() && text[offset + same] == line[same] {
                    same += 1;
                }
                if same == line.len() {
                    return Landmark {
                        offset,
                        label,
                        depth,
                    };
                }
            }
            offset += 1;
        }
        panic!("a sample heading is not in its text")
    }

    pub fn outline(id: DocumentId) -> &'static [Landmark] {
        match id {
            DocumentId::HarborNotes => &[Landmark {
                offset: 0,
                label: HARBOR_HEADING,
                depth: 1,
            }],
            DocumentId::IslandNotes => &[Landmark {
                offset: 0,
                label: ISLAND_HEADING,
                depth: 1,
            }],
            DocumentId::Survey => &SURVEY_OUTLINE,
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
    pub const EMPTY: &str = "No open documents";
    pub const DISCARD_TITLE: &str = "Close modified document?";
    pub const DISCARD_WARNING: &str = "This example document has unsaved changes.";
    pub const DISCARD_AND_CLOSE: &str = "Discard example changes and close";
    pub const RECOVERED: &str = "Recovered";
    pub const RESTORE_NOTICE: &str = "Unsaved copy · Original draft retained";
    pub const SIMULATE_RECOVERED_EDIT: &str = "Simulate edit to recovered copy";

    /// The first copy of a name goes without a number, as the first note does.
    pub fn recovered(copy: u32) -> String {
        if copy == 1 {
            RECOVERED.to_owned()
        } else {
            format!("{RECOVERED} {copy}")
        }
    }

    fn recovery(row: Row) -> Option<(String, RecoveryDraft)> {
        let DocumentId::Recovered(id) = row.id else {
            return None;
        };
        Some((recovered(id.copy()), row.recovery()?))
    }

    pub fn modified_parent(row: Row) -> String {
        if let Some((copy, draft)) = recovery(row) {
            format!("{copy} · {} · {}", draft.origin, draft.modified)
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
            DocumentId::Survey => SURVEY,
            DocumentId::TideLog => {
                "Date,Time,Level (m),Direction\nDecember 12,06:15,0.42,Rising\nDecember 12,09:30,1.67,Rising\nDecember 12,12:05,1.12,Falling"
            }
            DocumentId::Checklist => {
                "Equipment for the morning count\n\n✓ Charge the field radio\n✓ Pack the tide chart\n• Dry the tripod feet\n• Replace the torch batteries"
            }
            DocumentId::Inventory => {
                "Item\tCount\tLocation\nField radio\t2\tCharging shelf\nSpare batteries\t8\tDrawer B\nRain gauge\t1\tWeather cabinet"
            }
            DocumentId::Recovered(id) => id.text(false),
            DocumentId::Untitled(_) => {
                "New note\n\nThis sample note exists only while the gallery is open."
            }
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
        let (title, parent) = (row.name(), row.parent);
        if let Some((copy, draft)) = recovery(row) {
            format!("{title}, {copy}, {}, {}", draft.origin, draft.modified)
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
