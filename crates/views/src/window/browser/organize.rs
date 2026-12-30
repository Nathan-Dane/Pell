//! Native inline creation fields. Only the proposed name may change while a
//! field is open. A retained row key alone cannot authorize a refreshed row.
use super::{Browser, Destination, EntryKind, ListedFolder, Operation, Reason, Target};
use pell_actions::browse::{
    organize::Right,
    prepare::{CreationPin, CreationRequest, CreationSelection},
};
use std::sync::{Arc, Weak};

pub struct CreationGesture {
    visit: u32,
    listing: Weak<()>,
    right: Right,
    target: Destination<Target>,
}

impl CreationGesture {
    /// Keep this guard with the pin and recheck it immediately before commit.
    pub fn live(&self) -> bool {
        self.listing.strong_count() != 0
    }
}

pub struct CreationSelectionWork {
    gesture: CreationGesture,
    request: CreationRequest,
}

pub struct CreationSelectionReply {
    gesture: CreationGesture,
    selection: Result<CreationSelection, Reason>,
}

impl CreationSelectionWork {
    /// Run immediately on a worker, before showing the field.
    pub fn run(self) -> CreationSelectionReply {
        let Self { gesture, request } = self;
        let selection = request.pin(|| gesture.live());
        CreationSelectionReply { gesture, selection }
    }
}

/// A single field owns the evidence acquired when it opened.
pub struct CreationField {
    gesture: CreationGesture,
    selection: CreationSelection,
}

pub struct CreationPinWork {
    field: CreationField,
    name: String,
}

pub struct CreationPinReply {
    gesture: CreationGesture,
    pin: Result<CreationPin, Reason>,
}

impl CreationPinWork {
    /// Worker only. Actions checks the guard before and after inspection.
    pub fn run(self) -> CreationPinReply {
        let CreationField { gesture, selection } = self.field;
        let pin = selection.named(&self.name, || gesture.live());
        CreationPinReply { gesture, pin }
    }
}

impl Browser {
    /// Capture when opening the field, before a name is available. Duplicate
    /// takes the source file as Entry, not its containing folder.
    pub fn creation_gesture(
        &self,
        right: Right,
        target: Destination<Target>,
    ) -> Result<CreationSelectionWork, Reason> {
        let request = match (right, target) {
            (Right::NewFile, _) => CreationRequest::new_file(self.creation_folder(&target)?),
            (Right::NewFolder, _) => CreationRequest::new_folder(self.creation_folder(&target)?),
            (Right::DuplicateSaved, Destination::Entry(entry)) => {
                CreationRequest::duplicate(self.checked_item(&entry)?.listed())?
            }
            _ => return Err(Reason::Unsupported),
        };
        let gesture = CreationGesture {
            visit: self.visit_id.ok_or(Reason::Stale)?,
            listing: Arc::downgrade(&self.listing_generation),
            right,
            target,
        };
        Ok(CreationSelectionWork { gesture, request })
    }

    pub fn deliver_creation_selection(
        &mut self,
        reply: CreationSelectionReply,
    ) -> Result<CreationField, Reason> {
        if !self.accepts_creation(&reply.gesture) {
            self.release(reply);
            return Err(Reason::Stale);
        }
        Ok(CreationField {
            gesture: reply.gesture,
            selection: reply.selection?,
        })
    }

    fn check_creation_target(
        &self,
        right: Right,
        target: &Destination<Target>,
    ) -> Result<(), Reason> {
        match (right, target) {
            (Right::NewFile | Right::NewFolder, _) => {
                self.destination_folder(target)?;
                Ok(())
            }
            (Right::DuplicateSaved, Destination::Entry(entry))
                if self.checked_item(entry)?.kind() == EntryKind::File =>
            {
                Ok(())
            }
            _ => Err(Reason::Unsupported),
        }
    }

    fn accepts_creation(&self, gesture: &CreationGesture) -> bool {
        self.visit_id == Some(gesture.visit)
            && gesture.live()
            && self
                .check_creation_target(gesture.right, &gesture.target)
                .is_ok()
    }

    fn creation_folder(&self, at: &Destination<Target>) -> Result<ListedFolder, Reason> {
        let tree = self.tree.as_ref().ok_or(Reason::Stale)?;
        match at {
            Destination::Root => Ok(tree.root().folder()),
            Destination::Current => tree.folder_path(tree.base).cloned().ok_or(Reason::Stale),
            Destination::Entry(entry) => self
                .checked_item(entry)?
                .folder()
                .ok_or(Reason::Unsupported),
            Destination::Folder(_) => Err(Reason::Stale),
        }
    }

    /// Submit once, keeping the original selection through worker delivery.
    pub fn creation_request(
        &mut self,
        field: CreationField,
        operation: &Operation<Target>,
    ) -> Result<CreationPinWork, Reason> {
        match self.creation_name(&field.gesture, operation) {
            Ok(name) => Ok(CreationPinWork {
                field,
                name: name.to_owned(),
            }),
            Err(reason) => {
                self.release(field);
                Err(reason)
            }
        }
    }

    fn creation_name<'a>(
        &self,
        gesture: &CreationGesture,
        operation: &'a Operation<Target>,
    ) -> Result<&'a str, Reason> {
        if !self.accepts_creation(gesture) {
            return Err(Reason::Stale);
        }
        if gesture.right != operation.right() {
            return Err(Reason::Denied);
        }
        let (target, name) = match operation {
            Operation::NewFile { at, name } | Operation::NewFolder { at, name } => (*at, name),
            Operation::Duplicate { entry, name } => (Destination::Entry(*entry), name),
            _ => return Err(Reason::Unsupported),
        };
        if gesture.target != target {
            return Err(Reason::Stale);
        }
        self.check(operation)?;
        Ok(name)
    }

    pub fn deliver_creation_pin(
        &mut self,
        reply: CreationPinReply,
    ) -> Result<(CreationGesture, CreationPin), Reason> {
        if !self.accepts_creation(&reply.gesture) {
            self.release(reply);
            return Err(Reason::Stale);
        }
        Ok((reply.gesture, reply.pin?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pell_actions::browse::{BrowseFiles, FixtureEntry, FixtureFolder};
    use std::ffi::OsStr;

    fn settle(browser: &mut Browser) {
        while let Some(work) = browser.next_work() {
            browser.deliver(work.run());
        }
    }

    fn fixture() -> Browser {
        let mut browser = Browser::new(BrowseFiles::fixture(|_| {
            Ok(FixtureFolder::new(
                [("Archive", EntryKind::Folder), ("note.md", EntryKind::File)]
                    .into_iter()
                    .map(|(name, kind)| {
                        Ok(FixtureEntry {
                            name: name.into(),
                            kind,
                        })
                    }),
            ))
        }));
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some("/Engadin".into())));
        settle(&mut browser);
        browser
    }

    fn new_file(at: Destination<Target>) -> Operation<Target> {
        Operation::NewFile {
            at,
            name: "draft.md".into(),
        }
    }

    #[test]
    fn field_cannot_change_right_browser_or_destination() {
        let browser = fixture();
        let other = fixture();
        let at = Destination::Current;
        let work = browser.creation_gesture(Right::NewFile, at).expect("field");
        assert!(matches!(
            browser.creation_name(
                &work.gesture,
                &Operation::NewFolder {
                    at,
                    name: "Drafts".into()
                }
            ),
            Err(Reason::Denied)
        ));
        assert!(matches!(
            other.creation_name(&work.gesture, &new_file(at)),
            Err(Reason::Stale)
        ));
        let foreign = other.row(0).expect("folder").target;
        assert!(matches!(
            browser.creation_gesture(Right::NewFile, Destination::Entry(foreign)),
            Err(Reason::Stale)
        ));
        assert!(matches!(
            browser.creation_name(
                &work.gesture,
                &Operation::NewFile {
                    at,
                    name: "note.md".into()
                }
            ),
            Err(Reason::Exists)
        ));
        assert!(matches!(
            browser.creation_name(&work.gesture, &new_file(Destination::Root)),
            Err(Reason::Stale)
        ));
    }

    #[test]
    fn child_fields_prepare_the_checked_kind_and_reject_a_folder_as_a_copy_source() {
        let browser = fixture();
        let at = Destination::Entry(browser.row(0).expect("folder").target);
        assert!(matches!(
            browser.creation_gesture(Right::DuplicateSaved, at),
            Err(Reason::Unsupported)
        ));
        for operation in [
            new_file(at),
            Operation::NewFolder {
                at,
                name: "Drafts".into(),
            },
        ] {
            let field = browser
                .creation_gesture(operation.right(), at)
                .expect("field");
            assert!(browser.creation_name(&field.gesture, &operation).is_ok());
        }
    }

    #[test]
    fn nested_current_and_picked_root_stay_distinct_and_back_retires_both_fields() {
        let mut browser = fixture();
        let folder = browser.row(0).expect("folder").target;
        let at = Destination::Entry(folder);
        let before = browser
            .creation_gesture(Right::NewFolder, at)
            .expect("folder field");
        assert_eq!(
            browser.creation_folder(&at).expect("folder").components(),
            [OsStr::new("Archive")]
        );
        assert!(browser.enter(&folder));
        settle(&mut browser);
        let current = Destination::Current;
        let nested = browser
            .creation_gesture(Right::NewFile, current)
            .expect("nested field");
        assert_eq!(
            browser
                .creation_folder(&current)
                .expect("current")
                .components(),
            [OsStr::new("Archive")]
        );
        assert!(
            browser
                .creation_folder(&Destination::Root)
                .expect("root")
                .components()
                .is_empty()
        );
        assert!(browser.back());
        settle(&mut browser);
        assert_eq!(browser.row(0).expect("restored").target, folder);
        assert!(!before.gesture.live());
        assert!(!nested.gesture.live());
        assert!(matches!(
            browser.deliver_creation_selection(nested.run()),
            Err(Reason::Stale)
        ));
    }

    #[test]
    fn refresh_retires_duplicate_before_work_and_before_delivery_even_with_the_same_row() {
        let mut browser = fixture();
        let entry = browser.row(1).expect("file").target;
        let field = || {
            browser
                .creation_gesture(Right::DuplicateSaved, Destination::Entry(entry))
                .expect("duplicate")
        };
        let queued = field();
        let reply = field().run();
        assert!(reply.gesture.live());
        assert!(matches!(&reply.selection, Err(Reason::Unsupported)));
        browser.refresh();
        assert!(matches!(queued.run().selection, Err(Reason::Stale)));
        let during = browser
            .creation_gesture(Right::DuplicateSaved, Destination::Entry(entry))
            .expect("pending refresh");
        settle(&mut browser);
        assert_eq!(browser.row(1).expect("refreshed").target, entry);
        assert!(!during.gesture.live());
        assert!(matches!(
            browser.deliver_creation_selection(reply),
            Err(Reason::Stale)
        ));
        settle(&mut browser);
    }

    #[test]
    fn native_field_keeps_its_pin_through_naming_and_rechecks_delivery() -> std::io::Result<()> {
        use std::fs;
        let dir = std::env::temp_dir().join(format!(
            "pell-field-{}-{}",
            std::process::id(),
            super::super::mint()
        ));
        fs::create_dir(&dir)?;
        let mut browser = Browser::default();
        let picker = browser.begin_choice();
        assert!(browser.finish_choice(picker, Some(dir.canonicalize()?)));
        settle(&mut browser);
        let at = Destination::Current;
        let open = |browser: &mut Browser| {
            let work = browser
                .creation_gesture(Right::NewFile, at)
                .expect("selection");
            browser
                .deliver_creation_selection(work.run())
                .expect("field")
        };
        let wrong = open(&mut browser);
        assert!(matches!(
            browser.creation_request(
                wrong,
                &Operation::NewFolder {
                    at,
                    name: "Drafts".into()
                }
            ),
            Err(Reason::Denied)
        ));
        let field = open(&mut browser);
        let reply = browser
            .creation_request(field, &new_file(at))
            .expect("name")
            .run();
        let (gesture, pin) = browser.deliver_creation_pin(reply).expect("pin");
        assert!(gesture.live());
        drop(pin);
        let field = open(&mut browser);
        let late = browser
            .creation_request(field, &new_file(at))
            .expect("name")
            .run();
        assert!(late.pin.is_ok());
        let field = open(&mut browser);
        let queued = browser
            .creation_request(field, &new_file(at))
            .expect("queued");
        let stale = open(&mut browser);
        browser.refresh();
        assert!(matches!(queued.run().pin, Err(Reason::Stale)));
        assert!(!gesture.live());
        assert!(matches!(
            browser.creation_request(stale, &new_file(at)),
            Err(Reason::Stale)
        ));
        assert!(matches!(
            browser.deliver_creation_pin(late),
            Err(Reason::Stale)
        ));
        settle(&mut browser);
        drop(browser);
        // Only an empty fixture directory can be removed. No operation committed.
        fs::remove_dir(dir)
    }
}
