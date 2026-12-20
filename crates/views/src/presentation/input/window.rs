use super::{Model, Presenter, Range, Rejection, SourceCapture, bytes};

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
    /// Read exactly the requested UTF-16 range, or reject it without truncation.
    /// Use 0..0 with a zero byte budget for metadata alone. Snapshot lookups
    /// are logarithmic and copying scales with the window. Mapping a live mark
    /// also scans its text linearly under the existing preedit admission limit.
    pub fn source_window(
        &self,
        input: &SourceCapture,
        range: Range<usize>,
        max_bytes: usize,
    ) -> Result<SourceWindow, Rejection> {
        let Model::Editor(editor) = &self.0 else {
            return Err(Rejection::Stale);
        };
        editor.check_target(&input.target)?;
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
            let end = start + mark.encode_utf16().count();
            total_bytes = committed_bytes - covered.len() + mark.len();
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
            let local = bytes(mark, within(range.start)..within(range.end))?;
            suffix = after(range.start)?..after(range.end)?;
            origin = prefix.start + local.start + (suffix.start - covered.end);
            middle = &mark[local];

            // A composition confines both selection endpoints to its mark.
            let selected =
                |byte: usize| start + mark[..byte - covered.start].encode_utf16().count();
            anchor_utf16 = selected(selection.anchor.byte);
            head_utf16 = selected(selection.head.byte);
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
