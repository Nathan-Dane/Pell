use super::WindowSessions;
use crate::{
    operations::{FileError, OpenResult, OpenWork},
    presentation::sidebar::{FolderState, Target},
};
use pell_actions::command::{
    FilesPort, ListedOpen, ListedPage, ListedRow, OpenFailure, OpenRequest,
};

/// Each entry occupies a workspace read slot until final delivery.
pub(super) struct Pending {
    request: OpenRequest,
    target: Target,
    work: Option<OpenWork>,
}

struct Port<'a>(&'a mut WindowSessions);

impl WindowSessions {
    pub fn files_port(
        &mut self,
    ) -> impl FilesPort<Target = Target, FolderState = FolderState> + '_ {
        Port(self)
    }

    /// Take after starting an open. Execute off-thread.
    pub fn take_listed_work(&mut self) -> Option<OpenWork> {
        if self.is_terminal() {
            return None;
        }
        self.listed.iter_mut().find_map(|job| job.work.take())
    }

    /// After window close abandons the reads, only dispatched work (including
    /// ownership retries) still has a worker to release its slot.
    pub(crate) fn retire_queued_listed_reads(&mut self) {
        for job in self.listed.extract_if(.., |job| job.work.is_some()) {
            let retired = self.workspace.resolve_open(job.request.id, false);
            debug_assert!(retired.is_none());
            job.request.finish(Err(OpenFailure::Cancelled));
        }
    }

    /// Keep native replies and retries on their usual host path. A terminal
    /// port result is installed here, so there is no second host action.
    pub(crate) fn route_listed(&mut self, id: u64, result: OpenResult) -> OpenResult {
        let Some(index) = self.listed.iter().position(|job| job.request.id == id) else {
            return result;
        };
        let outcome = match result {
            OpenResult::Retry(_) => return result,
            OpenResult::Ignore => Err(OpenFailure::Cancelled),
            OpenResult::Failed(_, error) => Err(failure(error)),
            OpenResult::Opened(item, _) => Ok(ListedOpen {
                open: self.add_background(item.into()),
                already_open: false,
            }),
            OpenResult::Activate(open, _) => Ok(ListedOpen {
                open,
                already_open: true,
            }),
        };
        let job = self.listed.swap_remove(index);
        if let Ok(opened) = outcome {
            self.browser_mut().mark_open(&job.target, opened.open);
        }
        job.request.finish(outcome);
        OpenResult::Ignore
    }
}

impl FilesPort for Port<'_> {
    type Target = Target;
    type FolderState = FolderState;

    fn visit(&self) -> Option<u32> {
        self.0.browser().visit_id()
    }

    fn list(&self, range: std::ops::Range<usize>) -> ListedPage<Target, FolderState> {
        let browser = self.0.browser();
        let next_offset = (range.end < browser.count()).then_some(range.end);
        let rows = browser
            .current_rows(range)
            .map(|row| ListedRow {
                id: row.target.key().id(),
                target: row.target,
                name: row.label.into(),
                kind: row.kind,
                folder: row.state,
            })
            .collect();
        ListedPage { rows, next_offset }
    }

    fn start(&mut self, target: Target) -> Result<OpenRequest, OpenFailure> {
        if self.0.browser().resolve_file(&target).is_none() || self.0.is_terminal() {
            return Err(OpenFailure::Stale);
        }
        // Native read reservation can retire a close check or a recovery wait.
        if self.0.checking_close() || self.0.workspace.is_closing() {
            return Err(OpenFailure::Busy);
        }
        let work = self.0.start_listed_open(&target, false).map_err(failure)?;
        let request = OpenRequest::new(work.generation());
        self.0.listed.push(Pending {
            request: request.clone(),
            target,
            work: Some(work),
        });
        Ok(request)
    }
}

fn failure(error: FileError) -> OpenFailure {
    match error {
        FileError::Busy => OpenFailure::Busy,
        FileError::Stale => OpenFailure::Stale,
        FileError::Gone => OpenFailure::Gone,
        FileError::EarlierVersion => OpenFailure::EarlierVersion,
        FileError::Ambiguous => OpenFailure::Ambiguous,
        FileError::Unverified => OpenFailure::Unverified,
        FileError::UnsupportedFile => OpenFailure::Unsupported,
        FileError::ChangedWhileOpening => OpenFailure::Changed,
        FileError::Read => OpenFailure::Read,
        _ => OpenFailure::Unavailable,
    }
}
