use super::{Editor, Model, Presenter, Range, Rejection, SourceCapture};

/// A read-only slice of the source including transient preedit. All offsets
/// are absolute in that projection. Selection and mark extend beyond the
/// window when necessary. Only the original capture can target a command.
#[derive(Debug, Eq, PartialEq)]
pub struct SourceWindow {
    pub text: String,
    pub byte_range: Range<usize>,
    pub utf16_range: Range<usize>,
    pub total_bytes: usize,
    pub total_utf16: usize,
    pub anchor_utf16: usize,
    pub head_utf16: usize,
    pub marked_utf16: Option<Range<usize>>,
}

impl Presenter {
    fn source_editor(&self, input: &SourceCapture) -> Result<&Editor, Rejection> {
        let Model::Editor(editor) = &self.0 else {
            return Err(Rejection::Stale);
        };
        editor.check_target(&input.target)?;
        Ok(editor)
    }

    /// Convert an absolute projected byte boundary to UTF-16, including preedit.
    /// Reject stale captures, scalar interiors and offsets past the projected end.
    pub fn source_utf16_offset(
        &self,
        input: &SourceCapture,
        byte: usize,
    ) -> Result<usize, Rejection> {
        let editor = self.source_editor(input)?;
        let content = editor.session.actions.document().content();
        let Some((covered, mark)) = &input.mark else {
            return content.byte_to_utf16(byte);
        };
        if byte <= covered.start {
            return content.byte_to_utf16(byte);
        }

        let start = content.byte_to_utf16(covered.start)?;
        let local = byte - covered.start;
        if local <= mark.as_str().len() {
            return Ok(start + mark.byte_to_utf16(local)?);
        }

        // The visible suffix resumes at the end of the covered committed bytes.
        let committed = covered
            .end
            .checked_add(local - mark.as_str().len())
            .ok_or(Rejection::InvalidRange)?;
        let suffix = content.byte_to_utf16(committed)? - content.byte_to_utf16(covered.end)?;
        Ok(start + mark.len_utf16() + suffix)
    }

    /// Read exactly the requested UTF-16 range, or reject it without truncation.
    /// Use 0..0 with a zero byte budget for metadata alone. Snapshot lookups
    /// are logarithmic and copying scales with the window. Each mark lookup
    /// scans at most one span after a binary search of its checkpoints.
    pub fn source_window(
        &self,
        input: &SourceCapture,
        range: Range<usize>,
        max_bytes: usize,
    ) -> Result<SourceWindow, Rejection> {
        let editor = self.source_editor(input)?;
        if range.start > range.end {
            return Err(Rejection::InvalidRange);
        }
        let content = editor.session.actions.document().content();
        let committed_bytes = content.len_bytes();
        let committed_utf16 = content.byte_to_utf16(committed_bytes)?;
        let selection = input.selection;
        let (prefix, middle, suffix, origin);
        let (total_bytes, total_utf16, marked_utf16, anchor_utf16, head_utf16);

        if let Some((covered, mark)) = &input.mark {
            let start = content.byte_to_utf16(covered.start)?;
            let resume = content.byte_to_utf16(covered.end)?;
            let end = start + mark.len_utf16();
            total_bytes = committed_bytes - covered.len() + mark.as_str().len();
            total_utf16 = end + (committed_utf16 - resume);
            if range.end > total_utf16 {
                return Err(Rejection::InvalidRange);
            }
            marked_utf16 = Some(start..end);

            // Clamp each endpoint to the three visible pieces. Their local
            // byte offsets sum to the absolute offset in the projection.
            let before = |u: usize| content.utf16_to_byte(u.min(start));
            let within = |u: usize| u.clamp(start, end) - start;
            let after = |u: usize| content.utf16_to_byte(resume + u.saturating_sub(end));
            prefix = before(range.start)?..before(range.end)?;
            let local = mark.byte_range(within(range.start)..within(range.end))?;
            suffix = after(range.start)?..after(range.end)?;
            origin = prefix.start + local.start + (suffix.start - covered.end);
            middle = &mark.as_str()[local];

            // A composition confines both selection endpoints to its mark.
            anchor_utf16 = start + mark.byte_to_utf16(selection.anchor.byte - covered.start)?;
            head_utf16 = start + mark.byte_to_utf16(selection.head.byte - covered.start)?;
        } else {
            prefix = editor.committed_range(range.clone())?;
            origin = prefix.start;
            middle = "";
            suffix = 0..0;
            total_bytes = committed_bytes;
            total_utf16 = committed_utf16;
            marked_utf16 = None;
            anchor_utf16 = content.byte_to_utf16(selection.anchor.byte)?;
            head_utf16 = content.byte_to_utf16(selection.head.byte)?;
        }

        let len = prefix.len() + middle.len() + suffix.len();
        if len > max_bytes {
            return Err(Rejection::TooLarge);
        }
        let mut text = String::with_capacity(len);
        if !prefix.is_empty() {
            for chunk in content.chunks(prefix)? {
                text.push_str(chunk);
            }
        }
        text.push_str(middle);
        if !suffix.is_empty() {
            for chunk in content.chunks(suffix)? {
                text.push_str(chunk);
            }
        }
        Ok(SourceWindow {
            text,
            byte_range: origin..origin + len,
            utf16_range: range,
            total_bytes,
            total_utf16,
            anchor_utf16,
            head_utf16,
            marked_utf16,
        })
    }
}
