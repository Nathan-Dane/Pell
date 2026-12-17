use super::{Host, Screen, SourceInput};
use gpui::{ClipboardEntry, ClipboardItem, Context, Window};
use pell_views::presentation::{ClipboardCommand, ClipboardEffect};

pub(super) fn shortcut(key: &str) -> Option<ClipboardCommand> {
    match key {
        "c" => Some(ClipboardCommand::Copy),
        "x" => Some(ClipboardCommand::Cut),
        "v" => Some(ClipboardCommand::Paste),
        _ => None,
    }
}

fn plain_text(mut item: ClipboardItem) -> Option<String> {
    // ClipboardItem::text concatenates entries and can stringify file paths.
    if item.entries.len() != 1 {
        return None;
    }
    match item.entries.pop()? {
        ClipboardEntry::String(value) => Some(value.text),
        _ => None,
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
        let _ = presenter.source_clipboard(input, command, |effect| {
            if let ClipboardEffect::WriteAndRead(text) = effect {
                // GPUI on Windows normalizes CRLF to LF on readback.
                if cfg!(windows) && text.contains("\r\n") {
                    return None;
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
            }
            let item = cx.read_from_clipboard()?;
            if !self.editor.active(window) {
                return None;
            }
            plain_text(item)
        });
        self.notify_input(input, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::ExternalPaths;

    #[test]
    fn only_a_single_string_is_plain_text() {
        let item = ClipboardItem::new_string("🌱".into());
        assert_eq!(plain_text(item.clone()).as_deref(), Some("🌱"));
        let path = std::path::PathBuf::from("example.txt");
        let paths = ExternalPaths([path].into_iter().collect());
        let files = ClipboardEntry::ExternalPaths(paths);
        assert!(plain_text(files.clone().into()).is_none());
        let mut mixed = item.clone();
        mixed.entries.push(files);
        assert!(plain_text(mixed).is_none());
        let mut multiple = item;
        multiple.entries.push(String::from("other").into());
        assert!(plain_text(multiple).is_none());
    }
}
