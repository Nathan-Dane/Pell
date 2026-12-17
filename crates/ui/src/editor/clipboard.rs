use super::{Host, Screen, SourceInput};
use gpui::{AppContext, Context, Window};
use pell_platform::{Clipboard, ClipboardError};
use pell_views::presentation::{ClipboardCommand, ClipboardReply, ClipboardRequest};
use std::sync::Arc;

pub(super) fn shortcut(key: &str) -> Option<ClipboardCommand> {
    match key {
        "c" => Some(ClipboardCommand::Copy),
        "x" => Some(ClipboardCommand::Cut),
        "v" => Some(ClipboardCommand::Paste),
        _ => None,
    }
}

// A weak ticket prevents work queued before a focus change from starting,
// and prevents old completions from clearing a newer operation.
pub(super) struct Pending(Arc<()>);

fn exchange(clipboard: Clipboard, request: &ClipboardRequest) -> ClipboardReply {
    let write = request.write();
    match clipboard.exchange(write, request.byte_limit()) {
        Ok(value) if write.is_some() => ClipboardReply::Written(value),
        Ok(value) => ClipboardReply::Read(value),
        Err(ClipboardError::TooLarge) => ClipboardReply::TooLarge,
        Err(ClipboardError::Unavailable) => ClipboardReply::Unavailable,
        Err(ClipboardError::Failed) => ClipboardReply::Failed,
    }
}

impl Host {
    pub(super) fn clipboard(
        &mut self,
        input: &SourceInput,
        command: ClipboardCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Screen::Example(presenter) = &mut self.screen else {
            return;
        };
        if self.editor.clipboard.is_some() {
            return;
        }
        let Ok(Some(request)) = presenter.begin_clipboard(input, command) else {
            cx.notify();
            return;
        };
        let Some(clipboard) = Clipboard::for_window(window) else {
            let _ = presenter.finish_clipboard(request, ClipboardReply::Unavailable);
            cx.notify();
            return;
        };
        let pending = Pending(Arc::new(()));
        let ticket = Arc::downgrade(&pending.0);
        self.editor.clipboard = Some(pending);
        let job = cx.background_spawn(async move {
            ticket.upgrade()?;
            let reply = exchange(clipboard, &request);
            Some((ticket, request, reply))
        });
        cx.spawn_in(window, async move |host, cx| {
            let Some((ticket, request, reply)) = job.await else {
                return;
            };
            let _ = host.update_in(cx, |host, window, cx| {
                if ticket.upgrade().is_none() {
                    return;
                }
                host.editor.clipboard = None;
                let Some(before) = host.input(window) else {
                    return;
                };
                let Screen::Example(presenter) = &mut host.screen else {
                    return;
                };
                let _ = presenter.finish_clipboard(request, reply);
                host.notify_input(&before, window, cx);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retired_exchange_cannot_follow_focus_back_to_the_editor() {
        let pending = Pending(Arc::new(()));
        let ticket = Arc::downgrade(&pending.0);
        assert!(ticket.upgrade().is_some());
        drop(pending);
        let _new = Pending(Arc::new(()));
        assert!(ticket.upgrade().is_none());
    }
}
