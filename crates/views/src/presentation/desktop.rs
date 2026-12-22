//! Source outline labels and their UTF-8 navigation targets.
use super::{
    Affinity, Anchor, Model, Presenter, Rejection, Selection, SourceBinding, SourceCapture,
};
use pell_actions::SavedText;

#[cfg(test)]
mod tests;

/// Committed source reader. Move to the analysis thread and drop promptly on
/// cancellation so its document resource reservation becomes available again.
pub struct OutlineSnapshot {
    binding: SourceBinding,
    text: SavedText,
}

impl Presenter {
    /// Capture without projecting text. Preedit is excluded. Busy means the
    /// application cannot currently retain another snapshot.
    pub fn outline_snapshot(&self) -> Result<OutlineSnapshot, Rejection> {
        let Model::Editor(editor) = &self.0 else {
            return Err(Rejection::Stale);
        };
        let source = self.source_capture().ok_or(Rejection::Stale)?;
        Ok(OutlineSnapshot {
            binding: source.binding(),
            text: editor.session.actions.capture()?,
        })
    }
}

/// Both limits apply independently. A label keeps the longest complete UTF-8
/// prefix within its byte limit, which can be empty for small budgets.
#[derive(Clone, Copy)]
pub struct OutlineLimits {
    pub max_headings: usize,
    pub max_label_bytes: usize,
}

/// A result belongs to one source binding and revision, including when empty.
pub struct Outline {
    binding: SourceBinding,
    headings: Vec<Heading>,
    omitted: bool,
}

impl Outline {
    /// Compare with a fresh source capture before publishing a late result.
    pub fn matches(&self, source: &SourceCapture) -> bool {
        self.binding.same_binding(source.binding())
            && self.binding.snapshot() == source.binding().snapshot()
    }

    pub fn headings(&self) -> &[Heading] {
        &self.headings
    }

    /// At least one heading beyond the row limit was found.
    pub fn omitted_headings(&self) -> bool {
        self.omitted
    }

    /// Resolve a row only against the result that displayed it. Capture input
    /// at activation so intervening selection changes need no new analysis.
    pub fn jump(
        &self,
        row: usize,
        presenter: &mut Presenter,
        source: &SourceCapture,
    ) -> Result<(), Rejection> {
        if !self.matches(source) || source.is_marked() {
            return Err(Rejection::Stale);
        }
        let heading = self.headings.get(row).ok_or(Rejection::InvalidRange)?;
        let editor = presenter.checked_editor(source)?;
        editor.pane.source.select(
            &editor.session.actions,
            Selection::caret(Anchor {
                byte: heading.byte,
                affinity: Affinity::After,
            }),
        )?;
        // Retire queued input without clearing an outstanding refusal.
        editor.pane.refresh_target();
        Ok(())
    }
}

/// A heading starts at the first hash in committed UTF-8 bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Heading {
    pub byte: usize,
    pub depth: usize,
    pub label: String,
    pub truncated: bool,
}

impl OutlineSnapshot {
    /// Scan off the input path. Poll even within a single long line or storage
    /// chunk. Cancellation returns None and never publishes partial results.
    pub fn scan(
        self,
        limits: OutlineLimits,
        cancelled: impl FnMut() -> bool,
    ) -> Result<Option<Outline>, Rejection> {
        let text = self.text.content();
        let chunks = text.chunks(0..text.len_bytes())?;
        let Some((headings, omitted)) = scan(chunks, limits, cancelled) else {
            return Ok(None);
        };
        Ok(Some(Outline {
            binding: self.binding,
            headings,
            omitted,
        }))
    }
}

// One line needs only a prefix state and the trimmed label's byte range.
// Reject an invalid prefix permanently until the next LF.
#[derive(Default)]
struct Line {
    depth: usize,
    separated: bool,
    rejected: bool,
    start: Option<usize>,
    end: usize,
}

impl Line {
    fn push(&mut self, byte: usize, ch: char) {
        if self.rejected {
            return;
        }
        if !self.separated {
            match ch {
                '#' if self.depth < 6 => self.depth += 1,
                ' ' if self.depth > 0 => self.separated = true,
                _ => self.rejected = true,
            }
        } else if !ch.is_whitespace() {
            self.start.get_or_insert(byte);
            self.end = byte + ch.len_utf8();
        }
    }
}

fn scan<'a>(
    chunks: impl Iterator<Item = &'a str>,
    limits: OutlineLimits,
    mut cancelled: impl FnMut() -> bool,
) -> Option<(Vec<Heading>, bool)> {
    let mut headings = Vec::new();
    let mut line = Line::default();
    let mut label = String::new();
    let mut byte = 0;
    let mut line_start = 0;
    // A final synthetic LF flushes an unterminated heading.
    let chars = chunks.flat_map(str::chars).chain(['\n']);
    for (index, ch) in chars.enumerate() {
        if index.is_multiple_of(1024) && cancelled() {
            return None;
        }
        if ch == '\n' {
            if let Some(start) = line.start {
                let len = line.end - start;
                label.truncate(len);
                headings.push(Heading {
                    byte: line_start,
                    depth: line.depth,
                    truncated: label.len() < len,
                    label: std::mem::take(&mut label),
                });
            }
            line = Line::default();
            line_start = byte + 1;
        } else {
            line.push(byte, ch);
            if let Some(start) = line.start {
                if headings.len() == limits.max_headings {
                    return (!cancelled()).then_some((headings, true));
                }
                if byte - start + ch.len_utf8() <= limits.max_label_bytes {
                    label.push(ch);
                }
            }
        }
        byte += ch.len_utf8();
    }
    (!cancelled()).then_some((headings, false))
}

/// Borrow labels from an already projected source for synchronous display.
pub fn headings(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut offset = 0;
    text.split_inclusive('\n').filter_map(move |text| {
        let start = offset;
        offset += text.len();
        let mut line = Line::default();
        for (byte, ch) in text.char_indices() {
            line.push(byte, ch);
            if line.rejected {
                return None;
            }
        }
        Some((start, &text[line.start?..line.end]))
    })
}

#[test]
fn outline_keeps_native_newlines_and_utf8_offsets() {
    let src = "# Ø\r\nnot a heading\n## Second\n#tag\n";
    assert_eq!(
        headings(src).collect::<Vec<_>>(),
        vec![(0, "Ø"), (src.find("##").expect("heading"), "Second")]
    );
}
